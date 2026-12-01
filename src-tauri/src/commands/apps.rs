use std::path::PathBuf;

use tauri::State;

use crate::domain::{BatchResult, TaskAction};
use crate::error::AppResult;
use crate::services::apps::AppInfo;
use crate::state::AppState;

#[tauri::command]
pub async fn list_apps(state: State<'_, AppState>, serial: String, include_system: bool) -> AppResult<Vec<AppInfo>> {
    state.apps.list(&serial, include_system).await
}

#[tauri::command]
pub async fn uninstall_app(state: State<'_, AppState>, serial: String, package: String) -> AppResult<String> {
    state.apps.uninstall(&serial, &package).await
}

/// 批量安装：同一个 APK 并发装到多台设备。
#[tauri::command]
pub async fn install_apk(
    state: State<'_, AppState>,
    serials: Vec<String>,
    apk_path: String,
) -> AppResult<Vec<BatchResult>> {
    Ok(state.executor.run_batch(serials, TaskAction::InstallApk { path: apk_path }).await)
}

#[tauri::command]
pub async fn export_app(
    state: State<'_, AppState>,
    serial: String,
    package: String,
    dest_dir: String,
) -> AppResult<Vec<String>> {
    state.apps.export(&serial, &package, &PathBuf::from(dest_dir)).await
}

#[tauri::command]
pub async fn launch_app(
    state: State<'_, AppState>,
    serial: String,
    package: String,
    activity: Option<String>,
) -> AppResult<String> {
    state.apps.launch(&serial, &package, activity.as_deref()).await
}

#[tauri::command]
pub async fn list_activities(
    state: State<'_, AppState>,
    serial: String,
    package: String,
) -> AppResult<crate::services::apps::ActivityList> {
    state.apps.activities(&serial, &package).await
}

#[tauri::command]
pub async fn freeze_app(state: State<'_, AppState>, serial: String, package: String) -> AppResult<String> {
    state.apps.freeze(&serial, &package).await
}

#[tauri::command]
pub async fn unfreeze_app(state: State<'_, AppState>, serial: String, package: String) -> AppResult<String> {
    state.apps.unfreeze(&serial, &package).await
}

#[tauri::command]
pub async fn stop_app(state: State<'_, AppState>, serial: String, package: String) -> AppResult<String> {
    state.apps.stop(&serial, &package).await
}
