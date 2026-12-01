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

impl AdbClient {
    pub async fn connect_raw(&self) -> AppResult<AdbStream> {
        AdbStream::connect(self.addr).await
    }

    /// host 服务：OKAY 后跟一个长度前缀字符串。
    pub async fn host_query(&self, req: &str) -> AppResult<String> {
        let mut s = self.connect_raw().await?;
        s.request(req).await?;
        s.read_length_prefixed().await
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
            Err(AppError::Adb(msg))
        }
    }

    pub async fn disconnect_device(&self, addr: &str) -> AppResult<String> {
        self.host_query(&format!("host:disconnect:{addr}")).await
    }

    pub async fn pair(&self, addr: &str, code: &str) -> AppResult<String> {
        let msg = self.host_query(&format!("host:pair:{code}:{addr}")).await?;
        if msg.to_lowercase().contains("success") {
            Ok(msg)
        } else {
            Err(AppError::Adb(msg))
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
