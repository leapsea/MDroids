//! 高层 adb 客户端：直接与本机 adb server(5037) 通信，不派生 adb 子进程，
//! 因此上百台设备并发操作时没有进程创建开销。

use std::net::{Ipv4Addr, SocketAddr};

use super::protocol::AdbStream;
use super::sync::SyncConn;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone)]
pub struct AdbDeviceEntry {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub product: Option<String>,
}

pub struct AdbClient {
    addr: SocketAddr,
}

impl Default for AdbClient {
    fn default() -> Self {
        Self { addr: SocketAddr::from((Ipv4Addr::LOCALHOST, 5037)) }
    }
}

/// 本地网络被系统拦截时的处理办法。macOS 对局域网访问有单独的隐私权限，未授权时连接返回 No route to host；
/// adb server 的权限取决于启动它的程序，因此授权后要由 MDroids 重新启动 adb server
const LOCAL_NETWORK_HINT: &str = if cfg!(target_os = "macos") {
    "macOS 阻止了 adb 访问局域网：请在「系统设置 → 隐私与安全性 → 本地网络」中允许 MDroids（开发运行时为「终端」），然后在仪表盘点击「重启 adb server」"
} else {
    "无法访问该局域网地址：请确认设备与电脑在同一局域网，且 IP 正确"
};

/// 配对端口连不上时的原因，由 [`AdbClient::pair_probe`] 判断
#[derive(Debug, Clone, Copy, PartialEq)]
enum PairReach {
    /// 设备可达（端口拒绝连接）：配对端口填错或弹窗已关闭
    Reachable,
    /// 局域网访问被拦截
    Blocked,
    /// 设备不可达（超时等）
    Unreachable,
}

/// 地址是否为局域网地址（私有、链路本地、回环）；公网地址的 No route to host 与本地网络权限无关
fn is_lan_addr(addr: &str) -> bool {
    let host = addr.rsplit_once(':').map_or(addr, |(h, _)| h).trim_matches(['[', ']']);
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_private() || ip.is_link_local() || ip.is_loopback(),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_unicast_link_local() || ip.is_unique_local() || ip.is_loopback(),
        Err(_) => false,
    }
}

fn is_no_route(msg: &str) -> bool {
    msg.to_lowercase().contains("no route to host")
}

/// adb connect 失败消息：局域网地址报 No route to host 时补充本地网络权限说明
fn connect_hint(addr: &str, msg: &str) -> String {
    if is_no_route(msg) && is_lan_addr(addr) {
        format!("{LOCAL_NETWORK_HINT}（{}）", msg.trim())
    } else {
        msg.to_string()
    }
}

/// 为常见的配对失败原因补充中文说明，保留 adb 原文便于排查。
/// `reach`：配对端口连不上时的探测结果，没有探测时为 None
fn pair_hint(msg: &str, reach: Option<PairReach>) -> String {
    let lower = msg.to_lowercase();
    let hint = if lower.contains("unable to start pairing client") {
        match reach {
            Some(PairReach::Blocked) => LOCAL_NETWORK_HINT,
            Some(PairReach::Unreachable) => "无法访问该设备：请确认手机与电脑在同一局域网，且 IP 与配对弹窗显示一致",
            _ => "无法连上配对端口：请确认手机仍停留在配对码弹窗，且 IP 和配对端口与弹窗显示一致（配对端口不是无线调试主页上的连接端口）",
        }
    } else if lower.contains("wrong password") {
        "配对码错误，或手机已关闭配对弹窗：请重新打开配对码后再试"
    } else {
        return msg.to_string();
    };
    format!("{hint}（{}）", msg.trim())
}

impl AdbClient {
    pub async fn connect_raw(&self) -> AppResult<AdbStream> {
        AdbStream::connect(self.addr).await
    }

    /// host 服务：OKAY 后跟一个长度前缀字符串；兼容 OKAY 后再跟一次 OKAY / FAIL 状态的服务（如 host:pair）。
    pub async fn host_query(&self, req: &str) -> AppResult<String> {
        let mut s = self.connect_raw().await?;
        s.request(req).await?;
        s.read_reply().await
        // 旧逻辑：host:pair 失败时返回 OKAY + FAIL，这里会把 FAIL 当作长度前缀解析，报「长度前缀非法: FAIL」
        // s.read_length_prefixed().await
    }

    pub async fn server_version(&self) -> AppResult<u32> {
        let v = self.host_query("host:version").await?;
        u32::from_str_radix(v.trim(), 16).map_err(|_| AppError::Adb(format!("版本号非法: {v}")))
    }

    pub async fn kill_server(&self) -> AppResult<()> {
        let mut s = self.connect_raw().await?;
        s.request("host:kill").await
    }

    pub async fn devices(&self) -> AppResult<Vec<AdbDeviceEntry>> {
        Ok(parse_devices(&self.host_query("host:devices-l").await?))
    }

    /// 长连接：之后每次设备变化，server 推送一个长度前缀的完整列表。
    pub async fn track_devices(&self) -> AppResult<AdbStream> {
        let mut s = self.connect_raw().await?;
        s.request("host:track-devices-l").await?;
        Ok(s)
    }

    pub async fn connect_device(&self, addr: &str) -> AppResult<String> {
        let msg = self.host_query(&format!("host:connect:{addr}")).await?;
        if msg.contains("connected to") {
            Ok(msg)
        } else {
            Err(AppError::Adb(connect_hint(addr, &msg)))
            // 旧逻辑：原样返回，本地网络权限被拦截时只有 No route to host
            // Err(AppError::Adb(msg))
        }
    }

    pub async fn disconnect_device(&self, addr: &str) -> AppResult<String> {
        self.host_query(&format!("host:disconnect:{addr}")).await
    }

    pub async fn pair(&self, addr: &str, code: &str) -> AppResult<String> {
        let res = self.host_query(&format!("host:pair:{code}:{addr}")).await;
        match res {
            Ok(msg) if msg.to_lowercase().contains("success") => Ok(msg),
            Ok(msg) | Err(AppError::Adb(msg)) => {
                // adb 不给出连不上的具体原因，探测后再给出提示
                let reach = if msg.to_lowercase().contains("unable to start pairing client") {
                    Some(self.pair_probe(addr).await)
                } else {
                    None
                };
                Err(AppError::Adb(pair_hint(&msg, reach)))
            }
            Err(e) => Err(e),
        }
    }

    /// 判断配对端口连不上的原因：让 adb server 连接同一设备的 1 号端口（通常未开放）。
    /// 必须经 adb server 探测，因为能否访问局域网取决于 adb server 自身的权限；
    /// 不探测配对端口本身，避免打断手机上的配对弹窗。连接失败不会在 adb 中留下设备记录。
    async fn pair_probe(&self, addr: &str) -> PairReach {
        let Some((host, _)) = addr.rsplit_once(':') else { return PairReach::Unreachable };
        let res = crate::error::with_timeout(5, "探测设备", self.host_query(&format!("host:connect:{host}:1"))).await;
        let msg = match res {
            Ok(m) | Err(AppError::Adb(m)) => m.to_lowercase(),
            Err(_) => return PairReach::Unreachable,
        };
        if is_no_route(&msg) && is_lan_addr(addr) {
            PairReach::Blocked
        } else if msg.contains("refused") || msg.contains("connected to") {
            if msg.contains("connected to") {
                // 1 号端口意外可连：立即断开，不留下连接
                let _ = self.disconnect_device(&format!("{host}:1")).await;
            }
            PairReach::Reachable
        } else {
            PairReach::Unreachable
        }
    }

    /// adb server 自带的 mdns 结果：每行 `name\ttype\tip:port`
    pub async fn mdns_services(&self) -> AppResult<String> {
        self.host_query("host:mdns:services").await
    }

    /// 切换到指定设备的传输，再打开设备端服务（shell:/exec:/sync:/localabstract: 等）。
    pub async fn open_service(&self, serial: &str, service: &str) -> AppResult<AdbStream> {
        let mut s = self.connect_raw().await?;
        s.request(&format!("host:transport:{serial}")).await?;
        s.request(service).await?;
        Ok(s)
    }

    pub async fn shell(&self, serial: &str, cmd: &str) -> AppResult<String> {
        let s = self.open_service(serial, &format!("shell:{cmd}")).await?;
        Ok(String::from_utf8_lossy(&s.read_to_end().await?).into_owned())
    }

    /// exec: 不经过 pty，适合二进制输出（如 screencap -p）。
    pub async fn exec(&self, serial: &str, cmd: &str) -> AppResult<Vec<u8>> {
        self.open_service(serial, &format!("exec:{cmd}")).await?.read_to_end().await
    }

    pub async fn sync(&self, serial: &str) -> AppResult<SyncConn> {
        let s = self.open_service(serial, "sync:").await?;
        Ok(SyncConn::new(s.into_inner()))
    }

    pub async fn reboot(&self, serial: &str) -> AppResult<()> {
        let s = self.open_service(serial, "reboot:").await?;
        let _ = s.read_to_end().await;
        Ok(())
    }

    pub async fn tcpip(&self, serial: &str, port: u16) -> AppResult<String> {
        let s = self.open_service(serial, &format!("tcpip:{port}")).await?;
        Ok(String::from_utf8_lossy(&s.read_to_end().await?).into_owned())
    }
}

fn parse_devices(text: &str) -> Vec<AdbDeviceEntry> {
    text.lines()
        .filter_map(|line| {
            let mut it = line.split_whitespace();
            let serial = it.next()?.to_string();
            let state = it.next()?.to_string();
            let mut model = None;
            let mut product = None;
            for kv in it {
                if let Some(v) = kv.strip_prefix("model:") {
                    model = Some(v.replace('_', " "));
                } else if let Some(v) = kv.strip_prefix("product:") {
                    product = Some(v.to_string());
                }
            }
            Some(AdbDeviceEntry { serial, state, model, product })
        })
        .collect()
}

pub fn parse_device_list(text: &str) -> Vec<AdbDeviceEntry> {
    parse_devices(text)
}

#[cfg(test)]
mod pair_tests {
    use super::*;

    #[test]
    fn pair_failure_hints() {
        let fail = "Failed: Unable to start pairing client.";
        assert!(pair_hint(fail, None).starts_with("无法连上配对端口"));
        assert!(pair_hint(fail, Some(PairReach::Reachable)).starts_with("无法连上配对端口"));
        assert!(pair_hint(fail, Some(PairReach::Blocked)).starts_with(LOCAL_NETWORK_HINT));
        assert!(pair_hint(fail, Some(PairReach::Unreachable)).starts_with("无法访问该设备"));
        assert!(pair_hint("Failed: Wrong password or connection was dropped.", None).starts_with("配对码错误"));
        assert_eq!(pair_hint("other", None), "other");
    }

    #[test]
    fn connect_no_route_hint() {
        let msg = "failed to connect to '192.168.50.99:5555': No route to host";
        assert!(connect_hint("192.168.50.99:5555", msg).starts_with(LOCAL_NETWORK_HINT));
        assert!(connect_hint("[fe80::1]:5555", msg).starts_with(LOCAL_NETWORK_HINT));
        // 公网地址、主机名、其他错误不加本地网络说明
        assert_eq!(connect_hint("8.8.8.8:5555", msg), msg);
        assert_eq!(connect_hint("adb-x._adb-tls-connect._tcp", msg), msg);
        let refused = "failed to connect to '192.168.50.99:5555': Connection refused";
        assert_eq!(connect_hint("192.168.50.99:5555", refused), refused);
    }

    /// 本机 adb server 验证：向不存在的配对端口配对，应返回 adb 的失败原因而不是协议错误；
    /// 可选 MDROIDS_TEST_PAIR=<局域网 ip:port> 查看对真实地址的判断
    /// cargo test --lib real_server_pair_failure -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn real_server_pair_failure() {
        let adb = AdbClient::default();
        let err = adb.pair("127.0.0.1:1", "123456").await.unwrap_err().to_string();
        println!("{err}");
        assert!(err.contains("无法连上配对端口"), "{err}");
        if let Ok(addr) = std::env::var("MDROIDS_TEST_PAIR") {
            println!("{addr}: {}", adb.pair(&addr, "123456").await.unwrap_err());
            println!("devices: {:?}", adb.host_query("host:devices").await);
        }
    }
}
