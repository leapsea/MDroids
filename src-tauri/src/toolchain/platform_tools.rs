//! platform-tools 探测、远端最新版本查询、下载与解压。

use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

use crate::adb::server::hide_window;
use crate::error::{AppError, AppResult};

pub fn adb_exe() -> &'static str {
    if cfg!(windows) {
        "adb.exe"
    } else {
        "adb"
    }
}

/// 与 remote-config.json 中 downloads 的 key 对应
pub fn platform_key() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// 内置环境的存放根目录：开发构建放在项目根目录（便于查看与清理，已加入 .gitignore）；
/// 打包后放应用数据目录——写入 .app 包内会破坏 macOS 签名，Windows Program Files 普通用户也不可写。
fn managed_root(app: &AppHandle) -> AppResult<PathBuf> {
    if cfg!(debug_assertions) {
        Ok(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap_or(Path::new(".")).to_path_buf())
    } else {
        Ok(app.path().app_data_dir()?)
    }
}

pub fn managed_dir(app: &AppHandle) -> AppResult<PathBuf> {
    Ok(managed_root(app)?.join("platform-tools"))
}

/// 删除内置环境。调用方需先停掉正在使用它的 adb server。
pub async fn remove_managed(app: &AppHandle) -> AppResult<()> {
    let dir = managed_dir(app)?;
    if dir.exists() {
        tokio::fs::remove_dir_all(&dir).await?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub dir: String,
    pub adb_path: String,
    pub exists: bool,
    pub version: Option<String>,
}

/// 读取目录中的 adb 及版本：优先 source.properties，其次 `adb version`。
pub async fn inspect(dir: &Path) -> ToolInfo {
    let adb = dir.join(adb_exe());
    let exists = adb.exists();
    let mut version = None;
    if exists {
        let real_dir = std::fs::canonicalize(&adb)
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| dir.to_path_buf());
        version = read_source_properties(&real_dir.join("source.properties"))
            .or(read_source_properties(&dir.join("source.properties")));
        if version.is_none() {
            version = adb_version(&adb).await;
        }
    }
    ToolInfo { dir: dir.display().to_string(), adb_path: adb.display().to_string(), exists, version }
}

fn read_source_properties(p: &Path) -> Option<String> {
    let text = std::fs::read_to_string(p).ok()?;
    text.lines().find_map(|l| l.strip_prefix("Pkg.Revision=")).map(|v| v.trim().to_string())
}

async fn adb_version(adb: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new(adb);
    cmd.arg("version");
    hide_window(&mut cmd);
    let out = tokio::time::timeout(std::time::Duration::from_secs(10), cmd.output()).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    // 输出示例：Android Debug Bridge version 1.0.41 \n Version 35.0.2-12147458
    text.lines()
        .find_map(|l| l.trim().strip_prefix("Version "))
        .map(|v| v.split('-').next().unwrap_or(v).trim().to_string())
}

/// 在 PATH、ANDROID_HOME、常见 SDK 默认位置中查找 platform-tools 目录。
pub fn find_system_dir() -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&paths) {
            if p.join(adb_exe()).is_file() {
                return Some(p);
            }
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(v) = std::env::var_os(var) {
            candidates.push(PathBuf::from(v).join("platform-tools"));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        candidates.push(PathBuf::from(&home).join("Library/Android/sdk/platform-tools"));
        candidates.push(PathBuf::from(&home).join("Android/Sdk/platform-tools"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join("Android/Sdk/platform-tools"));
    }
    // macOS Homebrew
    candidates.push(PathBuf::from("/opt/homebrew/bin"));
    candidates.push(PathBuf::from("/usr/local/bin"));
    candidates.into_iter().find(|p| p.join(adb_exe()).is_file())
}

pub(crate) fn http_client() -> AppResult<reqwest::Client> {
    Ok(reqwest::Client::builder().user_agent("MDroids").connect_timeout(std::time::Duration::from_secs(15)).build()?)
}

/// 从 Google SDK 仓库清单中解析 platform-tools 的最新版本号。
pub async fn fetch_latest_version(repository_xml: &str) -> AppResult<String> {
    let xml = http_client()?.get(repository_xml).send().await?.error_for_status()?.text().await?;
    let start = xml.find("path=\"platform-tools\"").ok_or_else(|| AppError::msg("仓库清单中未找到 platform-tools"))?;
    let rest = &xml[start..];
    let end = rest.find("</remotePackage>").unwrap_or(rest.len());
    let block = &rest[..end];
    let tag = |name: &str| -> Option<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let s = block.find(&open)? + open.len();
        let e = block[s..].find(&close)? + s;
        Some(block[s..e].trim().to_string())
    };
    let major = tag("major").ok_or_else(|| AppError::msg("版本解析失败"))?;
    let minor = tag("minor").unwrap_or_else(|| "0".into());
    let micro = tag("micro").unwrap_or_else(|| "0".into());
    Ok(format!("{major}.{minor}.{micro}"))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub what: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub stage: String,
}

/// 流式下载到文件，通过 `toolchain:progress` 事件上报进度。
pub async fn download_file(app: &AppHandle, url: &str, dest: &Path, what: &str) -> AppResult<()> {
    let resp = http_client()?.get(url).send().await?.error_for_status()?;
    let total = resp.content_length();
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let tmp = dest.with_extension("part");
    let mut file = tokio::fs::File::create(&tmp).await?;
    let mut stream = resp.bytes_stream();
    let mut downloaded = 0u64;
    let mut last_emit = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk).await?;
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 256 * 1024 {
            last_emit = downloaded;
            let _ = app.emit(
                "toolchain:progress",
                DownloadProgress { what: what.into(), downloaded, total, stage: "download".into() },
            );
        }
    }
    file.flush().await?;
    drop(file);
    tokio::fs::rename(&tmp, dest).await?;
    let _ = app.emit(
        "toolchain:progress",
        DownloadProgress { what: what.into(), downloaded, total, stage: "downloaded".into() },
    );
    Ok(())
}

/// 下载并解压到托管目录。调用方需先停掉正在使用托管 adb 的 server（Windows 下文件被占用）。
pub async fn download_and_install(app: &AppHandle, url: &str) -> AppResult<ToolInfo> {
    let data_dir = managed_root(app)?;
    tokio::fs::create_dir_all(&data_dir).await?;
    let zip_path = data_dir.join("platform-tools.zip");
    download_file(app, url, &zip_path, "platform-tools").await?;

    let extract_dir = data_dir.join(".platform-tools-extract");
    let target = managed_dir(app)?;
    let zip_clone = zip_path.clone();
    let extract_clone = extract_dir.clone();
    tokio::task::spawn_blocking(move || extract_zip(&zip_clone, &extract_clone)).await??;

    let extracted = extract_dir.join("platform-tools");
    if !extracted.join(adb_exe()).exists() {
        return Err(AppError::msg("压缩包结构异常：未找到 platform-tools/adb"));
    }
    if target.exists() {
        tokio::fs::remove_dir_all(&target).await?;
    }
    tokio::fs::rename(&extracted, &target).await?;
    let _ = tokio::fs::remove_dir_all(&extract_dir).await;
    let _ = tokio::fs::remove_file(&zip_path).await;
    let _ = app.emit(
        "toolchain:progress",
        DownloadProgress { what: "platform-tools".into(), downloaded: 0, total: None, stage: "installed".into() },
    );
    Ok(inspect(&target).await)
}

fn extract_zip(zip_path: &Path, dest: &Path) -> AppResult<()> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    std::fs::create_dir_all(dest)?;
    let file = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        // enclosed_name 防止 zip slip
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut f = std::fs::File::create(&out)?;
        std::io::copy(&mut entry, &mut f)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&out, std::fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}
