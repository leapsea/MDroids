//! mDNS 设备发现：自行浏览 Android 无线调试广播（_adb-tls-connect / _adb-tls-pairing / _adb），
//! 并合并 adb server 自带的 mdns 结果，标出哪些尚未连接。
//! 连接过的设备由后台循环自动连接（规则见 [`super::autoconnect`]），自动连接失败前不在列表中显示为未连接。

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use mdns_sd::{ServiceDaemon, ServiceEvent};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use super::autoconnect::{self, AutoConnectState, Candidate};
use super::devices::{Connection, DeviceService};
use crate::adb::AdbClient;
use crate::error::{with_timeout, AppResult};

const SERVICE_TYPES: [(&str, &str); 3] = [
    ("_adb-tls-connect._tcp.local.", "connect"),
    ("_adb-tls-pairing._tcp.local.", "pairing"),
    ("_adb._tcp.local.", "legacy"),
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovered {
    /// 实例名，如 adb-R5CR1234567-AbCdEf
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub source: String,
    pub connected: bool,
    pub last_seen: i64,
}

/// 无线调试实例名末尾随机后缀的长度：adb-<序列号>-<6 位字母数字>
const TLS_SUFFIX_LEN: usize = 6;

/// 自动连接的检查间隔
const AUTO_CONNECT_TICK: Duration = Duration::from_secs(3);
/// 单个地址的连接超时（秒）
const AUTO_CONNECT_TIMEOUT_SECS: u64 = 15;
/// 同时自动连接的设备数上限，避免大量离线设备占满 adb server
const AUTO_CONNECT_CONCURRENCY: usize = 4;

impl Discovered {
    /// 从实例名取设备序列号。同一台设备的两种广播名称不同：
    /// adb tcpip 为 `adb-<序列号>`，无线调试为 `adb-<序列号>-<随机后缀>`。
    /// 配对广播只用于配对，不代表可用连接，不参与合并。
    pub(super) fn device_serial(&self) -> Option<&str> {
        let rest = self.name.strip_prefix("adb-")?;
        let serial = match self.kind.as_str() {
            "legacy" => rest,
            "connect" => {
                let (serial, suffix) = rest.rsplit_once('-')?;
                let valid = suffix.len() == TLS_SUFFIX_LEN && suffix.bytes().all(|b| b.is_ascii_alphanumeric());
                valid.then_some(serial)?
            }
            _ => return None,
        };
        (!serial.is_empty()).then_some(serial)
    }

    pub(super) fn addr(&self) -> String {
        match self.host.parse::<IpAddr>() {
            // 统一用 SocketAddr 的格式，IPv6 需带方括号
            Ok(ip) => std::net::SocketAddr::new(ip, self.port).to_string(),
            Err(_) => format!("{}:{}", self.host, self.port),
        }
    }

    /// 与在线连接的对应关系：0 以该 ip:port 连接；1 由 adb 按 mDNS 实例名自动连接；2 没有直接连接
    fn link_rank(&self, conns: &[Connection]) -> u8 {
        let addr = self.addr();
        let instance = format!("{}.", self.name);
        if conns.iter().any(|c| c.serial == addr) {
            0
        } else if conns.iter().any(|c| c.serial.starts_with(&instance)) {
            1
        } else {
            2
        }
    }

    /// 当前正通过这条广播的地址或实例名连接
    pub(super) fn is_active(&self, conns: &[Connection]) -> bool {
        self.link_rank(conns) < 2
    }

    /// 设备身份：序列号 + IP。只看 IP 会误并同一主机上的多个容器，
    /// 只看序列号会误并出厂序列号相同的不同设备，因此两者都要相同。
    fn identity(&self) -> Option<(String, String)> {
        Some((self.device_serial()?.to_string(), self.host.clone()))
    }
}

/// 标记已连接的广播，并把已连接设备的多条广播合并为一条。
/// - 保留实际在用的那条；两条都连着时保留 ip:port 连接，与设备列表的去重规则一致；
/// - 在用的地址没有对应广播时，保留同设备的一条并标为已连接；
/// - 未连接的设备不合并：adb tcpip 与无线调试是两种连接方式，需要都能选择。
fn merge_connected(items: Vec<Discovered>, conns: &[Connection]) -> Vec<Discovered> {
    let mut ranked: Vec<(u8, Discovered)> = items.into_iter().map(|d| (d.link_rank(conns), d)).collect();
    ranked.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| (&a.name, a.port).cmp(&(&b.name, b.port))));

    // 已连接设备的身份：来自直接连接的广播，以及已知设备标识与对端 IP 的网络连接（USB 没有 IP，不参与）
    let mut connected: HashSet<(String, String)> =
        ranked.iter().filter(|(r, _)| *r < 2).filter_map(|(_, d)| d.identity()).collect();
    connected.extend(conns.iter().filter_map(|c| Some((c.uid.clone()?, c.host.clone()?))));

    let mut kept = HashSet::new();
    ranked
        .into_iter()
        .filter_map(|(r, mut d)| {
            let id = d.identity().filter(|id| connected.contains(id));
            d.connected = r < 2 || id.is_some();
            // 已按优先级排序：每台已连接设备只保留第一条
            match id {
                Some(id) => kept.insert(id).then_some(d),
                None => Some(d),
            }
        })
        .collect()
}

pub struct DiscoveryService {
    app: AppHandle,
    adb: Arc<AdbClient>,
    devices: Arc<DeviceService>,
    found: Arc<RwLock<HashMap<String, Discovered>>>,
    daemon: Mutex<Option<ServiceDaemon>>,
    auto: Mutex<AutoConnectState>,
    auto_slots: tokio::sync::Semaphore,
}

impl DiscoveryService {
    pub fn new(app: AppHandle, adb: Arc<AdbClient>, devices: Arc<DeviceService>) -> Self {
        Self {
            app,
            adb,
            devices,
            found: Arc::new(RwLock::new(HashMap::new())),
            daemon: Mutex::new(None),
            auto: Mutex::new(AutoConnectState::default()),
            auto_slots: tokio::sync::Semaphore::new(AUTO_CONNECT_CONCURRENCY),
        }
    }

    /// 启动 mDNS 浏览与自动连接。两者互不依赖：mDNS 不可用时仍可按上次的地址自动连接
    pub fn start(self: &Arc<Self>) {
        self.start_browse();
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(AUTO_CONNECT_TICK).await;
                if !this.devices.adb_status().running {
                    continue;
                }
                if let Err(e) = this.auto_connect_tick().await {
                    tracing::warn!("自动连接检查失败: {e}");
                }
            }
        });
    }

    /// 检查一轮：找出到期的离线设备，各自在后台连接
    async fn auto_connect_tick(self: &Arc<Self>) -> AppResult<()> {
        let known = self.devices.known_devices()?;
        let items = self.collect().await;
        // 查询 mDNS 需要时间，随后再取连接状态，避免用旧状态判断离线
        let conns = self.devices.connections().await;
        let tracked = self.devices.tracked_states().await.into_keys().collect();
        let list = autoconnect::candidates(&known, &items, &conns, &tracked);
        let due = {
            let mut auto = self.auto.lock().expect("auto lock");
            auto.clear_authorized(&conns);
            auto.take_due(list, Instant::now())
        };
        for c in due {
            let this = self.clone();
            tauri::async_runtime::spawn(async move {
                let _slot = this.auto_slots.acquire().await;
                let ok = this.auto_connect(&c).await;
                this.auto.lock().expect("auto lock").finish(&c.uid, ok, Instant::now());
                let _ = this.app.emit("discovery:changed", ());
            });
        }
        Ok(())
    }

    /// 依次尝试各地址，连上即停止
    async fn auto_connect(&self, c: &Candidate) -> bool {
        for addr in &c.addrs {
            // 排队或尝试其他地址期间，设备可能已被移除或已上线
            let known = self.devices.known_devices().is_ok_and(|l| l.iter().any(|k| k.uid == c.uid));
            let conns = self.devices.connections().await;
            if !known || conns.iter().any(|x| x.uid.as_deref() == Some(&c.uid)) {
                return true;
            }
            match with_timeout(AUTO_CONNECT_TIMEOUT_SECS, "自动连接", self.adb.connect_device(addr)).await {
                Ok(_) => {
                    tracing::info!("已自动连接 {}（{addr}）", c.uid);
                    return true;
                }
                Err(e) if autoconnect::is_auth_error(&e.to_string()) => {
                    tracing::warn!("{}（{addr}）未授权这台电脑，停止自动连接: {e}", c.uid);
                    self.auto.lock().expect("auto lock").mark_needs_auth(addr);
                }
                Err(e) => tracing::debug!("自动连接 {}（{addr}）失败: {e}", c.uid),
            }
        }
        false
    }

    /// mdns-sd 使用自己的线程，这里用阻塞 recv 的独立线程接收事件。
    fn start_browse(&self) {
        let daemon = match ServiceDaemon::new() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("mDNS 初始化失败: {e}");
                return;
            }
        };
        for (ty, kind) in SERVICE_TYPES {
            let rx = match daemon.browse(ty) {
                Ok(rx) => rx,
                Err(e) => {
                    tracing::warn!("mDNS 浏览 {ty} 失败: {e}");
                    continue;
                }
            };
            let found = self.found.clone();
            let app = self.app.clone();
            std::thread::spawn(move || {
                while let Ok(ev) = rx.recv() {
                    let changed = match ev {
                        ServiceEvent::ServiceResolved(info) => {
                            let addrs = info.get_addresses();
                            let ip: Option<IpAddr> =
                                addrs.iter().find(|a| a.is_ipv4()).or_else(|| addrs.iter().next()).copied();
                            if let Some(ip) = ip {
                                let fullname = info.get_fullname().to_string();
                                let name = fullname.split('.').next().unwrap_or(&fullname).to_string();
                                found.write().expect("found lock").insert(
                                    fullname,
                                    Discovered {
                                        name,
                                        kind: kind.to_string(),
                                        host: ip.to_string(),
                                        port: info.get_port(),
                                        source: "mdns".into(),
                                        connected: false,
                                        last_seen: chrono::Utc::now().timestamp_millis(),
                                    },
                                );
                                true
                            } else {
                                false
                            }
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            found.write().expect("found lock").remove(&fullname).is_some()
                        }
                        _ => false,
                    };
                    if changed {
                        let _ = app.emit("discovery:changed", ());
                    }
                }
            });
        }
        *self.daemon.lock().expect("daemon lock") = Some(daemon);
    }

    /// 供界面展示的发现列表：合并同一设备，并隐藏连接过、正由自动连接处理的设备（自动连接失败后重新显示）
    pub async fn list(&self) -> AppResult<Vec<Discovered>> {
        let items = self.collect().await;
        let known = self.devices.known_devices()?;
        let conns = self.devices.connections().await;
        let online = autoconnect::online_ids(&items, &conns);
        // 自动连接时授权失败，或 adb 当前标记为未授权的地址
        let (mut needs_auth, failing) = {
            let auto = self.auto.lock().expect("auto lock");
            (auto.needs_auth().clone(), auto.failing())
        };
        let states = self.devices.tracked_states().await;
        needs_auth.extend(states.into_iter().filter(|(_, st)| st == "unauthorized").map(|(serial, _)| serial));

        let mut out = autoconnect::hide_known(merge_connected(items, &conns), &known, &online, &needs_auth, &failing);
        // 历史实现：逐条比对地址 / 实例名，同一设备另一端口的广播仍显示为未连接；已由 merge_connected 取代
        // let online = self.devices.connected_serials().await;
        // let mut out: Vec<Discovered> = map
        //     .into_values()
        //     .map(|mut d| {
        //         let addr = format!("{}:{}", d.host, d.port);
        //         d.connected = online.iter().any(|s| s == &addr || s.starts_with(&format!("{}.", d.name)));
        //         d
        //     })
        //     .collect();
        out.sort_by(|a, b| a.connected.cmp(&b.connected).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }

    /// 汇总本机 mDNS 与 adb server 两路发现结果（未合并设备、未标记连接状态）
    async fn collect(&self) -> Vec<Discovered> {
        // 两路来源各自的键格式不同（本机 mDNS 是带 ".local." 的完整服务名，adb 是「实例名 + 类型」），
        // 统一按「类型 + 实例名」合并，同一设备同一服务只保留一条
        let key = |kind: &str, name: &str| format!("{kind}|{name}");
        let mut map: HashMap<String, Discovered> = self
            .found
            .read()
            .expect("found lock")
            .values()
            .map(|d| (key(&d.kind, &d.name), d.clone()))
            .collect();

        // 合并 adb server 的 mdns 结果：name \t type \t ip:port
        if let Ok(text) = self.adb.mdns_services().await {
            for line in text.lines() {
                let cols: Vec<&str> = line.split('\t').map(str::trim).collect();
                if cols.len() < 3 {
                    continue;
                }
                let Ok(addr) = cols[2].parse::<std::net::SocketAddr>() else { continue };
                let kind = if cols[1].contains("pairing") {
                    "pairing"
                } else if cols[1].contains("tls-connect") {
                    "connect"
                } else {
                    "legacy"
                };
                match map.get_mut(&key(kind, cols[0])) {
                    // 两路都发现时合并来源标注
                    Some(d) => d.source = "mdns+adb".into(),
                    None => {
                        map.insert(
                            key(kind, cols[0]),
                            Discovered {
                                name: cols[0].to_string(),
                                kind: kind.into(),
                                host: addr.ip().to_string(),
                                port: addr.port(),
                                source: "adb".into(),
                                connected: false,
                                last_seen: chrono::Utc::now().timestamp_millis(),
                            },
                        );
                    }
                }
            }
        }

        map.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: &str = "192.168.50.165";
    const TLS: &str = "adb-67e65ee2-tJPvkx";
    const TLS_SERIAL: &str = "adb-67e65ee2-tJPvkx._adb-tls-connect._tcp";

    fn item(name: &str, kind: &str, host: &str, port: u16) -> Discovered {
        Discovered {
            name: name.into(),
            kind: kind.into(),
            host: host.into(),
            port,
            source: "mdns".into(),
            connected: false,
            last_seen: 0,
        }
    }

    fn conn(serial: &str, uid: Option<&str>, host: Option<&str>) -> Connection {
        Connection { serial: serial.into(), uid: uid.map(Into::into), host: host.map(Into::into) }
    }

    /// 同一台手机的 adb tcpip 与无线调试广播
    fn phone() -> Vec<Discovered> {
        vec![item("adb-67e65ee2", "legacy", IP, 5555), item(TLS, "connect", IP, 41899)]
    }

    /// 结果简化为 (端口, 是否已连接)，按端口排序
    fn run(items: Vec<Discovered>, conns: &[Connection]) -> Vec<(u16, bool)> {
        let mut v: Vec<_> = merge_connected(items, conns).into_iter().map(|d| (d.port, d.connected)).collect();
        v.sort();
        v
    }

    #[test]
    fn device_serial_from_instance_name() {
        assert_eq!(item("adb-67e65ee2", "legacy", IP, 1).device_serial(), Some("67e65ee2"));
        assert_eq!(item(TLS, "connect", IP, 1).device_serial(), Some("67e65ee2"));
        // 序列号本身含连字符：无线调试只去掉末尾的随机后缀，adb tcpip 不截断
        assert_eq!(item("adb-AB-CDEFGH-x1Y2z3", "connect", IP, 1).device_serial(), Some("AB-CDEFGH"));
        assert_eq!(item("adb-AB-CDEFGH", "legacy", IP, 1).device_serial(), Some("AB-CDEFGH"));
        assert_eq!(item("adb-noSuffix", "connect", IP, 1).device_serial(), None);
        assert_eq!(item("adb-67e65ee2-tJPvkx", "pairing", IP, 1).device_serial(), None);
        assert_eq!(item("custom", "legacy", IP, 1).device_serial(), None);
    }

    #[test]
    fn connected_device_keeps_only_active_entry() {
        // 问题场景：经无线调试自动连接；属性与地址是否已读取都不影响合并
        assert_eq!(run(phone(), &[conn(TLS_SERIAL, Some("67e65ee2"), Some(IP))]), [(41899, true)]);
        assert_eq!(run(phone(), &[conn(TLS_SERIAL, None, None)]), [(41899, true)]);
        // 反过来以 5555 连接
        let tcp = conn("192.168.50.165:5555", Some("67e65ee2"), Some(IP));
        assert_eq!(run(phone(), std::slice::from_ref(&tcp)), [(5555, true)]);
        // 两条都连着：保留 ip:port
        assert_eq!(run(phone(), &[conn(TLS_SERIAL, Some("67e65ee2"), Some(IP)), tcp]), [(5555, true)]);
    }

    #[test]
    fn connected_address_without_broadcast_marks_sibling() {
        let only_tls = vec![item(TLS, "connect", IP, 41899)];
        let tcp = conn("192.168.50.165:5555", Some("67e65ee2"), Some(IP));
        assert_eq!(run(only_tls, &[tcp]), [(41899, true)]);
    }

    #[test]
    fn unrelated_entries_are_not_merged() {
        // 未连接或只有 USB 连接：两种无线连接方式都保留
        assert_eq!(run(phone(), &[]), [(5555, false), (41899, false)]);
        assert_eq!(run(phone(), &[conn("67e65ee2", Some("67e65ee2"), None)]), [(5555, false), (41899, false)]);

        let active = [conn(TLS_SERIAL, Some("67e65ee2"), Some(IP))];
        // IP 相同、序列号不同（同一主机上的多个容器）
        let mut items = phone();
        items.push(item("adb-other", "legacy", IP, 5556));
        assert_eq!(run(items, &active), [(5556, false), (41899, true)]);
        // 序列号相同、IP 不同（出厂序列号重复）
        let mut items = phone();
        items.push(item("adb-67e65ee2", "legacy", "192.168.50.9", 5557));
        assert_eq!(run(items, &active), [(5557, false), (41899, true)]);
        // 配对广播始终保留
        let mut items = phone();
        items.push(item("studio-abc", "pairing", IP, 37000));
        assert_eq!(run(items, &active), [(37000, false), (41899, true)]);
    }
}
