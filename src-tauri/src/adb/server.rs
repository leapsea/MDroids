//! adb server 生命周期：按设置选择 platform-tools 来源，必要时 `adb start-server`。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tauri::AppHandle;

use super::AdbClient;
use crate::config::{AdbSource, ConfigStore};
use crate::error::{AppError, AppResult};
use crate::toolchain::platform_tools;

pub struct AdbServerManager {
    app: AppHandle,
    config: Arc<ConfigStore>,
    adb: Arc<AdbClient>,
    lock: tokio::sync::Mutex<()>,
}

impl AdbServerManager {
    pub fn new(app: AppHandle, config: Arc<ConfigStore>, adb: Arc<AdbClient>) -> Self {
        Self { app, config, adb, lock: tokio::sync::Mutex::new(()) }
    }

    /// 实际生效的来源：设置里保存的是用户偏好，偏好的环境不可用时自动改用另一个可用的环境
    /// （例如默认偏好内置环境但尚未下载，而本机已有 adb）。不写回设置，下载内置环境后自动切回偏好。
    pub fn effective_source(&self) -> AdbSource {
        let managed_ok = platform_tools::managed_dir(&self.app)
            .map(|d| d.join(platform_tools::adb_exe()).exists())
            .unwrap_or(false);
        let system_ok = platform_tools::find_system_dir().is_some();
        match self.config.settings().adb_source {
            AdbSource::Managed if !managed_ok && system_ok => AdbSource::System,
            AdbSource::System if !system_ok && managed_ok => AdbSource::Managed,
            s => s,
        }
    }

    pub fn resolve_adb_path(&self) -> AppResult<PathBuf> {
        let path = match self.effective_source() {
            AdbSource::Managed => platform_tools::managed_dir(&self.app)?.join(platform_tools::adb_exe()),
            AdbSource::System => platform_tools::find_system_dir()
                .ok_or_else(|| AppError::msg("未在 PATH / ANDROID_HOME 中找到 adb"))?
                .join(platform_tools::adb_exe()),
        };
        if !path.exists() {
            return Err(AppError::msg(format!("adb 不存在: {}，请在仪表盘下载内置环境或改用本机环境", path.display())));
        }
        Ok(path)
    }

    /// server 已在运行则直接返回版本；否则用当前选择的 adb 启动。
    pub async fn ensure_started(&self) -> AppResult<u32> {
        let _g = self.lock.lock().await;
        if let Ok(v) = self.adb.server_version().await {
            return Ok(v);
        }
        let path = self.resolve_adb_path()?;
        let mut cmd = tokio::process::Command::new(&path);
        cmd.arg("start-server");
        hide_window(&mut cmd);
        let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
            .await
            .map_err(|_| AppError::Timeout("adb start-server".into()))??;
        if !out.status.success() {
            return Err(AppError::Adb(format!("adb start-server 失败: {}", String::from_utf8_lossy(&out.stderr))));
        }
        self.adb.server_version().await
    }

    /// 切换 platform-tools 来源后调用：停掉旧 server，用新 adb 启动。
    pub async fn restart(&self) -> AppResult<u32> {
        let _ = self.adb.kill_server().await;
        tokio::time::sleep(Duration::from_millis(800)).await;
        self.ensure_started().await
    }
}

pub fn hide_window(cmd: &mut tokio::process::Command) {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}
