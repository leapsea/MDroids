//! 设备注册表：订阅 adb server 的 track-devices 推送，补齐设备属性，
//! 与持久化的备注合并后通过 `devices:changed` 事件推给前端。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter};
use tokio::sync::RwLock;

use crate::adb::client::{parse_device_list, AdbDeviceEntry};
use crate::adb::server::AdbServerManager;
use crate::adb::AdbClient;
use crate::domain::{DeviceRepository, DeviceView, KnownDevice};
use crate::error::{with_timeout, AppError, AppResult};

#[derive(Debug, Clone, Default)]
struct DeviceProps {
    uid: String,
    model: String,
    brand: String,
    android: String,
    sdk: String,
}

#[derive(Debug, Clone)]
struct LiveDevice {
    serial: String,
    state: String,
    model_hint: Option<String>,
    props: Option<DeviceProps>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbStatus {
    pub running: bool,
    pub version: Option<u32>,
    pub error: Option<String>,
}

/// 一条在线的 adb 连接，供设备发现判断哪些广播属于已连接的设备
#[derive(Debug, Clone)]
pub struct Connection {
    pub serial: String,
    /// 设备标识（ro.serialno）；属性尚未读取时为 None
    pub uid: Option<String>,
    /// 网络连接的对端 IP；USB、模拟器或尚未解析出地址时为 None
    pub host: Option<String>,
}

pub struct DeviceService {
    app: AppHandle,
    adb: Arc<AdbClient>,
    server: Arc<AdbServerManager>,
    repo: Arc<dyn DeviceRepository>,
    live: RwLock<HashMap<String, LiveDevice>>,
    /// mDNS 服务名形式的 serial → 解析出的 ip:port（仅用于展示）
    mdns_addrs: RwLock<HashMap<String, String>>,
    status: std::sync::RwLock<AdbStatus>,
}

const MDNS_CONNECT_SUFFIX: &str = "._adb-tls-connect._tcp";

/// adb 经 mDNS 自动连接时以服务名作 serial，返回其中的实例名（adb-XXXX-YYYY）
fn mdns_instance(serial: &str) -> Option<&str> {
    serial.find(MDNS_CONNECT_SUFFIX).map(|i| &serial[..i])
}

pub fn transport_of(serial: &str) -> &'static str {
    if serial.starts_with("emulator-") {
        "emulator"
    } else if serial.contains("._adb-tls-connect._tcp") || serial.parse::<std::net::SocketAddr>().is_ok() {
        "tcp"
    } else {
        "usb"
    }
}

/// 同一台设备（相同 uid）存在多条网络连接时需要隐藏的 serial。
/// 典型场景：配对后 adb server 经 mDNS 自动连接（adb-xxx._adb-tls-connect._tcp），应用又以 ip:port 连接了一次。
/// 每组保留一条：优先 ip:port（应用自身管理断线重连），其次按 serial 排序取第一条。
/// USB 与网络双连接属于不同通道，保持分别展示，不在此合并。
fn duplicate_tcp_serials(live: &HashMap<String, LiveDevice>) -> std::collections::HashSet<String> {
    let mut groups: HashMap<&str, Vec<&str>> = HashMap::new();
    for d in live.values() {
        if d.state != "device" || transport_of(&d.serial) != "tcp" {
            continue;
        }
        if let Some(p) = &d.props {
            groups.entry(p.uid.as_str()).or_default().push(d.serial.as_str());
        }
    }
    let mut hidden = std::collections::HashSet::new();
    for mut serials in groups.into_values().filter(|g| g.len() > 1) {
        serials.sort_by_key(|s| (s.parse::<std::net::SocketAddr>().is_err(), *s));
        hidden.extend(serials.into_iter().skip(1).map(str::to_string));
    }
    hidden
}

impl DeviceService {
    pub fn new(
        app: AppHandle,
        adb: Arc<AdbClient>,
        server: Arc<AdbServerManager>,
        repo: Arc<dyn DeviceRepository>,
    ) -> Self {
        Self {
            app,
            adb,
            server,
            repo,
            live: RwLock::new(HashMap::new()),
            mdns_addrs: RwLock::new(HashMap::new()),
            status: std::sync::RwLock::new(AdbStatus { running: false, version: None, error: None }),
        }
    }

    pub fn adb_status(&self) -> AdbStatus {
        self.status.read().expect("status lock").clone()
    }

    pub fn set_status(&self, st: AdbStatus) {
        *self.status.write().expect("status lock") = st.clone();
        let _ = self.app.emit("adb:status", st);
    }

    /// 常驻循环：断线（如切换 platform-tools 导致 server 重启）后自动重连。
    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            // server 断开前在线的网络设备（ip:port）。新 server 不会保留旧 server 的 `adb connect` 连接，
            // USB 设备会被自动重新识别，网络设备需要主动重连，否则切换 platform-tools 后会全部掉线
            let mut reconnect: Vec<String> = Vec::new();
            loop {
                match this.server.ensure_started().await {
                    Ok(v) => {
                        this.set_status(AdbStatus { running: true, version: Some(v), error: None });
                        for addr in std::mem::take(&mut reconnect) {
                            let adb = this.adb.clone();
                            tauri::async_runtime::spawn(async move {
                                match with_timeout(15, "重连网络设备", adb.connect_device(&addr)).await {
                                    Ok(_) => tracing::info!("已重连 {addr}"),
                                    Err(e) => tracing::warn!("重连 {addr} 失败: {e}"),
                                }
                            });
                        }
                    }
                    Err(e) => {
                        this.set_status(AdbStatus { running: false, version: None, error: Some(e.to_string()) });
                        this.apply(Vec::new()).await;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        continue;
                    }
                }
                match this.adb.track_devices().await {
                    Ok(mut stream) => loop {
                        match stream.read_length_prefixed().await {
                            Ok(text) => this.apply(parse_device_list(&text)).await,
                            Err(e) => {
                                tracing::info!("track-devices 断开: {e}");
                                break;
                            }
                        }
                    },
                    Err(e) => tracing::warn!("track-devices 失败: {e}"),
                }
                // 无线调试的 mDNS 名称（adb-xxx._adb-tls-connect._tcp）由 adb 自动发现重连，这里只处理 ip:port
                reconnect = this
                    .live
                    .read()
                    .await
                    .values()
                    .filter(|d| d.state == "device" && d.serial.parse::<std::net::SocketAddr>().is_ok())
                    .map(|d| d.serial.clone())
                    .collect();
                this.apply(Vec::new()).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        });
    }

    async fn apply(self: &Arc<Self>, entries: Vec<AdbDeviceEntry>) {
        let mut need_props = Vec::new();
        {
            let mut live = self.live.write().await;
            let mut next = HashMap::new();
            for e in entries {
                let prev = live.remove(&e.serial);
                let props = prev.as_ref().and_then(|p| p.props.clone());
                if e.state == "device" && props.is_none() {
                    need_props.push(e.serial.clone());
                }
                next.insert(
                    e.serial.clone(),
                    LiveDevice { serial: e.serial, state: e.state, model_hint: e.model, props },
                );
            }
            *live = next;
        }
        for serial in need_props {
            let this = self.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = this.load_props(&serial).await {
                    tracing::warn!("读取 {serial} 属性失败: {e}");
                }
            });
        }
        self.emit_changed().await;
    }

    /// 从 adb server 的 mDNS 结果中查出服务名对应的 ip:port。
    /// 无线调试端口每次开启都会变，因此每次该 serial 重新上线（再次读取属性）时都重新解析。
    async fn resolve_mdns_addr(&self, serial: &str) {
        let Some(instance) = mdns_instance(serial) else { return };
        let text = match self.adb.mdns_services().await {
            Ok(t) => t,
            Err(e) => {
                tracing::debug!("查询 mdns services 失败: {e}");
                return;
            }
        };
        // 每行：实例名 \t 服务类型 \t ip:port
        let addr = text.lines().find_map(|line| {
            let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
            (cols.len() >= 3 && cols[0] == instance && cols[1].contains("tls-connect"))
                .then(|| cols[2].parse::<std::net::SocketAddr>().ok())
                .flatten()
                .map(|a| a.to_string())
        });
        let mut map = self.mdns_addrs.write().await;
        match addr {
            Some(a) => {
                map.insert(serial.to_string(), a);
            }
            None => {
                map.remove(serial);
            }
        }
    }

    async fn load_props(self: &Arc<Self>, serial: &str) -> AppResult<()> {
        self.resolve_mdns_addr(serial).await;
        let out = self
            .adb
            .shell(
                serial,
                "getprop ro.serialno; getprop ro.product.model; getprop ro.product.brand; \
                 getprop ro.build.version.release; getprop ro.build.version.sdk",
            )
            .await?;
        let lines: Vec<String> = out.lines().map(|l| l.trim().to_string()).collect();
        let get = |i: usize| lines.get(i).cloned().unwrap_or_default();
        let hw = get(0);
        let uid = if hw.is_empty() || hw == "unknown" { serial.to_string() } else { hw };
        let props = DeviceProps { uid, model: get(1), brand: get(2), android: get(3), sdk: get(4) };
        let now = chrono::Utc::now().timestamp_millis();
        self.repo.touch_seen(&props.uid, &props.model, &props.brand, serial, now)?;
        {
            let mut live = self.live.write().await;
            match live.get_mut(serial) {
                Some(d) => d.props = Some(props),
                None => return Ok(()),
            }
        }
        self.emit_changed().await;
        Ok(())
    }

    async fn emit_changed(&self) {
        match self.list().await {
            Ok(list) => {
                let _ = self.app.emit("devices:changed", list);
            }
            Err(e) => tracing::warn!("构建设备列表失败: {e}"),
        }
    }

    pub async fn list(&self) -> AppResult<Vec<DeviceView>> {
        let known = self.repo.list_known()?;
        let known_map: HashMap<&str, _> = known.iter().map(|k| (k.uid.as_str(), k)).collect();
        let live = self.live.read().await;
        let mdns_addrs = self.mdns_addrs.read().await;
        let hidden = duplicate_tcp_serials(&live);
        let mut online_uids = std::collections::HashSet::new();
        let mut out = Vec::new();

        let mut lives: Vec<&LiveDevice> = live.values().filter(|d| !hidden.contains(&d.serial)).collect();
        lives.sort_by(|a, b| a.serial.cmp(&b.serial));
        for d in lives {
            let props = d.props.clone().unwrap_or_default();
            let uid = d.props.as_ref().map(|p| p.uid.clone());
            let k = uid.as_deref().and_then(|u| known_map.get(u));
            if let Some(u) = &uid {
                online_uids.insert(u.clone());
            }
            out.push(DeviceView {
                key: d.serial.clone(),
                serial: Some(d.serial.clone()),
                // 解析不到时退回显示原 serial
                address: Some(mdns_addrs.get(&d.serial).cloned().unwrap_or_else(|| d.serial.clone())),
                uid,
                state: d.state.clone(),
                transport: transport_of(&d.serial).into(),
                model: if props.model.is_empty() { d.model_hint.clone().unwrap_or_default() } else { props.model },
                brand: props.brand,
                android_version: props.android,
                sdk: props.sdk,
                alias: k.map(|k| k.alias.clone()).unwrap_or_default(),
                note: k.map(|k| k.note.clone()).unwrap_or_default(),
                last_seen: k.map(|k| k.last_seen),
            });
        }
        for k in &known {
            if online_uids.contains(&k.uid) {
                continue;
            }
            out.push(DeviceView {
                key: format!("uid:{}", k.uid),
                serial: None,
                address: None,
                uid: Some(k.uid.clone()),
                state: "disconnected".into(),
                transport: transport_of(&k.last_serial).into(),
                model: k.model.clone(),
                brand: k.brand.clone(),
                android_version: String::new(),
                sdk: String::new(),
                alias: k.alias.clone(),
                note: k.note.clone(),
                last_seen: Some(k.last_seen),
            });
        }
        Ok(out)
    }

    /// 在线设备的 serial，同一设备的重复网络连接只取一条（截图轮询、「全部设备」任务按设备去重）
    pub async fn online_serials(&self) -> Vec<String> {
        let live = self.live.read().await;
        let hidden = duplicate_tcp_serials(&live);
        live.values()
            .filter(|d| d.state == "device" && !hidden.contains(&d.serial))
            .map(|d| d.serial.clone())
            .collect()
    }

    /// 全部在线连接的 serial（含重复连接）；需要设备标识或 IP 时用 [`Self::connections`]
    pub async fn connected_serials(&self) -> Vec<String> {
        self.live.read().await.values().filter(|d| d.state == "device").map(|d| d.serial.clone()).collect()
    }

    /// 全部在线连接及其设备标识、对端 IP（含重复连接）
    pub async fn connections(&self) -> Vec<Connection> {
        let live = self.live.read().await;
        let mdns_addrs = self.mdns_addrs.read().await;
        live.values()
            .filter(|d| d.state == "device")
            .map(|d| Connection {
                serial: d.serial.clone(),
                uid: d.props.as_ref().map(|p| p.uid.clone()),
                // serial 本身是 ip:port，或是能解析出地址的 mDNS 服务名
                host: mdns_addrs
                    .get(&d.serial)
                    .unwrap_or(&d.serial)
                    .parse::<std::net::SocketAddr>()
                    .ok()
                    .map(|a| a.ip().to_string()),
            })
            .collect()
    }

    /// adb 当前列出的全部设备及状态（device / offline / unauthorized 等）
    pub async fn tracked_states(&self) -> HashMap<String, String> {
        self.live.read().await.values().map(|d| (d.serial.clone(), d.state.clone())).collect()
    }

    /// 连接过的设备记录（用户移除后不再包含）
    pub fn known_devices(&self) -> AppResult<Vec<KnownDevice>> {
        self.repo.list_known()
    }

    /// 任务目标解析：uid → 当前在线的 serial（同一设备 USB/WiFi 双连接时取第一个）。
    pub async fn serials_for_uids(&self, uids: &[String]) -> Vec<String> {
        let live = self.live.read().await;
        // 与列表展示一致：重复网络连接只用保留的那一条
        let hidden = duplicate_tcp_serials(&live);
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for d in live.values().filter(|d| d.state == "device" && !hidden.contains(&d.serial)) {
            if let Some(p) = &d.props {
                if uids.contains(&p.uid) && seen.insert(p.uid.clone()) {
                    out.push(d.serial.clone());
                }
            }
        }
        out
    }

    /// 设备身份与系统版本：(uid, SDK)。属性尚未读取时均为 None；能力画像据此按设备、按版本选择策略
    pub async fn identity_of(&self, serial: &str) -> (Option<String>, Option<u32>) {
        match self.live.read().await.get(serial).and_then(|d| d.props.as_ref()) {
            Some(p) => (Some(p.uid.clone()).filter(|u| !u.is_empty()), p.sdk.trim().parse().ok()),
            None => (None, None),
        }
    }

    pub async fn uid_of(&self, serial: &str) -> Option<String> {
        self.live.read().await.get(serial).and_then(|d| d.props.as_ref().map(|p| p.uid.clone()))
    }

    pub async fn label_of(&self, serial: &str) -> String {
        let uid = self.uid_of(serial).await;
        let known = self.repo.list_known().unwrap_or_default();
        if let Some(k) = uid.as_ref().and_then(|u| known.iter().find(|k| &k.uid == u)) {
            if !k.alias.is_empty() {
                return k.alias.clone();
            }
            if !k.model.is_empty() {
                return k.model.clone();
            }
        }
        serial.to_string()
    }

    pub async fn set_note(&self, uid: &str, alias: &str, note: &str) -> AppResult<()> {
        self.repo.set_note(uid, alias, note)?;
        self.emit_changed().await;
        Ok(())
    }

    /// 删除：网络设备先断开（含被合并隐藏的同设备其他网络连接）；再移除已知记录（含备注）。
    /// USB 设备仍连接时会立即重新出现。
    pub async fn remove(&self, serial: Option<String>, uid: Option<String>) -> AppResult<()> {
        if let Some(s) = &serial {
            if transport_of(s) == "tcp" {
                let mut targets = vec![s.clone()];
                if let Some(u) = &uid {
                    let live = self.live.read().await;
                    targets.extend(
                        live.values()
                            .filter(|d| &d.serial != s && transport_of(&d.serial) == "tcp")
                            .filter(|d| d.props.as_ref().is_some_and(|p| &p.uid == u))
                            .map(|d| d.serial.clone()),
                    );
                }
                for t in targets {
                    let _ = self.adb.disconnect_device(&t).await;
                }
            }
        }
        if let Some(u) = uid {
            self.repo.delete(&u)?;
        }
        self.emit_changed().await;
        Ok(())
    }

    pub async fn require_online(&self, serial: &str) -> AppResult<()> {
        match self.live.read().await.get(serial) {
            Some(d) if d.state == "device" => Ok(()),
            Some(d) => Err(AppError::msg(format!("设备 {serial} 状态为 {}", d.state))),
            None => Err(AppError::msg(format!("设备 {serial} 未连接"))),
        }
    }
}
