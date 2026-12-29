//! adb sync 协议：LIST / STAT / RECV / SEND。
//! 报文：4 字节 ID + u32(LE) 长度/参数 + 负载。

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::error::{AppError, AppResult};

pub const S_IFMT: u32 = 0o170000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFLNK: u32 = 0o120000;

const MAX_DATA: usize = 64 * 1024;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteEntry {
    pub name: String,
    pub mode: u32,
    pub size: u64,
    pub mtime: u32,
    pub is_dir: bool,
    pub is_link: bool,
}

pub struct SyncConn {
    s: TcpStream,
}

impl SyncConn {
    pub fn new(s: TcpStream) -> Self {
        Self { s }
    }

    async fn send(&mut self, id: &[u8; 4], data: &[u8]) -> AppResult<()> {
        let mut buf = Vec::with_capacity(8 + data.len());
        buf.extend_from_slice(id);
        buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
        buf.extend_from_slice(data);
        self.s.write_all(&buf).await?;
        Ok(())
    }

    async fn read_u32(&mut self) -> AppResult<u32> {
        let mut b = [0u8; 4];
        self.s.read_exact(&mut b).await?;
        Ok(u32::from_le_bytes(b))
    }

    async fn read_id(&mut self) -> AppResult<[u8; 4]> {
        let mut b = [0u8; 4];
        self.s.read_exact(&mut b).await?;
        Ok(b)
    }

    async fn read_fail(&mut self) -> AppError {
        match self.read_u32().await {
            Ok(len) => {
                let mut msg = vec![0u8; len as usize];
                if self.s.read_exact(&mut msg).await.is_ok() {
                    return AppError::Adb(String::from_utf8_lossy(&msg).into_owned());
                }
                AppError::Adb("sync FAIL".into())
            }
            Err(e) => e,
        }
    }

    pub async fn list(&mut self, path: &str) -> AppResult<Vec<RemoteEntry>> {
        self.send(b"LIST", path.as_bytes()).await?;
        let mut out = Vec::new();
        loop {
            let id = self.read_id().await?;
            match &id {
                b"DENT" | b"DONE" => {
                    let mode = self.read_u32().await?;
                    let size = self.read_u32().await?;
                    let mtime = self.read_u32().await?;
                    let namelen = self.read_u32().await?;
                    if &id == b"DONE" {
                        break;
                    }
                    let mut name = vec![0u8; namelen as usize];
                    self.s.read_exact(&mut name).await?;
                    let name = String::from_utf8_lossy(&name).into_owned();
                    if name == "." || name == ".." {
                        continue;
                    }
                    out.push(RemoteEntry {
                        name,
                        mode,
                        size: size as u64,
                        mtime,
                        is_dir: mode & S_IFMT == S_IFDIR,
                        is_link: mode & S_IFMT == S_IFLNK,
                    });
                }
                b"FAIL" => return Err(self.read_fail().await),
                other => return Err(AppError::Adb(format!("LIST 响应非法: {}", String::from_utf8_lossy(other)))),
            }
        }
        Ok(out)
    }

    /// 返回 (mode, size, mtime)；mode == 0 表示不存在。
    pub async fn stat(&mut self, path: &str) -> AppResult<(u32, u32, u32)> {
        self.send(b"STAT", path.as_bytes()).await?;
        let id = self.read_id().await?;
        if &id != b"STAT" {
            return Err(AppError::Adb("STAT 响应非法".into()));
        }
        Ok((self.read_u32().await?, self.read_u32().await?, self.read_u32().await?))
    }

    /// 拉取远端文件写入 `w`，每收到一块调用 `on_chunk(本块字节数)`。
    pub async fn pull<W, F>(&mut self, path: &str, w: &mut W, mut on_chunk: F) -> AppResult<u64>
    where
        W: AsyncWrite + Unpin,
        F: FnMut(u64),
    {
        self.send(b"RECV", path.as_bytes()).await?;
        let mut total = 0u64;
        let mut buf = vec![0u8; MAX_DATA];
        loop {
            let id = self.read_id().await?;
            match &id {
                b"DATA" => {
                    let len = self.read_u32().await? as usize;
                    if len > buf.len() {
                        buf.resize(len, 0);
                    }
                    self.s.read_exact(&mut buf[..len]).await?;
                    w.write_all(&buf[..len]).await?;
                    total += len as u64;
                    on_chunk(len as u64);
                }
                b"DONE" => {
                    let _ = self.read_u32().await?;
                    break;
                }
                b"FAIL" => return Err(self.read_fail().await),
                other => return Err(AppError::Adb(format!("RECV 响应非法: {}", String::from_utf8_lossy(other)))),
            }
        }
        w.flush().await?;
        Ok(total)
    }

    /// `on_bytes` 在每个数据块写出后回调本次写出的字节数，用于上报进度。
    pub async fn push<R, F>(&mut self, r: &mut R, remote: &str, mode: u32, mtime: u32, mut on_bytes: F) -> AppResult<u64>
    where
        R: AsyncRead + Unpin,
        F: FnMut(u64),
    {
        let header = format!("{remote},{mode}");
        self.send(b"SEND", header.as_bytes()).await?;
        let mut buf = vec![0u8; MAX_DATA];
        let mut total = 0u64;
        loop {
            let n = r.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            self.send(b"DATA", &buf[..n]).await?;
            total += n as u64;
            on_bytes(n as u64);
        }
        let mut done = Vec::with_capacity(8);
        done.extend_from_slice(b"DONE");
        done.extend_from_slice(&mtime.to_le_bytes());
        self.s.write_all(&done).await?;
        let id = self.read_id().await?;
        match &id {
            b"OKAY" => {
                let _ = self.read_u32().await?;
                Ok(total)
            }
            b"FAIL" => Err(self.read_fail().await),
            _ => Err(AppError::Adb("SEND 响应非法".into())),
        }
    }

    pub async fn quit(mut self) {
        let _ = self.send(b"QUIT", &[]).await;
    }
}
