//! 截图轮询：按并发上限对在线设备 screencap，缩成 JPEG 缩略图存内存，
//! 前端通过自定义协议 `thumb://localhost/<serial>` 取图，事件只携带时间戳，避免大负载走 IPC。

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;

use super::capability::{screencap_strategy, Capability, CapabilityService};
use super::devices::DeviceService;
use super::screencap;
use crate::adb::AdbClient;
use crate::config::ConfigStore;
use crate::error::{with_timeout, AppError, AppResult};
use crate::state::AppState;

#[derive(Default)]
pub struct ThumbCache {
    inner: RwLock<HashMap<String, Vec<u8>>>,
}

impl ThumbCache {
    pub fn put(&self, serial: &str, jpg: Vec<u8>) {
        self.inner.write().expect("thumb lock").insert(serial.to_string(), jpg);
    }
    pub fn get(&self, serial: &str) -> Option<Vec<u8>> {
        self.inner.read().expect("thumb lock").get(serial).cloned()
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ThumbUpdated {
    serial: String,
    ts: i64,
}

pub struct ScreenshotService {
    app: AppHandle,
    adb: Arc<AdbClient>,
    devices: Arc<DeviceService>,
    config: Arc<ConfigStore>,
    pub thumbs: Arc<ThumbCache>,
    kick: Notify,
    /// 暂停截图轮询的设备：serial → 暂停计数（同一设备可能被多处同时暂停，计数归零才恢复）
    paused: std::sync::Mutex<HashMap<String, usize>>,
    /// 按设备选择截图策略（版本先验 + 历史成败），结果持久化在 device_capabilities
    caps: Arc<CapabilityService>,
    // 历史实现：仅在内存中记录不支持原始截图的设备，重启后需重新踩一次失败；已由 caps 取代
    // raw_unsupported: std::sync::Mutex<std::collections::HashSet<String>>,
}

/// 单个截图策略的失败类型：只有 Unsupported 会被记为「该设备不支持此策略」
enum CaptureError {
    /// 设备不支持（无 gzip、输出格式无法识别、screencap 不存在等），换下一个策略
    Unsupported(String),
    /// 离线、超时等临时故障：不换策略、不记录，直接返回给调用方
    Transient(AppError),
}

impl From<AppError> for CaptureError {
    fn from(e: AppError) -> Self {
        CaptureError::Transient(e)
    }
}

impl From<tokio::task::JoinError> for CaptureError {
    fn from(e: tokio::task::JoinError) -> Self {
        CaptureError::Transient(e.into())
    }
}

/// 一帧截图：解码后的像素；走兜底路径（设备端 PNG）时一并保留原始 PNG，保存时无需重新编码
pub struct Frame {
    pub image: image::RgbImage,
    pub png: Option<Vec<u8>>,
}

/// 截图暂停令牌：持有期间轮询跳过该设备，丢弃即恢复。
/// 用于投屏启动等对设备 CPU 敏感的阶段，避免 screencap 与之争抢资源。
pub struct ThumbPause {
    svc: Arc<ScreenshotService>,
    serial: String,
}

impl Drop for ThumbPause {
    fn drop(&mut self) {
        let mut paused = self.svc.paused.lock().expect("paused lock");
        if let Some(n) = paused.get_mut(&self.serial) {
            *n -= 1;
            if *n == 0 {
                paused.remove(&self.serial);
            }
        }
    }
}

impl ScreenshotService {
    pub fn new(
        app: AppHandle,
        adb: Arc<AdbClient>,
        devices: Arc<DeviceService>,
        config: Arc<ConfigStore>,
        caps: Arc<CapabilityService>,
    ) -> Self {
        Self {
            app,
            adb,
            devices,
            config,
            thumbs: Arc::new(ThumbCache::default()),
            kick: Notify::new(),
            paused: std::sync::Mutex::new(HashMap::new()),
            caps,
        }
    }

    /// 暂停某台设备的截图轮询，返回的令牌丢弃时恢复。
    /// 只影响之后的轮询；已在进行中的 screencap 会正常跑完。
    pub fn pause(self: &Arc<Self>, serial: &str) -> ThumbPause {
        *self.paused.lock().expect("paused lock").entry(serial.to_string()).or_insert(0) += 1;
        ThumbPause { svc: self.clone(), serial: serial.to_string() }
    }

    fn is_paused(&self, serial: &str) -> bool {
        self.paused.lock().expect("paused lock").contains_key(serial)
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            // 启动时等设备列表就绪
            tokio::time::sleep(Duration::from_secs(2)).await;
            loop {
                let s = this.config.settings().screenshot;
                if s.enabled {
                    let sem = Arc::new(Semaphore::new(s.concurrency.max(1)));
                    let mut set = JoinSet::new();
                    for serial in this.devices.online_serials().await {
                        if this.is_paused(&serial) {
                            continue;
                        }
                        let Ok(permit) = sem.clone().acquire_owned().await else { break };
                        let me = this.clone();
                        let width = s.thumb_width.clamp(120, 720);
                        set.spawn(async move {
                            let _permit = permit;
                            if let Err(e) = me.capture_thumb(&serial, width).await {
                                tracing::debug!("截图失败 {serial}: {e}");
                            }
                        });
                    }
                    while set.join_next().await.is_some() {}
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(s.interval_secs.max(2))) => {}
                    _ = this.kick.notified() => {}
                }
            }
        });
    }

    /// 设置变更后立即开始下一轮。
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    /// 截取一帧：按设备的截图策略计划依次尝试（见 [`CapabilityService`]），
    /// 某策略「不支持」时记录并换下一个；临时故障（离线、超时）直接返回，不影响策略选择。
    pub async fn capture_frame(&self, serial: &str) -> AppResult<Frame> {
        let plan = self.caps.plan(serial, Capability::Screencap).await;
        let mut last_err = String::new();
        for &strategy in &plan.strategies {
            let attempt = match strategy {
                screencap_strategy::RAW_GZIP => self.capture_raw(serial).await,
                _ => self.capture_device_png(serial).await,
            };
            match attempt {
                Ok(frame) => {
                    self.caps.report(&plan, strategy, Ok(()));
                    return Ok(frame);
                }
                Err(CaptureError::Unsupported(e)) => {
                    self.caps.report(&plan, strategy, Err(&e));
                    last_err = e;
                }
                Err(CaptureError::Transient(e)) => return Err(e),
            }
        }
        Err(AppError::msg(format!("{serial} 截图失败：{last_err}")))
    }

    /// 策略 raw_gzip：`screencap | gzip -1` 原始帧，电脑端解压解析
    async fn capture_raw(&self, serial: &str) -> Result<Frame, CaptureError> {
        let begin = std::time::Instant::now();
        let gz = with_timeout(20, "screencap", self.adb.exec(serial, screencap::RAW_GZIP_CMD)).await?;
        let transfer = begin.elapsed();
        let gz_len = gz.len();
        let image = tokio::task::spawn_blocking(move || screencap::gunzip(&gz).and_then(|d| screencap::parse_raw(&d)))
            .await?
            .map_err(CaptureError::Unsupported)?;
        tracing::debug!(
            "原始截图[{serial}] 设备截取+传输 {} ms（gzip {} KB）/ 解压解析 {} ms",
            transfer.as_millis(),
            gz_len / 1024,
            (begin.elapsed() - transfer).as_millis(),
        );
        Ok(Frame { image, png: None })
    }

    /// 策略 png：设备端 `screencap -p`，保留原 PNG 供保存时直接使用
    async fn capture_device_png(&self, serial: &str) -> Result<Frame, CaptureError> {
        let raw = with_timeout(20, "screencap", self.adb.exec(serial, "screencap -p")).await?;
        let png = strip_to_png(raw).map_err(|e| CaptureError::Unsupported(format!("截图数据非法: {e}")))?;
        let (image, png) = tokio::task::spawn_blocking(move || {
            image::load_from_memory_with_format(&png, image::ImageFormat::Png).map(|i| (i.to_rgb8(), png))
        })
        .await?
        .map_err(|e| CaptureError::Unsupported(format!("PNG 解码失败: {e}")))?;
        Ok(Frame { image, png: Some(png) })
    }

    /*
     * 历史实现：固定「先原始帧、失败后 PNG」，不支持的设备只记在内存里；已由上方按设备策略计划取代。
 *     /// 截取一帧：优先原始帧 + gzip（设备端几乎不耗 CPU），格式不支持时退回设备端 PNG。
 *     /// adb 层错误（离线、超时）直接返回，不触发兜底，也不把设备标记为不支持。
 *     pub async fn capture_frame(&self, serial: &str) -> AppResult<Frame> {
 *         let raw_ok = !self.raw_unsupported.lock().expect("raw_unsupported lock").contains(serial);
 *         if raw_ok {
 *             let begin = std::time::Instant::now();
 *             let gz = with_timeout(20, "screencap", self.adb.exec(serial, screencap::RAW_GZIP_CMD)).await?;
 *             let transfer = begin.elapsed();
 *             let gz_len = gz.len();
 *             let parsed = tokio::task::spawn_blocking(move || screencap::gunzip(&gz).and_then(|d| screencap::parse_raw(&d))).await?;
 *             match parsed {
 *                 Ok(image) => {
 *                     tracing::debug!(
 *                         "原始截图[{serial}] 设备截取+传输 {} ms（gzip {} KB）/ 解压解析 {} ms",
 *                         transfer.as_millis(),
 *                         gz_len / 1024,
 *                         (begin.elapsed() - transfer).as_millis(),
 *                     );
 *                     return Ok(Frame { image, png: None });
 *                 }
 *                 Err(e) => {
 *                     tracing::info!("设备 {serial} 不支持原始截图，改用 screencap -p：{e}");
 *                     self.raw_unsupported.lock().expect("raw_unsupported lock").insert(serial.to_string());
 *                 }
 *             }
 *         }
 *         let png = self.capture_device_png(serial).await?;
 *         let (image, png) = tokio::task::spawn_blocking(move || {
 *             image::load_from_memory_with_format(&png, image::ImageFormat::Png).map(|i| (i.to_rgb8(), png))
 *         })
 *         .await??;
 *         Ok(Frame { image, png: Some(png) })
 *     }
 *
 *     /// 设备端编码的 PNG（兜底路径）
 *     async fn capture_device_png(&self, serial: &str) -> AppResult<Vec<u8>> {
 *         let raw = with_timeout(20, "screencap", self.adb.exec(serial, "screencap -p")).await?;
 *         strip_to_png(raw).map_err(|e| AppError::msg(format!("{serial} 截图数据非法: {e}")))
 *     }
     */

    /// 截取原分辨率 PNG（坐标拾取、保存原图共用）
    pub async fn capture_png(&self, serial: &str) -> AppResult<Vec<u8>> {
        let frame = self.capture_frame(serial).await?;
        frame_png(frame).await
    }

    /*
     * 历史实现：设备端 `screencap -p` 直接取 PNG（低端设备上 PNG 压缩要 2～3 秒），已由 capture_frame 取代。
     * pub async fn capture_png(&self, serial: &str) -> AppResult<Vec<u8>> {
     *     let raw = with_timeout(20, "screencap", self.adb.exec(serial, "screencap -p")).await?;
     *     strip_to_png(raw).map_err(|e| AppError::msg(format!("{serial} 截图数据非法: {e}")))
     * }
     */

    pub async fn capture_thumb(&self, serial: &str, width: u32) -> AppResult<()> {
        let frame = self.capture_frame(serial).await?;
        let jpg = tokio::task::spawn_blocking(move || make_thumb(&frame.image, width)).await??;
        // let png = self.capture_png(serial).await?;
        // let jpg = tokio::task::spawn_blocking(move || make_thumb(&png, width)).await??;
        self.thumbs.put(serial, jpg);
        let _ = self.app.emit(
            "thumbs:updated",
            ThumbUpdated { serial: serial.to_string(), ts: chrono::Utc::now().timestamp_millis() },
        );
        Ok(())
    }

    /// 截图保存目录 `<图片目录>/MDroids/`
    fn shots_dir(&self) -> PathBuf {
        self.app.path().picture_dir().unwrap_or_else(|_| PathBuf::from(".")).join("MDroids")
    }

    /// 校验路径位于截图目录内，防止前端借打开命令访问任意文件
    fn shot_path(&self, path: &str) -> AppResult<PathBuf> {
        let p = std::fs::canonicalize(path).map_err(|_| AppError::msg(format!("文件不存在：{path}")))?;
        let dir = std::fs::canonicalize(self.shots_dir()).map_err(|_| AppError::msg("截图目录不存在"))?;
        if p.starts_with(&dir) {
            Ok(p)
        } else {
            Err(AppError::msg("只允许打开截图目录内的文件"))
        }
    }

    /// 用系统默认程序打开截图
    pub fn open_shot(&self, path: &str) -> AppResult<()> {
        let p = self.shot_path(path)?;
        #[cfg(target_os = "macos")]
        let mut cmd = std::process::Command::new("open");
        #[cfg(windows)]
        let mut cmd = {
            // start 的第一个带引号参数是窗口标题，需占位
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "start", ""]);
            c
        };
        #[cfg(not(any(target_os = "macos", windows)))]
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(&p);
        spawn_detached(cmd)
    }

    /// 在文件管理器中打开所在目录并选中该文件（Linux 无通用选中方式，只打开目录）
    pub fn reveal_shot(&self, path: &str) -> AppResult<()> {
        let p = self.shot_path(path)?;
        reveal_in_file_manager(&p)
    }

    /// 保存原图到 `<图片目录>/MDroids/`，同时刷新缩略图。
    /// 截图期间暂停该设备的缩略图轮询，避免两次 screencap 同时压在设备上；
    /// 各阶段耗时以 debug 级别输出（前缀「截图[serial]」），用于定位慢在设备端还是电脑端。
    pub async fn save_full(self: &Arc<Self>, serial: &str) -> AppResult<String> {
        let _pause = self.pause(serial);
        let begin = std::time::Instant::now();
        let frame = self.capture_frame(serial).await?;
        let captured = begin.elapsed();
        // 缩略图直接用已解码的像素，无需再解码 PNG
        let image = frame.image.clone();
        let png = frame_png(frame).await?;
        let encoded = begin.elapsed();
        let dir = self.shots_dir();
        tokio::fs::create_dir_all(&dir).await?;
        let name = format!(
            "{}_{}.png",
            sanitize(&self.devices.label_of(serial).await),
            chrono::Local::now().format("%Y%m%d_%H%M%S")
        );
        let path = dir.join(name);
        let png_len = png.len();
        tokio::fs::write(&path, &png).await?;
        let written = begin.elapsed();
        let width = self.config.settings().screenshot.thumb_width;
        if let Ok(jpg) = tokio::task::spawn_blocking(move || make_thumb(&image, width)).await? {
            self.thumbs.put(serial, jpg);
            let _ = self.app.emit(
                "thumbs:updated",
                ThumbUpdated { serial: serial.to_string(), ts: chrono::Utc::now().timestamp_millis() },
            );
        }
        tracing::debug!(
            "截图[{serial}] 取图 {} ms / 编码 PNG {} ms（{} KB）/ 写文件 {} ms / 生成缩略图 {} ms / 合计 {} ms",
            captured.as_millis(),
            (encoded - captured).as_millis(),
            png_len / 1024,
            (written - encoded).as_millis(),
            (begin.elapsed() - written).as_millis(),
            begin.elapsed().as_millis(),
        );
        Ok(path.display().to_string())
    }
}

/*
 * 历史实现：未暂停缩略图轮询、无耗时日志，签名为 &self。已由上方 save_full 取代，保留作为上下文。
 *     /// 保存原图到 `<图片目录>/MDroids/`，同时刷新缩略图。
 *     pub async fn save_full(&self, serial: &str) -> AppResult<String> {
 *         let png = self.capture_png(serial).await?;
 *         let dir = self.shots_dir();
 *         tokio::fs::create_dir_all(&dir).await?;
 *         let name = format!(
 *             "{}_{}.png",
 *             sanitize(&self.devices.label_of(serial).await),
 *             chrono::Local::now().format("%Y%m%d_%H%M%S")
 *         );
 *         let path = dir.join(name);
 *         tokio::fs::write(&path, &png).await?;
 *         let width = self.config.settings().screenshot.thumb_width;
 *         if let Ok(jpg) = tokio::task::spawn_blocking(move || make_thumb(&png, width)).await? {
 *             self.thumbs.put(serial, jpg);
 *             let _ = self.app.emit(
 *                 "thumbs:updated",
 *                 ThumbUpdated { serial: serial.to_string(), ts: chrono::Utc::now().timestamp_millis() },
 *             );
 *         }
 *         Ok(path.display().to_string())
 *     }
 */

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// 部分厂商 ROM（如 PrismPlus 电视的 Amlogic 方案）会在 screencap 的 stdout 里先输出调试文字，
/// 再输出 PNG。从 PNG 签名处截取；找不到签名时把开头文本作为错误信息返回，便于定位新设备问题。
fn strip_to_png(mut raw: Vec<u8>) -> Result<Vec<u8>, String> {
    match raw.windows(PNG_SIGNATURE.len()).position(|w| w == PNG_SIGNATURE) {
        Some(0) => Ok(raw),
        Some(i) => {
            tracing::debug!("screencap 输出前缀 {i} 字节: {}", String::from_utf8_lossy(&raw[..i]).trim());
            raw.drain(..i);
            Ok(raw)
        }
        None => {
            let head = String::from_utf8_lossy(&raw[..raw.len().min(200)]).trim().to_string();
            Err(if head.is_empty() { "输出为空".into() } else { head })
        }
    }
}

/// 在系统文件管理器中定位路径：macOS / Windows 打开所在目录并选中，Linux 只打开父目录。
/// 调用方负责校验路径来源（截图目录、下载任务目标等），这里不做访问控制。
pub fn reveal_in_file_manager(p: &Path) -> AppResult<()> {
    #[cfg(target_os = "macos")]
    let cmd = {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(p);
        c
    };
    #[cfg(windows)]
    let cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", p.display()));
        c
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(p.parent().unwrap_or(p));
        c
    };
    spawn_detached(cmd)
}

/// 启动外部程序并在后台线程回收，避免残留僵尸进程
fn spawn_detached(mut cmd: std::process::Command) -> AppResult<()> {
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// 帧 → PNG：兜底路径直接复用设备端 PNG，否则在阻塞线程池中编码
async fn frame_png(frame: Frame) -> AppResult<Vec<u8>> {
    match frame.png {
        Some(png) => Ok(png),
        None => tokio::task::spawn_blocking(move || screencap::encode_png(&frame.image).map_err(AppError::msg)).await?,
    }
}

/// 缩略图：宽度不超过 width、高度不超过 4 倍宽度，保持比例，不放大；编码为 JPEG
fn make_thumb(img: &image::RgbImage, width: u32) -> AppResult<Vec<u8>> {
    let (w, h) = img.dimensions();
    let scale = (width as f64 / w as f64).min(width as f64 * 4.0 / h as f64).min(1.0);
    let (tw, th) = (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1));
    let thumb = image::imageops::thumbnail(img, tw, th);
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 72);
    enc.encode_image(&thumb)?;
    Ok(out)
}

/*
 * 历史实现：从 PNG 字节解码后生成缩略图；现在由调用方传入已解码像素，省去一次 PNG 解码。
 * fn make_thumb(png: &[u8], width: u32) -> AppResult<Vec<u8>> {
 *     let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)?;
 *     let thumb = img.thumbnail(width, width * 4).to_rgb8();
 *     let mut out = Vec::new();
 *     let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(Cursor::new(&mut out), 72);
 *     enc.encode_image(&thumb)?;
 *     Ok(out)
 * }
 */

pub fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' }).collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| (b as char).to_digit(16);
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `thumb://` 自定义协议处理。
pub fn serve_thumb(app: &AppHandle, req: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let serial = percent_decode(req.uri().path().trim_start_matches('/'));
    let found = app.try_state::<AppState>().and_then(|s| s.screenshots.thumbs.get(&serial));
    let builder =
        tauri::http::Response::builder().header("Access-Control-Allow-Origin", "*").header("Cache-Control", "no-store");
    let resp = match found {
        Some(bytes) => builder.header("Content-Type", "image/jpeg").body(bytes),
        None => builder.status(404).body(Vec::new()),
    };
    resp.unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_to_png_handles_vendor_prefix() {
        let png = [PNG_SIGNATURE, b"rest"].concat();
        assert_eq!(strip_to_png(png.clone()).unwrap(), png);
        let prefixed = [b"Init wrapper sys mutex successful. Pid:991\nopen mma dev failed\n".as_slice(), &png].concat();
        assert_eq!(strip_to_png(prefixed).unwrap(), png);
        assert_eq!(
            strip_to_png(b"/system/bin/sh: screencap: not found\n".to_vec()).unwrap_err(),
            "/system/bin/sh: screencap: not found"
        );
        assert_eq!(strip_to_png(Vec::new()).unwrap_err(), "输出为空");
    }
}
