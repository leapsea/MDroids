use std::time::Duration;

use tauri::State;

use crate::domain::DeviceView;
use crate::error::{AppError, AppResult};
use crate::services::agent::device_ip;
use crate::state::AppState;

#[tauri::command]
pub async fn list_devices(state: State<'_, AppState>) -> AppResult<Vec<DeviceView>> {
    state.devices.list().await
}

#[tauri::command]
pub async fn set_device_note(state: State<'_, AppState>, uid: String, alias: String, note: String) -> AppResult<()> {
    state.devices.set_note(&uid, alias.trim(), note.trim()).await
}

#[tauri::command]
pub async fn remove_device(state: State<'_, AppState>, serial: Option<String>, uid: Option<String>) -> AppResult<()> {
    state.devices.remove(serial, uid).await
}

#[tauri::command]
pub async fn refresh_screenshot(state: State<'_, AppState>, serial: String) -> AppResult<()> {
    let width = state.config.settings().screenshot.thumb_width;
    state.screenshots.capture_thumb(&serial, width).await
}

#[tauri::command]
pub async fn save_screenshot(state: State<'_, AppState>, serial: String) -> AppResult<String> {
    state.screenshots.save_full(&serial).await
}

#[tauri::command]
pub fn open_screenshot(state: State<'_, AppState>, path: String) -> AppResult<()> {
    state.screenshots.open_shot(&path)
}

#[tauri::command]
pub fn reveal_screenshot(state: State<'_, AppState>, path: String) -> AppResult<()> {
    state.screenshots.reveal_shot(&path)
}

#[tauri::command]
pub async fn shutdown_device(state: State<'_, AppState>, serial: String) -> AppResult<String> {
    state.devices.require_online(&serial).await?;
    state.executor.run_one(&serial, &crate::domain::TaskAction::Shutdown).await
}

#[tauri::command]
pub async fn reboot_device(state: State<'_, AppState>, serial: String) -> AppResult<()> {
    state.adb.reboot(&serial).await
}

#[tauri::command]
pub async fn connect_device(state: State<'_, AppState>, addr: String) -> AppResult<String> {
    let addr = if addr.contains(':') { addr } else { format!("{addr}:5555") };
    state.adb.connect_device(addr.trim()).await
}

#[tauri::command]
pub async fn disconnect_device(state: State<'_, AppState>, addr: String) -> AppResult<String> {
    state.adb.disconnect_device(&addr).await
}

#[tauri::command]
pub async fn pair_device(state: State<'_, AppState>, addr: String, code: String) -> AppResult<String> {
    state.adb.pair(addr.trim(), code.trim()).await
}

/// USB 设备切换为无线：tcpip 5555 后按 wlan0 地址连接。
#[tauri::command]
pub async fn enable_wireless(state: State<'_, AppState>, serial: String) -> AppResult<String> {
    let ip = device_ip(&state.adb, &serial).await?;
    state.adb.tcpip(&serial, 5555).await?;
    let addr = format!("{ip}:5555");
    let mut last = AppError::msg("连接失败");
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        match state.adb.connect_device(&addr).await {
            Ok(_) => return Ok(addr),
            Err(e) => last = e,
        }
    }
    Err(last)
}
