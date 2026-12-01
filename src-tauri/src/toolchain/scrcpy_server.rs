//! scrcpy-server 与 mdroids-agent 两个"推送到手机执行"的 jar 的本地路径管理。

use std::path::PathBuf;

use tauri::path::BaseDirectory;
use tauri::{AppHandle, Manager};

use super::platform_tools::{download_file, http_client};
use crate::config::ScrcpyRemote;
use crate::error::{AppError, AppResult};

pub fn server_path(app: &AppHandle, version: &str) -> AppResult<PathBuf> {
    Ok(app.path().app_data_dir()?.join("scrcpy").join(format!("scrcpy-server-v{version}")))
}

/// 本地不存在时按 remote-config 下载。scrcpy-server 必须与协议版本号严格一致。
pub async fn ensure_server(app: &AppHandle, remote: &ScrcpyRemote) -> AppResult<PathBuf> {
    let path = server_path(app, &remote.version)?;
    if !path.exists() {
        download_file(app, &remote.server_url, &path, "scrcpy-server").await?;
    }
    Ok(path)
}

/// 查询 scrcpy 官方最新发布版本号（去掉前缀 v）
pub async fn fetch_latest_version() -> AppResult<String> {
    let text = http_client()?
        .get("https://api.github.com/repos/Genymobile/scrcpy/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let tag = v["tag_name"].as_str().ok_or_else(|| AppError::msg("发布信息中没有版本号"))?;
    Ok(tag.trim_start_matches('v').to_string())
}

/// 版本号只允许数字与点，防止拼接下载地址 / 文件名时注入
pub fn valid_version(v: &str) -> bool {
    !v.is_empty() && v.len() <= 16 && v.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// 优先使用安装包内资源，其次数据目录（便于手动放置），开发模式下再找源码目录。
pub fn agent_jar_path(app: &AppHandle) -> AppResult<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(p) = app.path().resolve("resources/mdroids-agent.jar", BaseDirectory::Resource) {
        candidates.push(p);
    }
    if let Ok(d) = app.path().app_data_dir() {
        candidates.push(d.join("agent").join("mdroids-agent.jar"));
    }
    #[cfg(debug_assertions)]
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/mdroids-agent.jar"));

    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| AppError::msg("未找到 mdroids-agent.jar，请先执行 agent/build.sh 构建"))
}
