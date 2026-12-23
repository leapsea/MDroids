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

    /// 读取 host 服务在 OKAY 之后的结果。多数服务直接返回长度前缀字符串；
    /// 部分服务（如 host:pair）会再发一次状态：`OKAY` 后跟结果，或 `FAIL` 后跟失败原因。
    /// 合法的长度前缀是十六进制数字，不会与 OKAY / FAIL 混淆。
    pub async fn read_reply(&mut self) -> AppResult<String> {
        let mut head = [0u8; 4];
        self.inner.read_exact(&mut head).await?;
        match &head {
            b"OKAY" => self.read_length_prefixed().await,
            b"FAIL" => Err(AppError::Adb(self.read_length_prefixed().await.unwrap_or_default())),
            _ => {
                let len_str = std::str::from_utf8(&head).map_err(|_| AppError::Adb("长度前缀非法".into()))?;
                let len =
                    usize::from_str_radix(len_str, 16).map_err(|_| AppError::Adb(format!("长度前缀非法: {len_str}")))?;
                let mut buf = vec![0u8; len];
                self.inner.read_exact(&mut buf).await?;
                Ok(String::from_utf8_lossy(&buf).into_owned())
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// 模拟 adb server：读完请求后原样写回 `reply`
    async fn reply_of(reply: &'static [u8]) -> AppResult<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut req = [0u8; 64];
            let _ = sock.read(&mut req).await;
            sock.write_all(reply).await.unwrap();
        });
        let mut s = AdbStream::connect(addr).await?;
        s.request("host:x").await?;
        s.read_reply().await
    }

    #[tokio::test]
    async fn host_reply_formats() {
        // 实测 adb 36 的 host:pair 失败响应：OKAY 后再跟 FAIL
        let err = reply_of(b"OKAYFAIL0027Failed: Unable to start pairing client.").await.unwrap_err();
        assert_eq!(err.to_string(), AppError::Adb("Failed: Unable to start pairing client.".into()).to_string());
        assert_eq!(reply_of(b"OKAYOKAY0005hello").await.unwrap(), "hello");
        assert_eq!(reply_of(b"OKAY0005hello").await.unwrap(), "hello");
        assert_eq!(reply_of(b"OKAY0000").await.unwrap(), "");
        assert!(reply_of(b"FAIL0004nope").await.is_err());
    }
}
