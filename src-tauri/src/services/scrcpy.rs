//! scrcpy 会话：推送 scrcpy-server，经 adb 直接连接设备 localabstract socket（无需 forward 端口），
//! 视频包原样经 Tauri Channel 二进制推给前端，由 WebCodecs 解码；控制消息由前端以 JSON 描述，
//! 这里序列化为 scrcpy 控制协议的二进制格式。
//!
//! 按 scrcpy-server v5 协议实现（v5 起与 v3/v4 流格式不兼容，见 config::MIN_SCRCPY_MAJOR）：
//!   视频流 = [设备名 64B][codec id u32] 后接若干 12 字节头，头首位为 1 是 session 包（仅含宽高），
//!   为 0 是媒体包 [pts_flags u64][len u32][packet...]。
//!
//! 前端收到的二进制消息格式：
//!   [0x01][pts_flags: u64 BE][packet...]  视频包（pts_flags 第 62 位=配置包，第 61 位=关键帧，原样转发）
//!   [0x02]                                 会话结束
//! session 包不转发：前端以解码帧的实际尺寸为准，旋转等尺寸变化随新的配置包与帧自然生效。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::AppHandle;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::agent::push_if_changed;
use crate::adb::AdbClient;
use crate::config::ConfigStore;
use crate::error::{AppError, AppResult};
use crate::toolchain::scrcpy_server::ensure_server;
use super::screenshot::{ScreenshotService, ThumbPause};

const REMOTE_SERVER: &str = "/data/local/tmp/scrcpy-server.jar";
/// 启动耗时计时器：每个阶段结束时以 debug 级别输出「本阶段耗时 / 累计耗时」，
/// 用于定位投屏启动慢在哪一步（日志前缀统一为 `scrcpy 启动[serial]`，便于 grep）。
struct StartTimer {
    serial: String,
    begin: Instant,
    last: Instant,
}

impl StartTimer {
    fn new(serial: &str) -> Self {
        let now = Instant::now();
        tracing::debug!("scrcpy 启动[{serial}] 开始");
        Self { serial: serial.to_string(), begin: now, last: now }
    }

    fn stage(&mut self, name: &str, detail: impl std::fmt::Display) {
        let now = Instant::now();
        tracing::debug!(
            "scrcpy 启动[{}] {name}: {} ms（累计 {} ms）{detail}",
            self.serial,
            (now - self.last).as_millis(),
            (now - self.begin).as_millis(),
        );
        self.last = now;
    }
}

/// 等待设备端 server 就绪的轮询间隔：每次失败的探测本身只需十几毫秒，间隔越短越早发现就绪
const READY_POLL_INTERVAL: Duration = Duration::from_millis(25);
/// 等待设备端 server 就绪的总时长上限（原为 80 次 × 100ms ≈ 8 秒，保持不变）
const READY_TIMEOUT: Duration = Duration::from_secs(8);

/// 通用手指指针 ID（POINTER_ID_GENERIC_FINGER = -2）
const POINTER_ID_FINGER: u64 = (-2i64) as u64;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ControlMsg {
    #[serde(rename_all = "camelCase")]
    Key {
        action: u8,
        keycode: u32,
        repeat: u32,
        metastate: u32,
    },
    Text {
        text: String,
    },
    #[serde(rename_all = "camelCase")]
    Touch {
        action: u8,
        x: i32,
        y: i32,
        width: u16,
        height: u16,
        pressure: f32,
    },
    #[serde(rename_all = "camelCase")]
    Scroll {
        x: i32,
        y: i32,
        width: u16,
        height: u16,
        hscroll: f32,
        vscroll: f32,
    },
    BackOrScreenOn {
        action: u8,
    },
    ExpandNotificationPanel,
    ExpandSettingsPanel,
    CollapsePanels,
    SetDisplayPower {
        on: bool,
    },
    RotateDevice,
}

fn float_to_u16fp(f: f32) -> u16 {
    let f = f.clamp(0.0, 1.0);
    let u = (f * 65536.0) as u32;
    u.min(0xffff) as u16
}

fn float_to_i16fp(f: f32) -> i16 {
    let f = f.clamp(-1.0, 1.0);
    let i = (f * 32768.0) as i32;
    i.clamp(-0x8000, 0x7fff) as i16
}

impl ControlMsg {
    /// 按 scrcpy control_msg 序列化（大端）。所用类型 0–11 的格式在 v3 → v5 间未变，v5 只追加了新类型。
    pub fn serialize(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(32);
        match self {
            ControlMsg::Key { action, keycode, repeat, metastate } => {
                b.push(0);
                b.push(*action);
                b.extend_from_slice(&keycode.to_be_bytes());
                b.extend_from_slice(&repeat.to_be_bytes());
                b.extend_from_slice(&metastate.to_be_bytes());
            }
            ControlMsg::Text { text } => {
                let bytes = text.as_bytes();
                let len = bytes.len().min(300);
                b.push(1);
                b.extend_from_slice(&(len as u32).to_be_bytes());
                b.extend_from_slice(&bytes[..len]);
            }
            ControlMsg::Touch { action, x, y, width, height, pressure } => {
                b.push(2);
                b.push(*action);
                b.extend_from_slice(&POINTER_ID_FINGER.to_be_bytes());
                b.extend_from_slice(&x.to_be_bytes());
                b.extend_from_slice(&y.to_be_bytes());
                b.extend_from_slice(&width.to_be_bytes());
                b.extend_from_slice(&height.to_be_bytes());
                b.extend_from_slice(&float_to_u16fp(*pressure).to_be_bytes());
                b.extend_from_slice(&0u32.to_be_bytes()); // action_button
                b.extend_from_slice(&0u32.to_be_bytes()); // buttons
            }
            ControlMsg::Scroll { x, y, width, height, hscroll, vscroll } => {
                b.push(3);
                b.extend_from_slice(&x.to_be_bytes());
                b.extend_from_slice(&y.to_be_bytes());
                b.extend_from_slice(&width.to_be_bytes());
                b.extend_from_slice(&height.to_be_bytes());
                // 协议值 = 滚动量 / 16，再转 i16 定点
                b.extend_from_slice(&float_to_i16fp(*hscroll / 16.0).to_be_bytes());
                b.extend_from_slice(&float_to_i16fp(*vscroll / 16.0).to_be_bytes());
                b.extend_from_slice(&0u32.to_be_bytes());
            }
            ControlMsg::BackOrScreenOn { action } => {
                b.push(4);
                b.push(*action);
            }
            ControlMsg::ExpandNotificationPanel => b.push(5),
            ControlMsg::ExpandSettingsPanel => b.push(6),
            ControlMsg::CollapsePanels => b.push(7),
            ControlMsg::SetDisplayPower { on } => {
                b.push(10);
                b.push(*on as u8);
            }
            ControlMsg::RotateDevice => b.push(11),
        }
        b
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub id: String,
    pub serial: String,
    pub device_name: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
}

struct Session {
    control_tx: mpsc::Sender<ControlMsg>,
    cancel: CancellationToken,
}

pub struct ScrcpyService {
    app: AppHandle,
    adb: Arc<AdbClient>,
    config: Arc<ConfigStore>,
    /// 启动期间暂停该设备的截图轮询，减少与 server 启动争抢设备 CPU
    screenshots: Arc<ScreenshotService>,
    sessions: Arc<std::sync::Mutex<HashMap<String, Session>>>,
}

impl ScrcpyService {
    pub fn new(app: AppHandle, adb: Arc<AdbClient>, config: Arc<ConfigStore>, screenshots: Arc<ScreenshotService>) -> Self {
        Self { app, adb, config, screenshots, sessions: Arc::new(std::sync::Mutex::new(HashMap::new())) }
    }

    pub async fn start(&self, serial: &str, channel: Channel<InvokeResponseBody>) -> AppResult<SessionInfo> {
        let mut timer = StartTimer::new(serial);
        // 从启动开始暂停截图，直到首个关键帧到达（或启动失败时随作用域结束恢复）
        let thumb_pause = self.screenshots.pause(serial);
        let remote = self.config.scrcpy_remote();
        let s = self.config.settings().scrcpy;
        let need_download = crate::toolchain::scrcpy_server::server_path(&self.app, &remote.version)
            .map(|p| !p.exists())
            .unwrap_or(false);
        let local = ensure_server(&self.app, &remote).await?;
        timer.stage(
            "准备本地 server",
            format_args!(
                " v{}{} max_size={} bit_rate={} max_fps={}",
                remote.version,
                if need_download { "（本地缺失，已从网络下载）" } else { "" },
                s.max_size,
                s.video_bit_rate,
                s.max_fps
            ),
        );
        push_if_changed(&self.adb, serial, &local, REMOTE_SERVER).await?;
        timer.stage("检查/推送 server 到设备", "");

        let scid = format!("{:08x}", rand::random::<u32>() & 0x7fff_ffff);
        let cmd = format!(
            "shell:CLASSPATH={REMOTE_SERVER} app_process / com.genymobile.scrcpy.Server {ver} \
             scid={scid} log_level=info audio=false control=true tunnel_forward=true \
             video_codec=h264 max_size={max_size} video_bit_rate={bit_rate} max_fps={fps} \
             stay_awake={stay_awake} show_touches={show_touches} power_off_on_close={poc} \
             clipboard_autosync=false cleanup=true send_device_meta=true send_frame_meta=true \
             send_dummy_byte=true send_stream_meta=true",
            ver = remote.version,
            max_size = s.max_size,
            bit_rate = s.video_bit_rate,
            fps = s.max_fps,
            stay_awake = s.stay_awake,
            show_touches = s.show_touches,
            poc = s.power_off_on_close,
        );
        let server_stream = self.adb.open_service(serial, &cmd).await?.into_inner();
        timer.stage("下发 app_process 启动命令", "");
        // 立即开始读取设备端 server 输出，日志时间戳才能反映真实启动进度。
        // 启动中途失败时 guard 被丢弃并取消令牌，drain 任务随之关闭 shell 连接、结束 server（与原先丢弃 server_stream 等效）
        let cancel = CancellationToken::new();
        let start_guard = cancel.clone().drop_guard();
        spawn_server_drain(server_stream, cancel.clone());
        let socket = format!("localabstract:scrcpy_{scid}");

        // 第一个连接为视频流，服务端就绪后会先发 1 字节 dummy
        let mut video: Option<TcpStream> = None;
        // 轮询诊断：尝试次数、单次 open_service 最长耗时、最后一次失败原因
        let mut attempts = 0u32;
        let mut slowest_open = Duration::ZERO;
        let mut last_err = String::new();
        let ready_deadline = Instant::now() + READY_TIMEOUT;
        // 原轮询：for _ in 0..80 { … sleep(100ms) }，按次数计；现改为按截止时间计，间隔见 READY_POLL_INTERVAL
        while Instant::now() < ready_deadline {
            attempts += 1;
            let t = Instant::now();
            let opened = self.adb.open_service(serial, &socket).await;
            slowest_open = slowest_open.max(t.elapsed());
            match opened {
                Ok(st) => {
                    let mut st = st.into_inner();
                    let mut b = [0u8; 1];
                    let t = Instant::now();
                    match tokio::time::timeout(Duration::from_secs(5), st.read_exact(&mut b)).await {
                        Ok(Ok(_)) => {
                            video = Some(st);
                            break;
                        }
                        Ok(Err(e)) => last_err = format!("读取 dummy 字节失败: {e}"),
                        Err(_) => last_err = format!("等待 dummy 字节超时（{} ms）", t.elapsed().as_millis()),
                    }
                }
                Err(e) => last_err = e.to_string(),
            }
            tokio::time::sleep(READY_POLL_INTERVAL).await;
            // tokio::time::sleep(Duration::from_millis(100)).await;
        }
        timer.stage(
            "等待设备端 server 就绪（视频 socket）",
            format_args!(
                " 尝试 {attempts} 次，单次连接最长 {} ms{}",
                slowest_open.as_millis(),
                if last_err.is_empty() { String::new() } else { format!("，最后一次失败：{last_err}") }
            ),
        );
        let mut video = video.ok_or_else(|| AppError::msg("scrcpy-server 启动超时"))?;
        let control = self.adb.open_service(serial, &socket).await?.into_inner();
        timer.stage("连接控制 socket", "");

        let mut name = [0u8; 64];
        video.read_exact(&mut name).await?;
        let device_name = String::from_utf8_lossy(&name).trim_end_matches('\0').to_string();
        // v5 视频头只有 codec id；0 = 设备主动禁用视频流，1 = 服务端配置错误
        let mut codec_buf = [0u8; 4];
        video.read_exact(&mut codec_buf).await?;
        let codec_id = u32::from_be_bytes(codec_buf);
        if codec_id <= 1 {
            return Err(AppError::msg("scrcpy-server 未能启动视频流（设备不支持当前编码配置）"));
        }
        let codec = String::from_utf8_lossy(&codec_buf).into_owned();
        // 紧随其后的第一个头必须是 session 包，携带初始视频尺寸
        let mut first = [0u8; 12];
        video.read_exact(&mut first).await?;
        if !is_session_header(&first) {
            return Err(AppError::msg("scrcpy-server 协议不匹配：缺少 session 包"));
        }
        let (width, height) = session_size(&first);
        timer.stage("读取设备信息与视频头", format_args!(" {device_name} {width}x{height}"));

        let id = format!("sc-{scid}");
        // 启动成功：令牌交给会话管理，不再因离开作用域而取消
        start_guard.disarm();
        let (tx, rx) = mpsc::channel::<ControlMsg>(256);
        self.sessions
            .lock()
            .expect("sessions lock")
            .insert(id.clone(), Session { control_tx: tx.clone(), cancel: cancel.clone() });

        spawn_video_pump(video, channel, cancel.clone(), self.sessions.clone(), id.clone(), timer, thumb_pause);
        spawn_control_pump(control, rx, cancel.clone());

        if s.turn_screen_off {
            let tx = tx.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(800)).await;
                let _ = tx.send(ControlMsg::SetDisplayPower { on: false }).await;
            });
        }

        Ok(SessionInfo { id, serial: serial.to_string(), device_name, codec, width, height })
    }

    pub async fn control(&self, id: &str, msg: ControlMsg) -> AppResult<()> {
        let tx = self
            .sessions
            .lock()
            .expect("sessions lock")
            .get(id)
            .map(|s| s.control_tx.clone())
            .ok_or_else(|| AppError::msg("投屏会话不存在"))?;
        tx.send(msg).await.map_err(|_| AppError::msg("投屏会话已结束"))
    }

    pub fn stop(&self, id: &str) {
        if let Some(s) = self.sessions.lock().expect("sessions lock").remove(id) {
            s.cancel.cancel();
        }
    }
}

fn spawn_video_pump(
    mut video: TcpStream,
    channel: Channel<InvokeResponseBody>,
    cancel: CancellationToken,
    sessions: Arc<std::sync::Mutex<HashMap<String, Session>>>,
    id: String,
    mut timer: StartTimer,
    thumb_pause: ThumbPause,
) {
    tauri::async_runtime::spawn(async move {
        // 首个配置包 / 首个关键帧到达时各记录一次，覆盖「编码器出首帧 + 网络传输」的耗时
        let mut seen_config = false;
        let mut seen_key = false;
        // 首个关键帧到达后恢复截图；视频流提前结束时随任务结束恢复
        let mut thumb_pause = Some(thumb_pause);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                r = read_packet(&mut video) => match r {
                    Ok(msg) => {
                        if !seen_key && msg.len() >= 9 && msg[0] == 0x01 {
                            let flags = u64::from_be_bytes(msg[1..9].try_into().unwrap_or([0; 8]));
                            if !seen_config && flags & (1 << 62) != 0 {
                                seen_config = true;
                                timer.stage("收到首个配置包（SPS/PPS）", "");
                            } else if flags & (1 << 61) != 0 {
                                seen_key = true;
                                thumb_pause.take();
                                timer.stage("收到首个关键帧（已转发前端，启动完成）", format_args!(" {} 字节", msg.len() - 9));
                            }
                        }
                        if channel.send(InvokeResponseBody::Raw(msg)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        tracing::info!("scrcpy 视频流结束: {e}");
                        break;
                    }
                }
            }
        }
        let _ = channel.send(InvokeResponseBody::Raw(vec![2]));
        cancel.cancel();
        sessions.lock().expect("sessions lock").remove(&id);
    });
}

/// 12 字节头首位为 1 表示 session 包（v5 协议）
fn is_session_header(hdr: &[u8; 12]) -> bool {
    hdr[0] & 0x80 != 0
}

fn session_size(hdr: &[u8; 12]) -> (u32, u32) {
    (
        u32::from_be_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]),
        u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]),
    )
}

/// 读取下一个媒体包；中途的 session 包（旋转、分辨率变化）只记日志后跳过
async fn read_packet(video: &mut TcpStream) -> AppResult<Vec<u8>> {
    let mut hdr = [0u8; 12];
    loop {
        video.read_exact(&mut hdr).await?;
        if !is_session_header(&hdr) {
            break;
        }
        let (w, h) = session_size(&hdr);
        tracing::debug!("scrcpy session 变更: {w}x{h}");
    }
    let len = u32::from_be_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    if len > 32 * 1024 * 1024 {
        return Err(AppError::msg("视频包长度异常"));
    }
    let mut msg = vec![0u8; 9 + len];
    msg[0] = 1;
    msg[1..9].copy_from_slice(&hdr[0..8]);
    video.read_exact(&mut msg[9..]).await?;
    Ok(msg)
}

fn spawn_control_pump(control: TcpStream, mut rx: mpsc::Receiver<ControlMsg>, cancel: CancellationToken) {
    let (mut r, mut w) = control.into_split();
    let c1 = cancel.clone();
    // 设备 → 电脑 的消息（剪贴板等）当前不使用，读掉避免缓冲区阻塞
    tauri::async_runtime::spawn(async move {
        let mut buf = [0u8; 4096];
        loop {
            tokio::select! {
                _ = c1.cancelled() => break,
                r = r.read(&mut buf) => match r { Ok(0) | Err(_) => break, Ok(_) => {} }
            }
        }
    });
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                m = rx.recv() => match m {
                    Some(m) => {
                        if w.write_all(&m.serialize()).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    });
}

fn spawn_server_drain(mut server: TcpStream, cancel: CancellationToken) {
    tauri::async_runtime::spawn(async move {
        let mut buf = [0u8; 2048];
        loop {
            tokio::select! {
                _ = cancel.cancelled() => break,
                r = server.read(&mut buf) => match r {
                    Ok(0) | Err(_) => break,
                    // 设备端 server 的启动日志（编码器选择、报错等），排查投屏问题时查看
                    Ok(n) => tracing::debug!("scrcpy-server: {}", String::from_utf8_lossy(&buf[..n]).trim()),
                }
            }
        }
        // 关闭 shell 连接；server 在视频/控制 socket 关闭后自行退出
        let _ = server.shutdown().await;
    });
}
