//! 配置分两类：
//! - `Settings`：用户可见、可在设置页修改，持久化到 `<config>/settings.json`。
//! - `RemoteConfig`：远端下载地址等，不在 UI 暴露。内置默认值编译期嵌入，
//!   若 `<config>/remote-config.json` 存在则覆盖，便于不发版替换地址。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

const DEFAULT_REMOTE: &str = include_str!("../../resources/remote-config.json");

/// 投屏协议按 scrcpy v5 适配：v5 起视频头只含 codec id、尺寸改由 session 包下发、帧标志位整体右移一位，
/// 与 v3/v4 的流格式不兼容，低于此主版本的 scrcpy-server 一律不使用。
pub const MIN_SCRCPY_MAJOR: u32 = 5;

/// 版本号主版本 ≥ MIN_SCRCPY_MAJOR 才与当前投屏协议实现兼容
pub fn scrcpy_compatible(version: &str) -> bool {
    version.split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m >= MIN_SCRCPY_MAJOR)
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AdbSource {
    /// 内置环境：应用自行下载、托管的 platform-tools
    #[default]
    Managed,
    /// 本机环境：PATH / ANDROID_HOME 中探测到的 adb。
    /// 旧版本的「本地目录」来源（local）已移除，读取旧配置时按本机环境处理
    #[serde(alias = "local")]
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScreenshotSettings {
    pub enabled: bool,
    pub interval_secs: u64,
    pub concurrency: usize,
    pub thumb_width: u32,
}

impl Default for ScreenshotSettings {
    fn default() -> Self {
        Self { enabled: true, interval_secs: 10, concurrency: 6, thumb_width: 270 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ScrcpySettings {
    /// 长边最大像素，0 表示不限制
    pub max_size: u32,
    /// 码率 bps
    pub video_bit_rate: u32,
    pub max_fps: u32,
    pub stay_awake: bool,
    pub show_touches: bool,
    pub turn_screen_off: bool,
    pub power_off_on_close: bool,
}

impl Default for ScrcpySettings {
    fn default() -> Self {
        Self {
            max_size: 1280,
            video_bit_rate: 8_000_000,
            max_fps: 60,
            stay_awake: true,
            show_touches: false,
            turn_screen_off: false,
            power_off_on_close: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BackupSettings {
    /// 备份根目录，为空时使用 `<下载目录>/MDroids-Backup`
    pub dir: Option<String>,
    pub concurrency: usize,
    /// WiFi 加速模式下 agent 在手机上监听的端口
    pub agent_port: u16,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self { dir: None, concurrency: 4, agent_port: 27199 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub adb_source: AdbSource,
    /// 仪表盘切换的 scrcpy-server 版本；为空时使用 remote-config 中的内置版本
    pub scrcpy_server_version: Option<String>,
    pub screenshot: ScreenshotSettings,
    pub scrcpy: ScrcpySettings,
    pub backup: BackupSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformToolsRemote {
    /// key: windows / macos / linux
    pub downloads: HashMap<String, String>,
    pub repository_xml: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrcpyRemote {
    pub version: String,
    pub server_url: String,
}

impl ScrcpyRemote {
    /// 官方发布页的下载地址规则
    pub fn official(version: &str) -> Self {
        Self {
            server_url: format!(
                "https://github.com/Genymobile/scrcpy/releases/download/v{version}/scrcpy-server-v{version}"
            ),
            version: version.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteConfig {
    pub platform_tools: PlatformToolsRemote,
    pub scrcpy: ScrcpyRemote,
}

pub struct ConfigStore {
    dir: PathBuf,
    settings: RwLock<Settings>,
    remote: RemoteConfig,
}

impl ConfigStore {
    pub fn load(dir: PathBuf) -> AppResult<Self> {
        std::fs::create_dir_all(&dir)?;

        let settings_path = dir.join("settings.json");
        let settings = match std::fs::read_to_string(&settings_path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("settings.json 解析失败，使用默认值: {e}");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };

        let default_remote: RemoteConfig = serde_json::from_str(DEFAULT_REMOTE)?;
        let mut remote = match std::fs::read_to_string(dir.join("remote-config.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("remote-config.json 解析失败，使用内置默认值: {e}");
                default_remote.clone()
            }),
            Err(_) => default_remote.clone(),
        };
        // 配置目录中旧的覆盖文件可能仍指向 v3 等不兼容版本，此时 scrcpy 部分退回内置默认值
        if !scrcpy_compatible(&remote.scrcpy.version) {
            tracing::warn!(
                "remote-config.json 中的 scrcpy-server v{} 与投屏协议不兼容（需 v{MIN_SCRCPY_MAJOR}+），改用内置 v{}",
                remote.scrcpy.version,
                default_remote.scrcpy.version
            );
            remote.scrcpy = default_remote.scrcpy;
        }

        Ok(Self { dir, settings: RwLock::new(settings), remote })
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().expect("settings lock poisoned").clone()
    }

    pub fn save_settings(&self, s: Settings) -> AppResult<()> {
        let text = serde_json::to_string_pretty(&s)?;
        std::fs::write(self.dir.join("settings.json"), text)?;
        *self.settings.write().expect("settings lock poisoned") = s;
        Ok(())
    }

    pub fn remote(&self) -> &RemoteConfig {
        &self.remote
    }

    /// 实际使用的 scrcpy-server：用户在仪表盘切换过版本时，按官方发布地址规则拼出下载链接。
    /// 旧版本应用保存的不兼容版本（如 3.3.1）被忽略，回到内置版本。
    pub fn scrcpy_remote(&self) -> ScrcpyRemote {
        match self.settings().scrcpy_server_version {
            Some(v) if v != self.remote.scrcpy.version && scrcpy_compatible(&v) => ScrcpyRemote::official(&v),
            _ => self.remote.scrcpy.clone(),
        }
    }
}
