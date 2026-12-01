use serde::Serialize;
use tauri::State;

use crate::config::{AdbSource, Settings};
use crate::error::{AppError, AppResult};
use crate::services::devices::AdbStatus;
use crate::state::AppState;
use crate::toolchain::platform_tools::{self, ToolInfo};
use crate::toolchain::scrcpy_server;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub platform: String,
    pub source: AdbSource,
    pub adb: AdbStatus,
    pub active_adb_path: Option<String>,
    pub active_error: Option<String>,
    pub managed: ToolInfo,
    pub system: Option<ToolInfo>,
    pub download_url: Option<String>,
    /// 实际使用的版本
    pub scrcpy_version: String,
    /// remote-config 中的内置版本（投屏协议按此版本适配）
    pub scrcpy_builtin_version: String,
    pub scrcpy_downloaded: bool,
    pub agent_available: bool,
}

#[tauri::command]
pub async fn get_dashboard(state: State<'_, AppState>) -> AppResult<Dashboard> {
    let managed = platform_tools::inspect(&platform_tools::managed_dir(&state.app)?).await;
    let system = match platform_tools::find_system_dir() {
        Some(d) => Some(platform_tools::inspect(&d).await),
        None => None,
    };
    let (active_adb_path, active_error) = match state.server.resolve_adb_path() {
        Ok(p) => (Some(p.display().to_string()), None),
        Err(e) => (None, Some(e.to_string())),
    };
    let remote = state.config.remote();
    let scrcpy = state.config.scrcpy_remote();
    Ok(Dashboard {
        platform: platform_tools::platform_key().into(),
        source: state.server.effective_source(),
        adb: state.devices.adb_status(),
        active_adb_path,
        active_error,
        managed,
        system,
        download_url: remote.platform_tools.downloads.get(platform_tools::platform_key()).cloned(),
        scrcpy_version: scrcpy.version.clone(),
        scrcpy_builtin_version: remote.scrcpy.version.clone(),
        scrcpy_downloaded: scrcpy_server::server_path(&state.app, &scrcpy.version)?.exists(),
        agent_available: scrcpy_server::agent_jar_path(&state.app).is_ok(),
    })
}

#[tauri::command]
pub async fn check_platform_tools_latest(state: State<'_, AppState>) -> AppResult<String> {
    platform_tools::fetch_latest_version(&state.config.remote().platform_tools.repository_xml).await
}

#[tauri::command]
pub async fn download_platform_tools(state: State<'_, AppState>) -> AppResult<ToolInfo> {
    let url = state
        .config
        .remote()
        .platform_tools
        .downloads
        .get(platform_tools::platform_key())
        .cloned()
        .ok_or_else(|| AppError::msg("remote-config.json 中没有当前平台的下载地址"))?;
    // 正在运行内置 adb（更新）时先停 server，否则 Windows 下无法覆盖 adb.exe；
    // 首次下载时 server 可能正由本机 adb 提供，不必停，下载期间设备保持在线
    let running_managed = state.server.effective_source() == AdbSource::Managed;
    if running_managed {
        let _ = state.adb.kill_server().await;
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    }
    let info = platform_tools::download_and_install(&state.app, &url).await?;
    // 偏好内置环境时，下载完成即生效：用内置 adb 重启 server（首次下载会从本机 adb 切换过来）
    if state.config.settings().adb_source == AdbSource::Managed {
        let _ = state.server.restart().await;
    } else if running_managed {
        let _ = state.server.ensure_started().await;
    }
    Ok(info)
}

/// 切换 platform-tools 来源并用新 adb 重启 server。
#[tauri::command]
pub async fn use_platform_tools(state: State<'_, AppState>, source: AdbSource) -> AppResult<Dashboard> {
    let mut s = state.config.settings();
    s.adb_source = source;
    state.config.save_settings(s)?;
    state.server.resolve_adb_path()?;
    state.server.restart().await?;
    get_dashboard(state).await
}

/// 删除内置环境。正在使用时先停 server（Windows 下 adb.exe 被占用无法删除），
/// 删除后若本机环境可用则自动切换过去，否则保持来源不变（adb 将不可用，直到重新下载）。
#[tauri::command]
pub async fn delete_platform_tools(state: State<'_, AppState>) -> AppResult<Dashboard> {
    let using_managed = state.server.effective_source() == AdbSource::Managed;
    if using_managed {
        let _ = state.adb.kill_server().await;
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    }
    platform_tools::remove_managed(&state.app).await?;
    if using_managed && platform_tools::find_system_dir().is_some() {
        let mut s = state.config.settings();
        s.adb_source = AdbSource::System;
        state.config.save_settings(s)?;
        let _ = state.server.restart().await;
    }
    get_dashboard(state).await
}

/// 当前 adb server 状态。状态变化通过 adb:status 事件推送，但应用启动时 server 往往在前端开始监听之前就已就绪，
/// 前端初始化时需主动拉取一次
#[tauri::command]
pub fn get_adb_status(state: State<'_, AppState>) -> AdbStatus {
    state.devices.adb_status()
}

#[tauri::command]
pub async fn check_scrcpy_latest() -> AppResult<String> {
    scrcpy_server::fetch_latest_version().await
}

/// 切换 scrcpy-server 版本：先下载成功再切换，失败时保持原版本；None 恢复内置版本。
/// 旧版本文件保留在数据目录，切回时无需重新下载。对已打开的投屏窗口不生效。
#[tauri::command]
pub async fn use_scrcpy_version(state: State<'_, AppState>, version: Option<String>) -> AppResult<Dashboard> {
    let mut s = state.config.settings();
    match version.map(|v| v.trim().trim_start_matches('v').to_string()) {
        Some(v) if v != state.config.remote().scrcpy.version => {
            if !scrcpy_server::valid_version(&v) {
                return Err(AppError::msg(format!("无效的版本号: {v}")));
            }
            if !crate::config::scrcpy_compatible(&v) {
                return Err(AppError::msg(format!(
                    "scrcpy-server v{v} 与投屏协议不兼容，需 v{}.0 及以上",
                    crate::config::MIN_SCRCPY_MAJOR
                )));
            }
            scrcpy_server::ensure_server(&state.app, &crate::config::ScrcpyRemote::official(&v)).await?;
            s.scrcpy_server_version = Some(v);
        }
        _ => s.scrcpy_server_version = None,
    }
    state.config.save_settings(s)?;
    get_dashboard(state).await
}

#[tauri::command]
pub async fn restart_adb_server(state: State<'_, AppState>) -> AppResult<u32> {
    // 立即回写状态，不等后台循环重连，界面能马上反映结果
    match state.server.restart().await {
        Ok(v) => {
            state.devices.set_status(AdbStatus { running: true, version: Some(v), error: None });
            Ok(v)
        }
        Err(e) => {
            state.devices.set_status(AdbStatus { running: false, version: None, error: Some(e.to_string()) });
            Err(e)
        }
    }
}

#[tauri::command]
pub async fn download_scrcpy_server(state: State<'_, AppState>) -> AppResult<String> {
    let remote = state.config.scrcpy_remote();
    let p = scrcpy_server::ensure_server(&state.app, &remote).await?;
    Ok(p.display().to_string())
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.config.settings()
}

#[tauri::command]
pub fn save_settings(state: State<'_, AppState>, settings: Settings) -> AppResult<Settings> {
    // platform-tools 来源只通过仪表盘切换，避免设置页误改导致 server 重启
    let current = state.config.settings();
    let mut s = settings;
    s.adb_source = current.adb_source;
    s.scrcpy_server_version = current.scrcpy_server_version;
    state.config.save_settings(s.clone())?;
    state.screenshots.kick();
    Ok(s)
}
