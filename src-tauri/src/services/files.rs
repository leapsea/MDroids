//! 文件管理与备份。
//! 备份两种通道：
//! - adb：sync 协议经 adb server 拉取，USB/WiFi 都可用（默认）；
//! - agent：推送 mdroids-agent.jar，以 app_process 在手机上起 TCP 服务，电脑直连手机 IP 拉取，
//!   多设备并行时不经过 adb server，适合大批量 WiFi 备份。两者都只能读 shell 用户可读的目录。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::agent;
use super::devices::DeviceService;
use super::file_drag::{Completion, PromiseSpec, WriteError};
use super::filetimes;
use super::screenshot::{reveal_in_file_manager, sanitize};
use crate::adb::sync::{RemoteEntry, SyncConn, S_IFDIR, S_IFLNK, S_IFMT, S_IFREG};
use crate::adb::{sh_quote, AdbClient};
use crate::config::ConfigStore;
use crate::error::{AppError, AppResult};

pub struct FileService {
    app: AppHandle,
    adb: Arc<AdbClient>,
    devices: Arc<DeviceService>,
    config: Arc<ConfigStore>,
    jobs: std::sync::Mutex<HashMap<String, CancellationToken>>,
    /// 进行中的下载任务：taskId → 取消令牌（任务结束即移除）
    downloads: std::sync::Mutex<HashMap<String, CancellationToken>>,
    /// 下载任务的本地目标路径：taskId → 路径。「打开所在目录」只接受这里登记过的路径，
    /// 避免前端借该命令定位任意文件
    download_dests: std::sync::Mutex<HashMap<String, PathBuf>>,
    /// 拖出下载的设备锁：系统会同时请求写入全部拖动项，同一设备需排队，设备之间并行
    drag_locks: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

/// 拖出到访达的一项，对应访达中出现的一个文件或文件夹
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DragEntry {
    pub serial: String,
    pub remotes: Vec<String>,
    pub is_dir: bool,
    /// 多台设备时的设备子文件夹名：remotes 全部放入其中；为空时 remotes 只有一项，直接作为拖动项
    pub folder: Option<String>,
}

/// 拖出下载新建的任务，经 `download:created` 事件通知前端加入下载中心
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadCreated {
    pub task_id: String,
    pub serial: String,
    pub remote: String,
    pub local_dir: String,
}

/// 下载的本地落点
#[derive(Clone, Copy)]
enum PullTarget<'a> {
    /// 放入目录，文件名取自远端路径
    InDir(&'a Path),
    /// 写到指定路径：访达可能已为重名文件改名，不能再按远端文件名推算
    Exact(&'a Path),
}

/// 目标是否已有内容；空文件 / 空目录可能是接收方预建的占位，允许写入
fn is_occupied(p: &Path) -> bool {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => std::fs::read_dir(p).map_or(true, |mut d| d.next().is_some()),
        Ok(m) => !m.is_file() || m.len() > 0,
        Err(_) => false,
    }
}

fn remote_name(remote: &str) -> &str {
    remote.trim_end_matches('/').rsplit('/').next().unwrap_or("download")
}

/// 下载进度事件的最小推送间隔：兼顾界面流畅度与 IPC 压力
const DOWNLOAD_EMIT_INTERVAL: std::time::Duration = std::time::Duration::from_millis(250);

/// 下载任务进度，经 `download:progress` 事件推送；字段与前端 DownloadProgress 一一对应
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub task_id: String,
    pub serial: String,
    pub remote: String,
    /// planning（统计文件中）/ running / done / failed / cancelled
    pub status: String,
    pub is_dir: bool,
    /// 已接收字节数
    pub bytes: u64,
    /// 总字节数；尚未统计完成时为 None。
    /// sync v1 协议的 size 为 u32，超过 4GB 的文件会回绕，前端在 bytes > total 时按未知处理
    pub total: Option<u64>,
    pub files: u64,
    pub total_files: u64,
    /// 正在下载的远端文件（目录下载时有意义）
    pub current: String,
    /// 本地保存路径：确定目标前为所选目录，之后为最终文件 / 目录路径
    pub dest: String,
    pub error: Option<String>,
}

/// 单个上传项（文件或文件夹）的进度，经命令的 Channel 推送；字段与前端 UploadProgress 一一对应
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadProgress {
    pub bytes: u64,
    /// 总字节数；全部为空文件时为 None
    pub total: Option<u64>,
    pub is_dir: bool,
    pub files: u64,
    pub total_files: u64,
    /// 正在上传的远端文件
    pub current: String,
}

/// 下载进度的节流推送器；未携带 taskId 的调用（旧接口）不推送事件
struct DownloadSink {
    app: Option<AppHandle>,
    base: DownloadProgress,
    last_emit: std::time::Instant,
}

impl DownloadSink {
    fn bytes(&mut self, n: u64) {
        self.base.bytes += n;
        self.emit(false);
    }
    fn emit(&mut self, force: bool) {
        let Some(app) = &self.app else { return };
        if force || self.last_emit.elapsed() >= DOWNLOAD_EMIT_INTERVAL {
            self.last_emit = std::time::Instant::now();
            let _ = app.emit("download:progress", self.base.clone());
        }
    }
}

fn cancelled_err() -> AppError {
    AppError::msg("已取消")
}

/// 拉取单个远端文件到本地，可被取消令牌中断；失败或取消时删除残留的半截文件。
/// 取消会直接丢弃进行中的 RECV，调用方此后不得再复用该 sync 会话。
async fn pull_file_cancellable(
    sync: &mut SyncConn,
    remote: &str,
    local: &Path,
    cancel: &CancellationToken,
    sink: &mut DownloadSink,
) -> AppResult<()> {
    let mut file = tokio::fs::File::create(local).await?;
    let res = tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(cancelled_err()),
        r = sync.pull(remote, &mut file, |n| sink.bytes(n)) => r.map(|_| ()),
    };
    drop(file);
    if res.is_err() {
        let _ = tokio::fs::remove_file(local).await;
    }
    res
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupProgress {
    pub job_id: String,
    pub serial: String,
    pub files: u64,
    pub bytes: u64,
    pub current: String,
    /// running / done / failed / cancelled
    pub status: String,
    pub error: Option<String>,
    pub dest: String,
}

/// 单文件描述：远端绝对路径 + 相对备份根的本地路径
pub struct PlannedFile {
    pub remote: String,
    pub size: u64,
    pub mtime: u32,
}

/// 备份过程的进度回调。agent 与 adb 两条通道共用。
pub struct ProgressSink {
    app: AppHandle,
    pub base: BackupProgress,
    last_emit: std::time::Instant,
}

impl ProgressSink {
    pub fn file_started(&mut self, remote: &str) {
        self.base.current = remote.to_string();
        self.maybe_emit(false);
    }
    pub fn bytes(&mut self, n: u64) {
        self.base.bytes += n;
        self.maybe_emit(false);
    }
    pub fn file_done(&mut self) {
        self.base.files += 1;
        self.maybe_emit(false);
    }
    pub fn emit_now(&mut self) {
        self.maybe_emit(true);
    }
    fn maybe_emit(&mut self, force: bool) {
        if force || self.last_emit.elapsed() >= std::time::Duration::from_millis(300) {
            self.last_emit = std::time::Instant::now();
            let _ = self.app.emit("backup:progress", self.base.clone());
        }
    }
}

/// 远端路径映射到本地：/sdcard/DCIM/a.jpg → <dest>/sdcard/DCIM/a.jpg，
/// 过滤 Windows 非法字符与 `..`。
pub fn local_path_for(dest: &Path, remote: &str) -> PathBuf {
    let mut p = dest.to_path_buf();
    for comp in remote.split('/').filter(|c| !c.is_empty() && *c != "." && *c != "..") {
        let clean: String = comp
            .chars()
            .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*') { '_' } else { c })
            .collect();
        p.push(clean);
    }
    p
}

impl FileService {
    pub fn new(app: AppHandle, adb: Arc<AdbClient>, devices: Arc<DeviceService>, config: Arc<ConfigStore>) -> Self {
        Self {
            app,
            adb,
            devices,
            config,
            jobs: std::sync::Mutex::new(HashMap::new()),
            downloads: std::sync::Mutex::new(HashMap::new()),
            download_dests: std::sync::Mutex::new(HashMap::new()),
            drag_locks: std::sync::Mutex::new(HashMap::new()),
        }
    }

    pub async fn list_dir(&self, serial: &str, path: &str) -> AppResult<Vec<RemoteEntry>> {
        let mut sync = self.adb.sync(serial).await?;
        let mut entries = sync.list(path).await?;
        // 符号链接（如 /sdcard）解析是否为目录，方便前端进入
        for e in entries.iter_mut().filter(|e| e.is_link) {
            let full = join_remote(path, &e.name);
            let probe = self.adb.shell(serial, &format!("[ -d {} ] && echo d", sh_quote(&full))).await;
            if matches!(probe, Ok(ref s) if s.trim() == "d") {
                e.is_dir = true;
            }
        }
        sync.quit().await;
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        Ok(entries)
    }

    /// 拉取文件或目录到本地目录，返回本地路径。
    /// 携带 `task_id` 时作为下载任务运行：经 `download:progress` 推送进度，可被 `cancel_download` 取消。
    pub async fn pull(
        &self,
        serial: &str,
        remote: &str,
        local_dir: &Path,
        task_id: Option<String>,
    ) -> AppResult<String> {
        let cancel = CancellationToken::new();
        if let Some(id) = &task_id {
            self.downloads.lock().expect("downloads lock").insert(id.clone(), cancel.clone());
        }
        self.run_pull(serial, remote, PullTarget::InDir(local_dir), task_id, &cancel).await
    }

    /// 执行下载并推送进度与最终状态；取消令牌由调用方创建并登记（按钮下载与拖出下载共用）
    async fn run_pull(
        &self,
        serial: &str,
        remote: &str,
        to: PullTarget<'_>,
        task_id: Option<String>,
        cancel: &CancellationToken,
    ) -> AppResult<String> {
        let (PullTarget::InDir(initial) | PullTarget::Exact(initial)) = to;
        let mut sink = DownloadSink {
            app: task_id.as_ref().map(|_| self.app.clone()),
            base: DownloadProgress {
                task_id: task_id.clone().unwrap_or_default(),
                serial: serial.to_string(),
                remote: remote.to_string(),
                status: "planning".into(),
                is_dir: false,
                bytes: 0,
                total: None,
                files: 0,
                total_files: 0,
                current: String::new(),
                dest: initial.display().to_string(),
                error: None,
            },
            last_emit: std::time::Instant::now(),
        };
        sink.emit(true);
        let res = self.pull_task(serial, remote, to, task_id.as_deref(), cancel, &mut sink).await;
        if let Some(id) = &task_id {
            self.downloads.lock().expect("downloads lock").remove(id);
        }
        sink.base.current.clear();
        let res = match res {
            Ok(path) => {
                sink.base.status = "done".into();
                sink.base.dest = path.clone();
                Ok(path)
            }
            // 取消令牌已触发时，无论底层报什么错都归为「已取消」
            Err(_) if cancel.is_cancelled() => {
                sink.base.status = "cancelled".into();
                Err(cancelled_err())
            }
            Err(e) => {
                sink.base.status = "failed".into();
                sink.base.error = Some(e.to_string());
                Err(e)
            }
        };
        sink.emit(true);
        res
    }

    /// 校验拖动项并生成文件承诺；用户松手后才创建任务并开始下载
    pub fn drag_spec(self: &Arc<Self>, entry: DragEntry) -> AppResult<PromiseSpec> {
        let valid = entry.remotes.iter().all(|r| r.starts_with('/') && !r.trim_matches('/').is_empty());
        if !valid || entry.remotes.is_empty() || (entry.folder.is_none() && entry.remotes.len() != 1) {
            return Err(AppError::msg("无效的拖动文件"));
        }
        let name = sanitize_name(entry.folder.as_deref().unwrap_or_else(|| remote_name(&entry.remotes[0])));
        let me = self.clone();
        Ok(PromiseSpec {
            name,
            is_dir: entry.is_dir || entry.folder.is_some(),
            write: Arc::new(move |dest, completion| me.start_dropped(entry.clone(), dest, completion)),
        })
    }

    /// 用户松手：登记任务并通知前端，随后异步下载。
    /// 取消令牌在排队前登记，等待中的任务也能取消。
    fn start_dropped(self: &Arc<Self>, entry: DragEntry, dest: PathBuf, completion: Completion) {
        // 访达会为重名项改名；其他接收方若给出已有内容的路径，宁可失败也不覆盖
        if is_occupied(&dest) {
            completion.finish(Err(WriteError::Failed(format!("{} 已存在，未覆盖", dest.display()))));
            return;
        }
        let local_dir = if entry.folder.is_some() { Some(dest.as_path()) } else { dest.parent() };
        let local_dir = local_dir.unwrap_or(&dest).display().to_string();
        let mut tasks = Vec::with_capacity(entry.remotes.len());
        let mut created = Vec::with_capacity(entry.remotes.len());
        for remote in &entry.remotes {
            let id = format!("drag-{:016x}", rand::random::<u64>());
            let cancel = CancellationToken::new();
            self.downloads.lock().expect("downloads lock").insert(id.clone(), cancel.clone());
            created.push(DownloadCreated {
                task_id: id.clone(),
                serial: entry.serial.clone(),
                remote: remote.clone(),
                local_dir: local_dir.clone(),
            });
            tasks.push((id, remote.clone(), cancel));
        }
        let _ = self.app.emit("download:created", created);

        let lock = self.drag_locks.lock().expect("drag_locks lock").entry(entry.serial.clone()).or_default().clone();
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            let _turn = lock.lock().await;
            let to = if entry.folder.is_some() { PullTarget::InDir(&dest) } else { PullTarget::Exact(&dest) };
            let (mut done, mut failed) = (0usize, None);
            // 与按钮下载一致：单项失败或取消不影响同设备的后续项
            for (id, remote, cancel) in tasks {
                match me.run_pull(&entry.serial, &remote, to, Some(id), &cancel).await {
                    Ok(_) => done += 1,
                    Err(_) if cancel.is_cancelled() => {}
                    Err(e) => {
                        failed.get_or_insert(e.to_string());
                    }
                }
            }
            completion.finish(match failed {
                Some(e) => Err(WriteError::Failed(e)),
                None if done == 0 => Err(WriteError::Cancelled),
                None => Ok(()),
            });
        });
    }

    /// 取消下载任务；任务已结束或不存在时忽略
    pub fn cancel_download(&self, task_id: &str) {
        if let Some(t) = self.downloads.lock().expect("downloads lock").get(task_id) {
            t.cancel();
        }
    }

    /// 在文件管理器中定位下载目标；目标已被删除时退回到最近一级仍存在的父目录
    pub fn reveal_download(&self, task_id: &str) -> AppResult<()> {
        let dest = self
            .download_dests
            .lock()
            .expect("download_dests lock")
            .get(task_id)
            .cloned()
            .ok_or_else(|| AppError::msg("下载任务不存在"))?;
        let target = dest.ancestors().find(|p| p.exists()).ok_or_else(|| AppError::msg("保存路径已不存在"))?;
        reveal_in_file_manager(target)
    }

    /// 下载主流程：stat → （目录）统计文件树 → 逐个拉取并回写时间。
    /// 单个文件出错即终止整个下载（与备份的「跳过不可读文件」不同，下载需要完整结果）。
    async fn pull_task(
        &self,
        serial: &str,
        remote: &str,
        to: PullTarget<'_>,
        task_id: Option<&str>,
        cancel: &CancellationToken,
        sink: &mut DownloadSink,
    ) -> AppResult<String> {
        // 排队期间已取消的任务不再连接设备
        if cancel.is_cancelled() {
            return Err(cancelled_err());
        }
        let mut sync = self.adb.sync(serial).await?;
        let (mode, size, mtime) = sync.stat(remote).await?;
        if mode == 0 {
            return Err(AppError::msg(format!("{remote} 不存在")));
        }
        let target = match to {
            PullTarget::InDir(dir) => dir.join(sanitize_name(remote_name(remote))),
            PullTarget::Exact(path) => path.to_path_buf(),
        };
        let is_dir = mode & S_IFMT == S_IFDIR
            || (mode & S_IFMT == S_IFLNK
                && matches!(
                    self.adb.shell(serial, &format!("[ -d {} ] && echo d", sh_quote(remote))).await,
                    Ok(ref s) if s.trim() == "d"
                ));
        sink.base.is_dir = is_dir;
        sink.base.dest = target.display().to_string();
        if let Some(id) = task_id {
            self.download_dests.lock().expect("download_dests lock").insert(id.to_string(), target.clone());
        }
        sink.emit(true);
        // 创建时间来自 MediaStore，一次查询覆盖整个子树
        let created = filetimes::media_created(&self.adb, serial, remote).await;
        if cancel.is_cancelled() {
            return Err(cancelled_err());
        }
        if is_dir {
            sync.quit().await;
            let (files, dirs) = self.plan_tree(serial, remote).await?;
            sink.base.total_files = files.len() as u64;
            sink.base.total = Some(files.iter().map(|f| f.size).sum());
            sink.base.status = "running".into();
            sink.emit(true);
            let root = remote.trim_end_matches('/');
            let mut sync = self.adb.sync(serial).await?;
            tokio::fs::create_dir_all(&target).await?;
            for f in files {
                if cancel.is_cancelled() {
                    return Err(cancelled_err());
                }
                let rel = f.remote.strip_prefix(root).unwrap_or(&f.remote);
                let local = local_path_for(&target, rel);
                if let Some(p) = local.parent() {
                    tokio::fs::create_dir_all(p).await?;
                }
                sink.base.current = f.remote.clone();
                sink.emit(false);
                pull_file_cancellable(&mut sync, &f.remote, &local, cancel, sink).await?;
                filetimes::apply(&local, f.mtime as i64, created.get(&f.remote).copied());
                sink.base.files += 1;
                sink.emit(false);
            }
            sync.quit().await;
            // 目录时间最后写：写入子文件会刷新父目录的修改时间；由深到浅，避免子目录写入再改动父目录。
            // dirs 含 root 本身，相对路径为空即 target
            for (dir, dir_mtime) in dirs.iter().rev() {
                let local = local_path_for(&target, dir.strip_prefix(root).unwrap_or(dir));
                if local.is_dir() {
                    filetimes::apply(&local, *dir_mtime as i64, created.get(dir).copied());
                }
            }
        } else {
            sink.base.total_files = 1;
            sink.base.total = Some(size as u64);
            sink.base.status = "running".into();
            sink.base.current = remote.to_string();
            sink.emit(true);
            if let Some(dir) = target.parent() {
                tokio::fs::create_dir_all(dir).await?;
            }
            pull_file_cancellable(&mut sync, remote, &target, cancel, sink).await?;
            sync.quit().await;
            filetimes::apply(&target, mtime as i64, created.get(remote).copied());
            sink.base.files = 1;
        }
        Ok(target.display().to_string())
    }

    /*
     * 历史实现：不上报进度、不可取消的同步拉取。已由上方 pull + pull_task 取代，保留作为上下文。
     */
    // /// 拉取文件或目录到本地目录，返回本地路径。
    // pub async fn pull(&self, serial: &str, remote: &str, local_dir: &Path) -> AppResult<String> {
    //     let mut sync = self.adb.sync(serial).await?;
    //     let (mode, _, mtime) = sync.stat(remote).await?;
    //     let name = remote.trim_end_matches('/').rsplit('/').next().unwrap_or("download");
    //     let target = local_dir.join(sanitize_name(name));
    //     let is_dir = mode & S_IFMT == S_IFDIR
    //         || (mode & S_IFMT == S_IFLNK
    //             && matches!(
    //                 self.adb.shell(serial, &format!("[ -d {} ] && echo d", sh_quote(remote))).await,
    //                 Ok(ref s) if s.trim() == "d"
    //             ));
    //     if mode == 0 {
    //         return Err(AppError::msg(format!("{remote} 不存在")));
    //     }
    //     // 创建时间来自 MediaStore，一次查询覆盖整个子树
    //     let created = filetimes::media_created(&self.adb, serial, remote).await;
    //     if is_dir {
    //         sync.quit().await;
    //         let (files, dirs) = self.plan_tree(serial, remote).await?;
    //         let root = remote.trim_end_matches('/');
    //         let mut sync = self.adb.sync(serial).await?;
    //         tokio::fs::create_dir_all(&target).await?;
    //         for f in files {
    //             let rel = f.remote.strip_prefix(root).unwrap_or(&f.remote);
    //             let local = local_path_for(&target, rel);
    //             if let Some(p) = local.parent() {
    //                 tokio::fs::create_dir_all(p).await?;
    //             }
    //             let mut file = tokio::fs::File::create(&local).await?;
    //             sync.pull(&f.remote, &mut file, |_| {}).await?;
    //             drop(file);
    //             filetimes::apply(&local, f.mtime as i64, created.get(&f.remote).copied());
    //         }
    //         sync.quit().await;
    //         // 目录时间最后写：写入子文件会刷新父目录的修改时间；由深到浅，避免子目录写入再改动父目录。
    //         // dirs 含 root 本身，相对路径为空即 target
    //         for (dir, dir_mtime) in dirs.iter().rev() {
    //             let local = local_path_for(&target, dir.strip_prefix(root).unwrap_or(dir));
    //             if local.is_dir() {
    //                 filetimes::apply(&local, *dir_mtime as i64, created.get(dir).copied());
    //             }
    //         }
    //     } else {
    //         tokio::fs::create_dir_all(local_dir).await?;
    //         let mut file = tokio::fs::File::create(&target).await?;
    //         sync.pull(remote, &mut file, |_| {}).await?;
    //         sync.quit().await;
    //         drop(file);
    //         filetimes::apply(&target, mtime as i64, created.get(remote).copied());
    //     }
    //     Ok(target.display().to_string())
    // }

    /// 上传文件或文件夹到远端目录，返回远端路径。
    /// 文件夹按原结构递归写入，远端同名目录合并、同名文件覆盖。
    /// `on_progress` 以整个上传项的字节数为总量，按固定间隔节流回调，开始与传输完毕时各回调一次。
    /// 携带 `task_id` 时可被 `cancel_download` 取消；取消前已传完的文件保留在设备上。
    pub async fn push<F>(
        &self,
        serial: &str,
        local: &Path,
        remote_dir: &str,
        task_id: Option<String>,
        on_progress: F,
    ) -> AppResult<String>
    where
        F: FnMut(UploadProgress) + Send,
    {
        let cancel = CancellationToken::new();
        // 与下载共用取消令牌表，任务 ID 由前端保证全局唯一
        if let Some(id) = &task_id {
            self.downloads.lock().expect("downloads lock").insert(id.clone(), cancel.clone());
        }
        // 取消时直接丢弃进行中的传输，对应的 sync 会话随之关闭
        let res = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(cancelled_err()),
            r = self.push_item(serial, local, remote_dir, on_progress) => r,
        };
        if let Some(id) = &task_id {
            self.downloads.lock().expect("downloads lock").remove(id);
        }
        res
    }

    /// 上传主流程：扫描清单 → 逐个发送 → 创建空目录
    async fn push_item<F>(&self, serial: &str, local: &Path, remote_dir: &str, mut on_progress: F) -> AppResult<String>
    where
        F: FnMut(UploadProgress) + Send,
    {
        let name = local.file_name().and_then(|n| n.to_str()).ok_or_else(|| AppError::msg("无效的本地文件"))?;
        // 历史实现：拒绝文件夹
        // if tokio::fs::metadata(local).await?.is_dir() {
        //     return Err(AppError::msg(format!("「{name}」是文件夹，目前只支持上传文件")));
        // }
        let remote = join_remote(remote_dir, name);
        // 先扫描完整清单再建立会话：总量可知，且本地读取错误在写设备前暴露
        let plan = plan_upload(local, &remote).await?;
        // 全部为空文件时没有可计算的比例，总量按未知处理
        let total = Some(plan.files.iter().map(|f| f.size).sum::<u64>()).filter(|n| *n > 0);
        let mut state = UploadProgress {
            bytes: 0,
            total,
            is_dir: tokio::fs::metadata(local).await?.is_dir(),
            files: 0,
            total_files: plan.files.len() as u64,
            current: String::new(),
        };
        let mut last_emit = std::time::Instant::now();
        on_progress(state.clone());
        // 同一会话顺序发送全部文件，SEND 会自动创建缺失的父目录
        let mut sync = self.adb.sync(serial).await?;
        for f in &plan.files {
            let mut file = tokio::fs::File::open(&f.local).await?;
            state.current = f.remote.clone();
            sync.push(&mut file, &f.remote, 0o644, chrono::Utc::now().timestamp() as u32, |n| {
                state.bytes += n;
                if last_emit.elapsed() >= DOWNLOAD_EMIT_INTERVAL {
                    last_emit = std::time::Instant::now();
                    on_progress(state.clone());
                }
            })
            .await?;
            state.files += 1;
        }
        sync.quit().await;
        // sync 协议无法表达空目录，需单独创建
        for dir in &plan.empty_dirs {
            let out = self.adb.shell(serial, &format!("mkdir -p {} 2>&1", sh_quote(dir))).await?;
            if !out.trim().is_empty() {
                return Err(AppError::Adb(out.trim().to_string()));
            }
        }
        state.current.clear();
        on_progress(state);
        Ok(remote)
    }

    pub async fn delete(&self, serial: &str, path: &str) -> AppResult<()> {
        if path.trim_matches('/').is_empty() {
            return Err(AppError::msg("拒绝删除根目录"));
        }
        let out = self.adb.shell(serial, &format!("rm -rf {} 2>&1", sh_quote(path))).await?;
        if out.trim().is_empty() {
            Ok(())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    pub async fn mkdir(&self, serial: &str, path: &str) -> AppResult<()> {
        let out = self.adb.shell(serial, &format!("mkdir -p {} 2>&1", sh_quote(path))).await?;
        if out.trim().is_empty() {
            Ok(())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    /// 在原目录内重命名文件或文件夹，不覆盖已有条目。
    pub async fn rename(&self, serial: &str, path: &str, new_name: &str) -> AppResult<()> {
        let script = rename_script(path, new_name, chrono::Utc::now().timestamp_millis())?;
        let out = self.adb.shell(serial, &script).await?;
        if out.trim().is_empty() {
            Ok(())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    /// 递归列出目录下所有普通文件（跳过符号链接，避免环），
    /// 另返回目录（含 root 本身）及其修改时间，按发现顺序、父目录在前。
    async fn plan_tree(&self, serial: &str, root: &str) -> AppResult<(Vec<PlannedFile>, Vec<(String, u32)>)> {
        let mut sync = self.adb.sync(serial).await?;
        let (mode, size, mtime) = sync.stat(root).await?;
        let mut out = Vec::new();
        let mut dirs = Vec::new();
        if mode & S_IFMT == S_IFREG {
            out.push(PlannedFile { remote: root.to_string(), size: size as u64, mtime });
        } else if mode != 0 {
            dirs.push((root.trim_end_matches('/').to_string(), mtime));
            let mut stack = vec![root.trim_end_matches('/').to_string()];
            while let Some(dir) = stack.pop() {
                let entries = match sync.list(&dir).await {
                    Ok(e) => e,
                    Err(e) => {
                        tracing::debug!("跳过不可读目录 {dir}: {e}");
                        continue;
                    }
                };
                for e in entries {
                    let full = join_remote(&dir, &e.name);
                    if e.is_dir {
                        dirs.push((full.clone(), e.mtime));
                        stack.push(full);
                    } else if e.mode & S_IFMT == S_IFREG {
                        out.push(PlannedFile { remote: full, size: e.size, mtime: e.mtime });
                    }
                }
            }
        }
        sync.quit().await;
        Ok((out, dirs))
    }

    fn backup_root(&self) -> AppResult<PathBuf> {
        match self.config.settings().backup.dir {
            Some(d) if !d.is_empty() => Ok(PathBuf::from(d)),
            _ => Ok(self.app.path().download_dir()?.join("MDroids-Backup")),
        }
    }

    /// 启动备份作业，立即返回作业 ID；进度经 `backup:progress` 事件推送。
    pub async fn start_backup(
        self: &Arc<Self>,
        serials: Vec<String>,
        paths: Vec<String>,
        use_agent: bool,
    ) -> AppResult<String> {
        if serials.is_empty() || paths.is_empty() {
            return Err(AppError::msg("请选择设备与备份目录"));
        }
        let job_id = format!("bk-{:08x}", rand::random::<u32>());
        let cancel = CancellationToken::new();
        self.jobs.lock().expect("jobs lock").insert(job_id.clone(), cancel.clone());
        let root = self.backup_root()?;
        let settings = self.config.settings().backup;
        let this = self.clone();
        let job = job_id.clone();
        tauri::async_runtime::spawn(async move {
            let sem = Arc::new(Semaphore::new(settings.concurrency.max(1)));
            let mut set = tokio::task::JoinSet::new();
            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
            for serial in serials {
                let me = this.clone();
                let sem = sem.clone();
                let paths = paths.clone();
                let cancel = cancel.clone();
                let job = job.clone();
                let label = sanitize(&me.devices.label_of(&serial).await);
                let uid = me.devices.uid_of(&serial).await.unwrap_or_else(|| serial.clone());
                let dest = root.join(format!("{label}_{}", sanitize(&uid))).join(&stamp);
                let port = settings.agent_port;
                set.spawn(async move {
                    let _p = sem.acquire_owned().await;
                    let mut sink = ProgressSink {
                        app: me.app.clone(),
                        base: BackupProgress {
                            job_id: job,
                            serial: serial.clone(),
                            files: 0,
                            bytes: 0,
                            current: String::new(),
                            status: "running".into(),
                            error: None,
                            dest: dest.display().to_string(),
                        },
                        last_emit: std::time::Instant::now(),
                    };
                    sink.emit_now();
                    let res = if use_agent {
                        agent::backup(&me.app, &me.adb, &serial, &paths, &dest, port, &cancel, &mut sink).await
                    } else {
                        me.backup_via_adb(&serial, &paths, &dest, &cancel, &mut sink).await
                    };
                    sink.base.current.clear();
                    match res {
                        Ok(()) if cancel.is_cancelled() => sink.base.status = "cancelled".into(),
                        Ok(()) => sink.base.status = "done".into(),
                        Err(e) => {
                            sink.base.status = if cancel.is_cancelled() { "cancelled".into() } else { "failed".into() };
                            sink.base.error = Some(e.to_string());
                        }
                    }
                    sink.emit_now();
                });
            }
            while set.join_next().await.is_some() {}
            this.jobs.lock().expect("jobs lock").remove(&job);
            let _ = this.app.emit("backup:finished", job);
        });
        Ok(job_id)
    }

    pub fn cancel_backup(&self, job_id: &str) {
        if let Some(t) = self.jobs.lock().expect("jobs lock").get(job_id) {
            t.cancel();
        }
    }

    async fn backup_via_adb(
        &self,
        serial: &str,
        paths: &[String],
        dest: &Path,
        cancel: &CancellationToken,
        sink: &mut ProgressSink,
    ) -> AppResult<()> {
        for root in paths {
            let (files, dirs) = self.plan_tree(serial, root).await?;
            let created = filetimes::media_created(&self.adb, serial, root).await;
            let mut sync = self.adb.sync(serial).await?;
            for f in files {
                if cancel.is_cancelled() {
                    return Ok(());
                }
                let local = local_path_for(dest, &f.remote);
                if let Some(p) = local.parent() {
                    tokio::fs::create_dir_all(p).await?;
                }
                sink.file_started(&f.remote);
                let mut file = tokio::fs::File::create(&local).await?;
                let res = sync.pull(&f.remote, &mut file, |n| sink.bytes(n)).await;
                match res {
                    Ok(_) => {
                        drop(file);
                        filetimes::apply(&local, f.mtime as i64, created.get(&f.remote).copied());
                        sink.file_done();
                    }
                    Err(AppError::Adb(msg)) => {
                        // 单文件无权限等错误不终止整个备份；adbd 在 FAIL 后会关闭 sync 会话，需重开
                        tracing::debug!("跳过 {}: {msg}", f.remote);
                        drop(file);
                        let _ = tokio::fs::remove_file(&local).await;
                        sync = self.adb.sync(serial).await?;
                    }
                    Err(e) => return Err(e),
                }
            }
            sync.quit().await;
            // 目录时间最后写（由深到浅），含备份根目录本身
            for (dir, mtime) in dirs.iter().rev() {
                let local = local_path_for(dest, dir);
                if local.is_dir() {
                    filetimes::apply(&local, *mtime as i64, created.get(dir).copied());
                }
            }
        }
        Ok(())
    }
}

/// 待上传的单个本地文件
struct UploadFile {
    local: PathBuf,
    remote: String,
    size: u64,
}

/// 上传清单：文件列表与需要单独创建的远端空目录
#[derive(Default)]
struct UploadPlan {
    files: Vec<UploadFile>,
    empty_dirs: Vec<String>,
}

/// 展开本地上传项。指向文件的符号链接按目标内容上传；
/// 目录内指向目录的符号链接、失效链接与特殊文件会跳过，避免循环遍历。
async fn plan_upload(local: &Path, remote: &str) -> AppResult<UploadPlan> {
    let mut plan = UploadPlan::default();
    let meta = tokio::fs::metadata(local).await?;
    if !meta.is_dir() {
        plan.files.push(UploadFile { local: local.to_path_buf(), remote: remote.to_string(), size: meta.len() });
        return Ok(plan);
    }
    let mut stack = vec![(local.to_path_buf(), remote.to_string())];
    while let Some((dir, remote_dir)) = stack.pop() {
        let mut entries = tokio::fs::read_dir(&dir).await?;
        let mut empty = true;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let name = entry
                .file_name()
                .into_string()
                .map_err(|n| AppError::msg(format!("文件名无法识别：{}", n.to_string_lossy())))?;
            let target = join_remote(&remote_dir, &name);
            let kind = entry.file_type().await?;
            if kind.is_dir() {
                stack.push((path, target));
            } else {
                match tokio::fs::metadata(&path).await {
                    Ok(m) if m.is_file() => plan.files.push(UploadFile { local: path, remote: target, size: m.len() }),
                    // 普通文件读取失败需要报错；失效链接与特殊文件跳过
                    Err(e) if !kind.is_symlink() => return Err(e.into()),
                    _ => continue,
                }
            }
            empty = false;
        }
        if empty {
            plan.empty_dirs.push(remote_dir);
        }
    }
    Ok(plan)
}

pub fn join_remote(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// 生成重命名脚本：成功时无输出，失败时输出原因。
/// 仅大小写变化时经临时名两步改名：共享存储不区分大小写，直接 mv 会被判定为同一文件。
/// `stamp` 用于构造不易冲突的临时名。
fn rename_script(path: &str, new_name: &str, stamp: i64) -> AppResult<String> {
    let name = new_name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err(AppError::msg("名称无效：不能为空、不能包含 /"));
    }
    let (parent, old) = path
        .trim_end_matches('/')
        .rsplit_once('/')
        .filter(|(_, old)| !old.is_empty())
        .ok_or_else(|| AppError::msg("无法重命名该路径"))?;
    let from = sh_quote(&format!("{parent}/{old}"));
    let to = sh_quote(&format!("{parent}/{name}"));
    let case_only = old != name && old.to_lowercase() == name.to_lowercase();
    let (conflict, action) = if case_only {
        let tmp = sh_quote(&format!("{parent}/.rename-{stamp}"));
        (
            format!("[ -e {to} ] && ! [ {from} -ef {to} ]"),
            // 第二步失败时改回原名，避免文件停留在临时名
            format!("mv {from} {tmp} && {{ mv {tmp} {to} || mv {tmp} {from}; }}"),
        )
    } else {
        (format!("[ -e {to} ] || [ -L {to} ]"), format!("mv {from} {to}"))
    };
    Ok(format!("{{ if {conflict}; then echo 同名文件或文件夹已存在; else {action}; fi; }} 2>&1"))
}

fn sanitize_name(name: &str) -> String {
    name.chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 拖出下载不覆盖已有内容，但允许写入接收方预建的空占位
    #[test]
    fn occupied_only_when_target_has_content() {
        let root = std::env::temp_dir().join(format!("mdroids-drag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("zero"), "").unwrap();
        std::fs::write(root.join("data"), "x").unwrap();
        assert!(!is_occupied(&root.join("missing")));
        assert!(!is_occupied(&root.join("empty")));
        assert!(!is_occupied(&root.join("zero")));
        assert!(is_occupied(&root.join("data")));
        assert!(is_occupied(&root));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 文件夹上传保留层级，空目录单独记录，指向目录的链接不展开
    #[tokio::test]
    async fn plan_upload_keeps_structure() {
        let root = std::env::temp_dir().join(format!("mdroids-upload-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("a/b/data"), "xyz").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("loop")).unwrap();

        let plan = plan_upload(&root, "/sdcard/up").await.unwrap();
        let files: Vec<_> = plan.files.iter().map(|f| (f.remote.as_str(), f.size)).collect();
        assert_eq!(files, [("/sdcard/up/a/b/data", 3)]);
        assert_eq!(plan.empty_dirs, ["/sdcard/up/empty"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// 用本机 sh 执行脚本，校验冲突保护与仅大小写改名
    #[cfg(unix)]
    #[test]
    fn rename_script_protects_existing_entries() {
        let root = std::env::temp_dir().join(format!("mdroids-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("a b'c"), "1").unwrap();
        std::fs::write(root.join("keep"), "2").unwrap();
        let run = |from: &str, to: &str| {
            let script = rename_script(&format!("{}/{from}", root.display()), to, 1).unwrap();
            let out = std::process::Command::new("sh").arg("-c").arg(script).output().unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let names = || {
            let mut v: Vec<_> =
                std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };

        assert!(!run("a b'c", "keep").is_empty());
        assert!(!run("a b'c", "dir").is_empty());
        assert_eq!(std::fs::read_to_string(root.join("keep")).unwrap(), "2");
        assert_eq!(run("a b'c", "new"), "");
        assert_eq!(run("new", "NEW"), "");
        assert_eq!(names(), ["NEW", "dir", "keep"]);
        assert!(!run("missing", "other").is_empty());
        assert!(rename_script("/sdcard/a", "b/c", 1).is_err());
        assert!(rename_script("/sdcard/a", "..", 1).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
