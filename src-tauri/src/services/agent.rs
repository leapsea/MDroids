//! WiFi 加速备份的宿主端。
//! 流程：推送 jar → 经 adb shell 以 app_process 启动（shell 流保持打开，关闭即退出）
//! → 读到 READY → 电脑直连 手机IP:端口 → 令牌认证 → LIST / GET。
//! 协议见 agent/src/com/mdroids/agent/Main.java。

use std::path::Path;
use std::time::Duration;

use tauri::AppHandle;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;

use super::files::{local_path_for, ProgressSink};
use super::filetimes;
use crate::adb::{sh_quote, AdbClient};
use crate::error::{with_timeout, AppError, AppResult};
use crate::toolchain::scrcpy_server::agent_jar_path;

const REMOTE_JAR: &str = "/data/local/tmp/mdroids-agent.jar";

/// 远端文件大小与本地一致则跳过推送。
pub async fn push_if_changed(adb: &AdbClient, serial: &str, local: &Path, remote: &str) -> AppResult<()> {
    let local_size = tokio::fs::metadata(local).await?.len();
    let mut sync = adb.sync(serial).await?;
    let (mode, size, _) = sync.stat(remote).await?;
    if mode != 0 && size as u64 == local_size {
        sync.quit().await;
        return Ok(());
    }
    let mut f = tokio::fs::File::open(local).await?;
    sync.push(&mut f, remote, 0o644, chrono::Utc::now().timestamp() as u32, |_| {}).await?;
    sync.quit().await;
    Ok(())
}

/// 取设备 WiFi IPv4：TCP 连接的设备直接用 serial 中的地址，否则查 wlan0。
pub async fn device_ip(adb: &AdbClient, serial: &str) -> AppResult<String> {
    if let Ok(addr) = serial.parse::<std::net::SocketAddr>() {
        return Ok(addr.ip().to_string());
    }
    let out = adb.shell(serial, "ip -f inet addr show wlan0").await?;
    out.lines()
        .find_map(|l| l.trim().strip_prefix("inet "))
        .and_then(|rest| rest.split('/').next())
        .map(|s| s.trim().to_string())
        .ok_or_else(|| AppError::msg("设备未连接 WiFi（wlan0 无 IPv4 地址）"))
}

struct AgentConn {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: tokio::net::tcp::OwnedWriteHalf,
}

impl AgentConn {
    async fn line(&mut self) -> AppResult<String> {
        let mut s = String::new();
        let n = self.reader.read_line(&mut s).await?;
        if n == 0 {
            return Err(AppError::msg("agent 连接已关闭"));
        }
        Ok(s.trim_end_matches(['\r', '\n']).to_string())
    }
    async fn send(&mut self, cmd: &str) -> AppResult<()> {
        self.writer.write_all(format!("{cmd}\n").as_bytes()).await?;
        Ok(())
    }
}

pub struct AgentFile {
    pub remote: String,
    pub size: u64,
    /// 修改时间（秒）
    pub mtime: i64,
}

#[allow(clippy::too_many_arguments)]
pub async fn backup(
    app: &AppHandle,
    adb: &AdbClient,
    serial: &str,
    paths: &[String],
    dest: &Path,
    port: u16,
    cancel: &CancellationToken,
    sink: &mut ProgressSink,
) -> AppResult<()> {
    let jar = agent_jar_path(app)?;
    push_if_changed(adb, serial, &jar, REMOTE_JAR).await?;
    let ip = device_ip(adb, serial).await?;
    let token = format!("{:016x}", rand::random::<u64>());

    // shell 流即 agent 的 stdin/stdout；drop 时 agent 读到 EOF 自行退出
    let mut shell = adb
        .open_service(
            serial,
            &format!("shell:CLASSPATH={REMOTE_JAR} app_process / com.mdroids.agent.Main {port} {}", sh_quote(&token)),
        )
        .await?
        .into_inner();
    let ready = with_timeout(15, "agent 启动", async {
        let mut buf = Vec::new();
        let mut b = [0u8; 256];
        loop {
            let n = shell.read(&mut b).await?;
            if n == 0 {
                return Err(AppError::msg(format!("agent 启动失败: {}", String::from_utf8_lossy(&buf).trim())));
            }
            buf.extend_from_slice(&b[..n]);
            if String::from_utf8_lossy(&buf).contains("READY") {
                return Ok(());
            }
        }
    })
    .await;
    ready?;

    let stream = with_timeout(10, "连接 agent", async {
        TcpStream::connect((ip.as_str(), port))
            .await
            .map_err(|e| AppError::msg(format!("无法直连 {ip}:{port}（需与电脑在同一局域网）: {e}")))
    })
    .await?;
    stream.set_nodelay(true).ok();
    let (r, w) = stream.into_split();
    let mut conn = AgentConn { reader: BufReader::with_capacity(256 * 1024, r), writer: w };
    conn.send(&token).await?;
    if conn.line().await? != "OK" {
        return Err(AppError::msg("agent 认证失败"));
    }

    for root in paths {
        if cancel.is_cancelled() {
            break;
        }
        conn.send(&format!("LIST {root}")).await?;
        let mut files = Vec::new();
        // 目录及其修改时间（毫秒；旧版 agent 恒为 0，此时跳过）
        let mut dirs: Vec<(String, i64)> = Vec::new();
        loop {
            let l = conn.line().await?;
            if l == "END" {
                break;
            }
            if let Some(err) = l.strip_prefix("ERR ") {
                return Err(AppError::msg(format!("agent LIST {root}: {err}")));
            }
            // F\t<size>\t<mtimeMillis>\t<absolute path> / D\t0\t<mtimeMillis>\t<absolute path>
            let mut parts = l.splitn(4, '\t');
            let (Some(kind), Some(size), Some(mtime), Some(path)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let mtime_ms = mtime.parse::<i64>().unwrap_or(0);
            match kind {
                "F" => files.push(AgentFile {
                    remote: path.to_string(),
                    size: size.parse().unwrap_or(0),
                    mtime: mtime_ms / 1000,
                }),
                "D" if mtime_ms > 0 => dirs.push((path.to_string(), mtime_ms / 1000)),
                _ => {}
            }
        }

        // 创建时间经 adb 查询 MediaStore（agent 只能拿到修改时间）
        let created = filetimes::media_created(adb, serial, root).await;
        for f in files {
            if cancel.is_cancelled() {
                break;
            }
            sink.file_started(&f.remote);
            conn.send(&format!("GET {}", f.remote)).await?;
            let head = conn.line().await?;
            let Some(size) = head.strip_prefix("OK ").and_then(|s| s.trim().parse::<u64>().ok()) else {
                tracing::debug!("agent 跳过 {}: {head}", f.remote);
                continue;
            };
            let local = local_path_for(dest, &f.remote);
            if let Some(p) = local.parent() {
                tokio::fs::create_dir_all(p).await?;
            }
            let mut out = tokio::fs::File::create(&local).await?;
            let mut remaining = size;
            let mut buf = vec![0u8; 256 * 1024];
            while remaining > 0 {
                let want = remaining.min(buf.len() as u64) as usize;
                let n = conn.reader.read(&mut buf[..want]).await?;
                if n == 0 {
                    return Err(AppError::msg("agent 传输中断"));
                }
                out.write_all(&buf[..n]).await?;
                remaining -= n as u64;
                sink.bytes(n as u64);
            }
            out.flush().await?;
            drop(out);
            filetimes::apply(&local, f.mtime, created.get(&f.remote).copied());
            sink.file_done();
            let _ = f.size;
        }
        // 目录时间最后写（由深到浅），避免写入子项再刷新父目录
        for (dir, mtime) in dirs.iter().rev() {
            let local = local_path_for(dest, dir);
            if local.is_dir() {
                filetimes::apply(&local, *mtime, created.get(dir).copied());
            }
        }
    }
    let _ = conn.send("QUIT").await;
    let _ = tokio::time::timeout(Duration::from_millis(500), shell.shutdown()).await;
    Ok(())
}
