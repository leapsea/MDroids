//! adb server "smart socket" 协议的最底层封装。
//! 请求：4 位十六进制长度 + 负载；响应：OKAY / FAIL(+长度前缀消息)。

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{AppError, AppResult};

pub struct AdbStream {
    pub inner: TcpStream,
}

impl AdbStream {
    pub async fn connect(addr: std::net::SocketAddr) -> AppResult<Self> {
        let inner =
            TcpStream::connect(addr).await.map_err(|e| AppError::Adb(format!("无法连接 adb server({addr}): {e}")))?;
        inner.set_nodelay(true).ok();
        Ok(Self { inner })
    }

    /// 发送请求并读取状态。
    pub async fn request(&mut self, req: &str) -> AppResult<()> {
        let payload = format!("{:04x}{}", req.len(), req);
        self.inner.write_all(payload.as_bytes()).await?;
        self.read_status().await
    }

    pub async fn read_status(&mut self) -> AppResult<()> {
        let mut s = [0u8; 4];
        self.inner.read_exact(&mut s).await?;
        match &s {
            b"OKAY" => Ok(()),
            b"FAIL" => {
                let msg = self.read_length_prefixed().await.unwrap_or_default();
                Err(AppError::Adb(msg))
            }
            other => Err(AppError::Adb(format!("协议错误，未知状态: {}", String::from_utf8_lossy(other)))),
        }
    }

    /// 读取 4 位十六进制长度前缀的字符串。
    pub async fn read_length_prefixed(&mut self) -> AppResult<String> {
        let mut l = [0u8; 4];
        self.inner.read_exact(&mut l).await?;
        let len_str = std::str::from_utf8(&l).map_err(|_| AppError::Adb("长度前缀非法".into()))?;
        let len = usize::from_str_radix(len_str, 16).map_err(|_| AppError::Adb(format!("长度前缀非法: {len_str}")))?;
        let mut buf = vec![0u8; len];
        self.inner.read_exact(&mut buf).await?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    pub async fn read_to_end(mut self) -> AppResult<Vec<u8>> {
        let mut out = Vec::new();
        self.inner.read_to_end(&mut out).await?;
        Ok(out)
    }

    pub fn into_inner(self) -> TcpStream {
        self.inner
    }
}

/// shell 单引号转义，防止路径/包名中的特殊字符造成注入。
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
