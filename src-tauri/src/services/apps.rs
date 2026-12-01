//! 应用管理：列表 / 安装 / 卸载 / 导出 / 启动 / 停止 / 冻结。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::adb::{sh_quote, AdbClient};
use crate::error::{with_timeout, AppError, AppResult};

/// 应用的入口页面：launcher 为留空时自动使用的桌面入口（没有则为 None，必须指定 Activity）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityList {
    pub launcher: Option<String>,
    pub activities: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub package: String,
    pub apk_path: String,
    pub system: bool,
    /// 已冻结（pm disable-user），应用不可启动、图标隐藏，数据保留
    pub disabled: bool,
}

/// 冻结后会导致系统界面、设置、安装器或 adb 本身不可用的核心包，拒绝冻结
const FREEZE_PROTECTED: &[&str] = &[
    "android",
    "com.android.systemui",
    "com.android.settings",
    "com.android.shell",
    "com.android.phone",
    "com.android.providers.settings",
    "com.android.packageinstaller",
    "com.google.android.packageinstaller",
    "com.android.permissioncontroller",
    "com.google.android.permissioncontroller",
];

pub struct AppService {
    adb: Arc<AdbClient>,
}

impl AppService {
    pub fn new(adb: Arc<AdbClient>) -> Self {
        Self { adb }
    }

    pub async fn list(&self, serial: &str, include_system: bool) -> AppResult<Vec<AppInfo>> {
        let third = self.adb.shell(serial, "pm list packages -f -3").await?;
        let mut apps: Vec<AppInfo> = parse_pm_list(&third, false);
        if include_system {
            let sys = self.adb.shell(serial, "pm list packages -f -s").await?;
            apps.extend(parse_pm_list(&sys, true));
        }
        let disabled = self.adb.shell(serial, "pm list packages -d").await?;
        let disabled: std::collections::HashSet<&str> =
            disabled.lines().filter_map(|l| l.trim().strip_prefix("package:")).collect();
        for a in &mut apps {
            a.disabled = disabled.contains(a.package.as_str());
        }
        apps.sort_by(|a, b| a.package.cmp(&b.package));
        Ok(apps)
    }

    pub async fn uninstall(&self, serial: &str, package: &str) -> AppResult<String> {
        let out = self.adb.shell(serial, &format!("pm uninstall {}", sh_quote(package))).await?;
        if out.contains("Success") {
            Ok(out.trim().to_string())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    /// 推送到 /data/local/tmp 后 `pm install -r -g`，完成后清理临时文件。
    pub async fn install(&self, serial: &str, apk: &Path) -> AppResult<String> {
        let remote = format!("/data/local/tmp/mdroids_{}.apk", rand::random::<u32>());
        let mut file = tokio::fs::File::open(apk).await?;
        let mut sync = self.adb.sync(serial).await?;
        sync.push(&mut file, &remote, 0o644, chrono::Utc::now().timestamp() as u32).await?;
        sync.quit().await;
        let res =
            with_timeout(300, "pm install", self.adb.shell(serial, &format!("pm install -r -g {}", sh_quote(&remote))))
                .await;
        let _ = self.adb.shell(serial, &format!("rm -f {}", sh_quote(&remote))).await;
        let out = res?;
        if out.contains("Success") {
            Ok("安装成功".into())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    /// 导出 APK；split APK 会导出整个目录。返回本地文件列表。
    pub async fn export(&self, serial: &str, package: &str, dest_dir: &Path) -> AppResult<Vec<String>> {
        let out = self.adb.shell(serial, &format!("pm path {}", sh_quote(package))).await?;
        let paths: Vec<&str> = out.lines().filter_map(|l| l.trim().strip_prefix("package:")).collect();
        if paths.is_empty() {
            return Err(AppError::msg(format!("未找到 {package} 的安装包")));
        }
        let target_dir: PathBuf = if paths.len() == 1 { dest_dir.to_path_buf() } else { dest_dir.join(package) };
        tokio::fs::create_dir_all(&target_dir).await?;
        let mut sync = self.adb.sync(serial).await?;
        let mut saved = Vec::new();
        for p in &paths {
            let name = if paths.len() == 1 {
                format!("{package}.apk")
            } else {
                p.rsplit('/').next().unwrap_or("split.apk").to_string()
            };
            let local = target_dir.join(name);
            let mut f = tokio::fs::File::create(&local).await?;
            sync.pull(p, &mut f, |_| {}).await?;
            saved.push(local.display().to_string());
        }
        sync.quit().await;
        Ok(saved)
    }

    /// 启动应用。指定 activity 时直接 `am start -n`；否则依次尝试：
    /// 手机桌面入口（LAUNCHER）→ 电视桌面入口（LEANBACK_LAUNCHER）→ monkey。
    /// 原先只用 monkey + LAUNCHER，电视应用、没有桌面图标的系统应用都会启动失败。
    pub async fn launch(&self, serial: &str, package: &str, activity: Option<&str>) -> AppResult<String> {
        if let Some(a) = activity.map(str::trim).filter(|a| !a.is_empty()) {
            return self.start_component(serial, &component_of(package, a)).await;
        }
        for category in ["android.intent.category.LAUNCHER", "android.intent.category.LEANBACK_LAUNCHER"] {
            let out = self
                .adb
                .shell(
                    serial,
                    &format!(
                        "cmd package resolve-activity --brief -a android.intent.action.MAIN -c {category} {} 2>&1",
                        sh_quote(package)
                    ),
                )
                .await?;
            if let Some(comp) = parse_components(&out, package).into_iter().next() {
                return self.start_component(serial, &comp).await;
            }
        }
        // 旧系统可能没有 `cmd package resolve-activity`，回退 monkey
        let out = self
            .adb
            .shell(serial, &format!("monkey -p {} -c android.intent.category.LAUNCHER 1 2>&1", sh_quote(package)))
            .await?;
        if out.contains("No activities found") || out.contains("monkey aborted") {
            Err(AppError::Adb(format!("{package} 没有桌面启动入口，请在任务中指定要启动的 Activity")))
        } else {
            Ok("已启动".into())
        }
    }

    async fn start_component(&self, serial: &str, component: &str) -> AppResult<String> {
        let out = self.adb.shell(serial, &format!("am start -n {} 2>&1", sh_quote(component))).await?;
        if out.contains("Error") || out.contains("Exception") {
            Err(AppError::Adb(format!("启动 {component} 失败: {}", out.trim())))
        } else {
            Ok(format!("已启动 {component}"))
        }
    }

    /// 应用中响应 MAIN 的 Activity（可作为入口启动的页面），与自动启动使用的桌面入口
    pub async fn activities(&self, serial: &str, package: &str) -> AppResult<ActivityList> {
        let q = sh_quote(package);
        let resolve = |cat: &str| {
            format!("cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.{cat} {q} 2>&1")
        };
        // 分隔符区分三段输出：桌面入口 / 电视桌面入口 / 全部 MAIN 页面
        let out = self
            .adb
            .shell(
                serial,
                &format!(
                    "{}; echo @@; {}; echo @@; cmd package query-activities --brief -a android.intent.action.MAIN {q} 2>&1",
                    resolve("LAUNCHER"),
                    resolve("LEANBACK_LAUNCHER")
                ),
            )
            .await?;
        let parts: Vec<&str> = out.split("@@").collect();
        let launcher = parts
            .iter()
            .take(2)
            .find_map(|p| parse_components(p, package).into_iter().next());
        let mut activities: Vec<String> = launcher.iter().cloned().collect();
        activities.extend(parse_components(parts.last().copied().unwrap_or(""), package));
        let mut seen = std::collections::HashSet::new();
        activities.retain(|c| seen.insert(c.clone()));
        Ok(ActivityList { launcher, activities })
    }

    /// 冻结：`pm disable-user` 以 shell 权限即可对系统应用生效，可随时解冻恢复
    pub async fn freeze(&self, serial: &str, package: &str) -> AppResult<String> {
        if FREEZE_PROTECTED.contains(&package) {
            return Err(AppError::msg(format!("{package} 是系统核心组件，冻结会导致设备或 adb 不可用，已拒绝")));
        }
        let out = self.adb.shell(serial, &format!("pm disable-user {} 2>&1", sh_quote(package))).await?;
        if out.contains("new state: disabled") {
            Ok("已冻结".into())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    pub async fn unfreeze(&self, serial: &str, package: &str) -> AppResult<String> {
        let out = self.adb.shell(serial, &format!("pm enable {} 2>&1", sh_quote(package))).await?;
        if out.contains("new state: enabled") {
            Ok("已解冻".into())
        } else {
            Err(AppError::Adb(out.trim().to_string()))
        }
    }

    pub async fn stop(&self, serial: &str, package: &str) -> AppResult<String> {
        self.adb.shell(serial, &format!("am force-stop {}", sh_quote(package))).await?;
        Ok("已停止".into())
    }
}

/// `包名/类名` 组件名：完整类名、`.短名`、或已是组件形式都可
fn component_of(package: &str, activity: &str) -> String {
    if activity.contains('/') {
        activity.to_string()
    } else {
        format!("{package}/{activity}")
    }
}

/// 从 resolve-activity / query-activities 的 --brief 输出中取出属于该包的组件名
fn parse_components(text: &str, package: &str) -> Vec<String> {
    let prefix = format!("{package}/");
    text.lines().map(str::trim).filter(|l| l.starts_with(&prefix) && !l.contains(' ')).map(String::from).collect()
}

/// 解析 `package:/data/app/xx/base.apk=com.example`
fn parse_pm_list(text: &str, system: bool) -> Vec<AppInfo> {
    text.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("package:")?;
            let idx = rest.rfind('=')?;
            Some(AppInfo {
                package: rest[idx + 1..].to_string(),
                apk_path: rest[..idx].to_string(),
                system,
                disabled: false,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components() {
        assert_eq!(component_of("com.a", ".Main"), "com.a/.Main");
        assert_eq!(component_of("com.a", "com.a.ui.Main"), "com.a/com.a.ui.Main");
        assert_eq!(component_of("com.a", "com.b/.X"), "com.b/.X");
        let out = "priority=0 preferredOrder=0 match=0x108000\ncom.a/.MainSettings\nNo activity found\n  com.a/.net.Wifi\ncom.b/.Other\n";
        assert_eq!(parse_components(out, "com.a"), vec!["com.a/.MainSettings", "com.a/.net.Wifi"]);
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;

    /// 真机验证：MDROIDS_TEST_SERIAL=<serial> cargo test --lib real_device_launch -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn real_device_launch() {
        let serial = std::env::var("MDROIDS_TEST_SERIAL").expect("MDROIDS_TEST_SERIAL");
        let svc = AppService::new(Arc::new(AdbClient::default()));
        let pkg = std::env::var("MDROIDS_TEST_PKG").unwrap_or_else(|_| "com.android.tv.settings".into());
        let acts = svc.activities(&serial, &pkg).await.unwrap();
        println!("launcher = {:?}", acts.launcher);
        let acts = acts.activities;
        println!("activities({pkg}) = {} 个，前 3 个: {:?}", acts.len(), &acts[..acts.len().min(3)]);
        println!("auto launch: {:?}", svc.launch(&serial, &pkg, None).await);
        if let Some(a) = acts.iter().find(|a| a.ends_with(".MainSettings")) {
            println!("explicit launch {a}: {:?}", svc.launch(&serial, &pkg, Some(a)).await);
        }
        println!("bad activity: {:?}", svc.launch(&serial, &pkg, Some(".NoSuchActivity")).await);
    }
}
