use std::path::PathBuf;

use tauri::ipc::Channel;
use tauri::State;

use crate::adb::sync::RemoteEntry;
use crate::error::{AppError, AppResult};
use crate::services::files::{DragEntry, UploadProgress};
use crate::state::AppState;
use crate::toolchain::scrcpy_server::agent_jar_path;

#[tauri::command]
pub async fn list_dir(state: State<'_, AppState>, serial: String, path: String) -> AppResult<Vec<RemoteEntry>> {
    state.files.list_dir(&serial, &path).await
}

#[tauri::command]
pub async fn pull_path(
    state: State<'_, AppState>,
    serial: String,
    remote: String,
    local_dir: String,
    task_id: Option<String>,
) -> AppResult<String> {
    state.files.pull(&serial, &remote, &PathBuf::from(local_dir), task_id).await
}

/// 把设备文件拖到访达（仅 macOS）：发起系统拖拽，用户松手后才下载。
/// 返回 false 表示鼠标已松开，未发起拖拽。
#[tauri::command]
pub async fn start_file_drag(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
    entries: Vec<DragEntry>,
) -> AppResult<bool> {
    if entries.is_empty() {
        return Err(AppError::msg("没有可拖动的文件"));
    }
    let specs = entries.into_iter().map(|e| state.files.drag_spec(e)).collect::<AppResult<Vec<_>>>()?;
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let win = window.clone();
        // AppKit 的拖拽必须在主线程发起
        window
            .run_on_main_thread(move || {
                let res = win.ns_window().map_err(|e| e.to_string()).and_then(|ptr| {
                    // SAFETY: 指针来自 Tauri，闭包持有 win，且主线程执行期间窗口不会被销毁
                    unsafe { crate::services::file_drag::start_drag(ptr, specs) }
                });
                let _ = tx.send(res);
            })
            .map_err(|e| AppError::msg(e.to_string()))?;
        rx.await.map_err(|_| AppError::msg("发起拖拽失败"))?.map_err(AppError::msg)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (window, specs);
        Err(AppError::msg("拖出下载目前只支持 macOS"))
    }
}

/// 取消下载任务（pull_path 携带 taskId 时生效）
#[tauri::command]
pub fn cancel_download(state: State<'_, AppState>, task_id: String) {
    state.files.cancel_download(&task_id);
}

/// 在系统文件管理器中定位下载任务的保存位置
#[tauri::command]
pub fn reveal_download(state: State<'_, AppState>, task_id: String) -> AppResult<()> {
    state.files.reveal_download(&task_id)
}

#[tauri::command]
pub async fn push_file(
    state: State<'_, AppState>,
    serial: String,
    local_path: String,
    remote_dir: String,
    task_id: Option<String>,
    on_progress: Channel<UploadProgress>,
) -> AppResult<String> {
    state
        .files
        .push(&serial, &PathBuf::from(local_path), &remote_dir, task_id, |p| {
            // 窗口已关闭时推送会失败，不影响上传本身
            let _ = on_progress.send(p);
        })
        .await
}

#[tauri::command]
pub async fn rename_path(state: State<'_, AppState>, serial: String, path: String, new_name: String) -> AppResult<()> {
    state.files.rename(&serial, &path, &new_name).await
}

#[tauri::command]
pub async fn delete_path(state: State<'_, AppState>, serial: String, path: String) -> AppResult<()> {
    state.files.delete(&serial, &path).await
}

#[tauri::command]
pub async fn make_dir(state: State<'_, AppState>, serial: String, path: String) -> AppResult<()> {
    state.files.mkdir(&serial, &path).await
}

#[tauri::command]
pub async fn start_backup(
    state: State<'_, AppState>,
    serials: Vec<String>,
    paths: Vec<String>,
    use_agent: bool,
) -> AppResult<String> {
    state.files.start_backup(serials, paths, use_agent).await
}

#[tauri::command]
pub fn cancel_backup(state: State<'_, AppState>, job_id: String) {
    state.files.cancel_backup(&job_id);
}

#[tauri::command]
pub fn agent_available(state: State<'_, AppState>) -> bool {
    agent_jar_path(&state.app).is_ok()
}
