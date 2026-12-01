//! 执行器：定时任务与「批量操作」共用。
//! - 批量操作：对一组设备并发执行同一个行为（`run_batch`）；
//! - 编排任务：设备之间并发，单台设备内按步骤顺序串行执行（`run_steps_batch`）。
//!
//! 重启类步骤之后设备的 adb serial 可能变化（如 mDNS 自动连接的 WiFi 设备），
//! 因此串行流程以 uid（ro.serialno）跟踪设备，每次需要时重新解析当前 serial。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::apps::AppService;
use super::devices::DeviceService;
use super::screenshot::ScreenshotService;
use crate::adb::{sh_quote, AdbClient};
use crate::domain::{delay_range, BatchResult, DeviceRunResult, StepProgress, StepResult, TaskAction, TaskStep};
use crate::error::{with_timeout, AppError, AppResult};

/// 批量执行时同时操作的设备数上限，避免压垮 adb server
const BATCH_CONCURRENCY: usize = 16;
/// 「执行 shell」步骤超时（秒）
const SHELL_TIMEOUT_SECS: u64 = 120;
/// input / getprop 等轻量命令超时（秒）
const LIGHT_CMD_TIMEOUT_SECS: u64 = 15;
/// 等待开机：轮询间隔
const BOOT_POLL_INTERVAL: Duration = Duration::from_secs(2);
/// 重启前读不到 boot_id 时的兜底：发出重启后至少等待这么久才开始判定，避开「旧系统仍在响应」窗口
const REBOOT_GRACE: Duration = Duration::from_secs(15);
/// 单步输出保存长度上限（字节）
const STEP_OUTPUT_MAX: usize = 500;

/// 进度回调：每完成一个步骤调用一次（由调度器转成 `tasks:progress` 事件）
pub type ProgressFn = Arc<dyn Fn(StepProgress) + Send + Sync>;

/// 单台设备在一次流程中的执行游标：当前 serial 可能因重启而变化
struct DeviceCursor {
    uid: Option<String>,
    serial: String,
    /// 本次流程中发出过、尚未被「等待开机完成」确认的重启
    pending_reboot: Option<PendingReboot>,
}

/// 记录重启发出时的状态，用于区分「旧系统尚未关闭」与「新系统已启动」
struct PendingReboot {
    /// 重启前的 /proc/sys/kernel/random/boot_id；新系统启动后必然变化
    boot_id: Option<String>,
    at: Instant,
}

pub struct Executor {
    adb: Arc<AdbClient>,
    apps: Arc<AppService>,
    devices: Arc<DeviceService>,
    screenshots: Arc<ScreenshotService>,
}

impl Executor {
    pub fn new(
        adb: Arc<AdbClient>,
        apps: Arc<AppService>,
        devices: Arc<DeviceService>,
        screenshots: Arc<ScreenshotService>,
    ) -> Self {
        Self { adb, apps, devices, screenshots }
    }

    /// 对单台设备执行单个行为（批量操作入口）。
    /// 串行流程之外调用「等待开机完成」时，仅按当前状态判定，不涉及重启前后对比。
    pub async fn run_one(&self, serial: &str, action: &TaskAction) -> AppResult<String> {
        let mut cur = DeviceCursor { uid: self.devices.uid_of(serial).await, serial: serial.to_string(), pending_reboot: None };
        self.exec_action(&mut cur, action).await
        /* 单行为模型的实现（新行为与重启跟踪并入 exec_action）：
        match action {
            TaskAction::LaunchApp { package, activity } => self.apps.launch(serial, package, activity.as_deref()).await,
            TaskAction::StopApp { package } => self.apps.stop(serial, package).await,
            TaskAction::Shell { command } => with_timeout(120, "shell", self.adb.shell(serial, command)).await,
            TaskAction::InstallApk { path } => self.apps.install(serial, &PathBuf::from(path)).await,
            TaskAction::Reboot => {
                self.adb.reboot(serial).await?;
                Ok("已发送重启".into())
            }
            TaskAction::Shutdown => {
                // shell 用户下 svc 可用；部分 ROM 需要 reboot -p
                let _ = self.adb.shell(serial, "svc power shutdown || reboot -p").await;
                Ok("已发送关机".into())
            }
        }
        */
    }

    /// 执行一个行为；会更新游标（重启记录、重启后的新 serial）
    async fn exec_action(&self, cur: &mut DeviceCursor, action: &TaskAction) -> AppResult<String> {
        let serial = cur.serial.clone();
        match action {
            TaskAction::LaunchApp { package, activity } => self.apps.launch(&serial, package, activity.as_deref()).await,
            TaskAction::StopApp { package } => self.apps.stop(&serial, package).await,
            TaskAction::Shell { command } => with_timeout(SHELL_TIMEOUT_SECS, "shell", self.adb.shell(&serial, command)).await,
            TaskAction::InstallApk { path } => self.apps.install(&serial, &PathBuf::from(path)).await,
            TaskAction::Reboot => {
                // 先记录 boot_id，供后续「等待开机完成」判断新系统是否已启动
                let boot_id = self.read_boot_id(&serial).await;
                self.adb.reboot(&serial).await?;
                cur.pending_reboot = Some(PendingReboot { boot_id, at: Instant::now() });
                Ok("已发送重启".into())
            }
            TaskAction::Shutdown => {
                // shell 用户下 svc 可用；部分 ROM 需要 reboot -p
                let _ = self.adb.shell(&serial, "svc power shutdown || reboot -p").await;
                Ok("已发送关机".into())
            }
            TaskAction::Delay { min_secs, max_secs } => {
                let secs = random_delay(*min_secs, *max_secs);
                tokio::time::sleep(Duration::from_secs_f64(secs)).await;
                Ok(format!("已等待 {secs:.1} 秒"))
            }
            // 固定延迟：
            // TaskAction::Delay { secs } => {
            //     tokio::time::sleep(Duration::from_secs_f64(secs.max(0.0))).await;
            //     Ok(format!("已等待 {secs} 秒"))
            // }
            TaskAction::Tap { x, y } => self.input(&serial, &format!("input tap {x} {y}")).await,
            TaskAction::Swipe { x1, y1, x2, y2, duration_ms } => {
                self.input(&serial, &format!("input swipe {x1} {y1} {x2} {y2} {duration_ms}")).await
            }
            TaskAction::Key { key } => self.input(&serial, &format!("input keyevent {}", key.keycode())).await,
            TaskAction::InputText { text } => self.input(&serial, &format!("input text {}", escape_input_text(text))).await,
            TaskAction::WaitBoot { timeout_secs, require_launcher } => {
                self.wait_boot(cur, Duration::from_secs(u64::from(*timeout_secs)), *require_launcher).await
            }
            TaskAction::Screenshot => self.screenshots.save_full(&serial).await.map(|p| format!("已保存 {p}")),
        }
    }

    /// 执行 `input` 类命令：成功时无输出，出错时 input 会打印异常/用法，据此判定失败
    async fn input(&self, serial: &str, cmd: &str) -> AppResult<String> {
        let out = with_timeout(LIGHT_CMD_TIMEOUT_SECS, "input", self.adb.shell(serial, cmd)).await?;
        let t = out.trim();
        if t.contains("Exception") || t.starts_with("Error") || t.starts_with("Usage") {
            return Err(AppError::msg(truncate(t, STEP_OUTPUT_MAX)));
        }
        Ok(if t.is_empty() { "完成".into() } else { t.to_string() })
    }

    /// 读取内核 boot_id；读不到（权限、旧内核）时返回 None，由时间兜底
    async fn read_boot_id(&self, serial: &str) -> Option<String> {
        let out = with_timeout(LIGHT_CMD_TIMEOUT_SECS, "boot_id", self.adb.shell(serial, "cat /proc/sys/kernel/random/boot_id"))
            .await
            .ok()?;
        let id = out.trim();
        (id.len() >= 32 && !id.contains(' ')).then(|| id.to_string())
    }

    /// 等待开机完成：直到超时，每轮重新解析 serial 并判定就绪条件。
    /// 「adb 能连上」不代表就绪：要求系统属性、开机动画、PackageManager（及可选的桌面）全部满足。
    async fn wait_boot(&self, cur: &mut DeviceCursor, timeout: Duration, require_launcher: bool) -> AppResult<String> {
        let started = Instant::now();
        loop {
            // 本轮未就绪的原因；超时时作为错误信息返回
            let last_state = match self.resolve_serial(cur).await {
                Some(serial) => {
                    cur.serial = serial.clone();
                    match self.probe_boot(&serial, cur.pending_reboot.as_ref(), require_launcher).await {
                        Ok(()) => {
                            cur.pending_reboot = None;
                            return Ok(format!("已就绪（{:.1}s，serial {serial}）", started.elapsed().as_secs_f64()));
                        }
                        Err(reason) => reason,
                    }
                }
                None => "设备未连接".to_string(),
            };
            if started.elapsed() + BOOT_POLL_INTERVAL > timeout {
                return Err(AppError::msg(format!("等待开机超时（{}s）：{last_state}", timeout.as_secs())));
            }
            tokio::time::sleep(BOOT_POLL_INTERVAL).await;
        }
    }

    /// 当前可用的 serial：有 uid 时按 uid 解析（兼容重启后 serial 变化），否则要求原 serial 在线
    async fn resolve_serial(&self, cur: &DeviceCursor) -> Option<String> {
        match &cur.uid {
            Some(uid) => self.devices.serials_for_uids(std::slice::from_ref(uid)).await.into_iter().next(),
            None => self.devices.connected_serials().await.into_iter().find(|s| s == &cur.serial),
        }
    }

    /// 单次就绪判定；未就绪时返回原因（作为超时信息展示）
    async fn probe_boot(&self, serial: &str, pending: Option<&PendingReboot>, require_launcher: bool) -> Result<(), String> {
        // 一次 shell 读出全部属性，减少往返；空属性输出为空串
        let cmd = r#"echo "$(getprop sys.boot_completed)|$(getprop dev.bootcomplete)|$(getprop init.svc.bootanim)|$(cat /proc/sys/kernel/random/boot_id 2>/dev/null)""#;
        let out = with_timeout(LIGHT_CMD_TIMEOUT_SECS, "getprop", self.adb.shell(serial, cmd))
            .await
            .map_err(|e| format!("读取属性失败：{e}"))?;
        let props = BootProps::parse(&out);
        props.evaluate(pending.map(|p| p.boot_id.as_deref()))?;
        if let Some(p) = pending {
            if p.boot_id.is_none() && p.at.elapsed() < REBOOT_GRACE {
                return Err("等待重启生效".into());
            }
        }
        // PackageManager 可用：应用启动类步骤的前提
        let pm = with_timeout(LIGHT_CMD_TIMEOUT_SECS, "pm", self.adb.shell(serial, "pm path android"))
            .await
            .map_err(|e| format!("PackageManager 未就绪：{e}"))?;
        if !pm.contains("package:") {
            return Err("PackageManager 未就绪".into());
        }
        if require_launcher {
            let home = with_timeout(
                LIGHT_CMD_TIMEOUT_SECS,
                "resolve home",
                self.adb.shell(serial, "cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.HOME"),
            )
            .await
            .map_err(|e| format!("无法识别桌面：{e}"))?;
            let home_pkg = parse_home_package(&home).ok_or("无法识别桌面应用")?;
            let focus = with_timeout(
                LIGHT_CMD_TIMEOUT_SECS,
                "dumpsys window",
                self.adb.shell(serial, "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp'"),
            )
            .await
            .map_err(|e| format!("读取前台窗口失败：{e}"))?;
            if !focus.contains(&format!("{home_pkg}/")) {
                return Err(format!("桌面 {home_pkg} 尚未处于前台"));
            }
        }
        Ok(())
    }

    /// 在单台设备上按顺序执行步骤，返回逐步结果。
    /// 每台设备的流程彼此独立：延迟等随机值都在本设备的步骤执行时各自取值。
    /// `limiter` 为批量执行的并发名额：只在执行操作类步骤时占用，等待类步骤（延迟、等待开机）期间释放。
    pub async fn run_steps(
        &self,
        task_id: i64,
        serial: &str,
        steps: &[TaskStep],
        progress: Option<&ProgressFn>,
        limiter: Option<&Semaphore>,
    ) -> DeviceRunResult {
        let begin = Instant::now();
        let uid = self.devices.uid_of(serial).await;
        let label = self.devices.label_of(serial).await;
        let mut cur = DeviceCursor { uid: uid.clone(), serial: serial.to_string(), pending_reboot: None };
        let mut results = Vec::with_capacity(steps.len());
        let mut failed_step = None;
        // 已因失败终止：其余步骤标记为跳过
        let mut aborted = false;
        for (index, step) in steps.iter().enumerate() {
            let base = StepResult {
                index,
                action_type: step.action.type_name().to_string(),
                summary: step.action.summary(),
                ok: false,
                skipped: false,
                output: String::new(),
                duration_ms: 0,
            };
            if aborted {
                results.push(StepResult { skipped: true, ..base });
                continue;
            }
            let t0 = Instant::now();
            // 名额只覆盖本步骤；Semaphore 不会被关闭，acquire 失败时按不限流继续
            let _permit = match limiter {
                Some(sem) if !step.action.is_waiting() => sem.acquire().await.ok(),
                _ => None,
            };
            let r = self.exec_action(&mut cur, &step.action).await;
            drop(_permit);
            let duration_ms = t0.elapsed().as_millis() as u64;
            let (ok, output) = match r {
                Ok(o) => (true, truncate(o.trim(), STEP_OUTPUT_MAX)),
                Err(e) => (false, truncate(&e.to_string(), STEP_OUTPUT_MAX)),
            };
            if !ok {
                failed_step.get_or_insert(index);
                aborted = !step.continue_on_error;
            }
            if let Some(p) = progress {
                p(StepProgress { task_id, serial: serial.to_string(), index, total: steps.len(), ok });
            }
            results.push(StepResult { ok, output, duration_ms, ..base });
        }
        DeviceRunResult {
            serial: serial.to_string(),
            uid,
            label,
            ok: failed_step.is_none(),
            failed_step,
            duration_ms: begin.elapsed().as_millis() as u64,
            steps: results,
        }
    }

    /// 多台设备并发执行同一串步骤；结果按设备名排序
    pub async fn run_steps_batch(
        self: &Arc<Self>,
        task_id: i64,
        serials: Vec<String>,
        steps: Vec<TaskStep>,
        progress: Option<ProgressFn>,
    ) -> Vec<DeviceRunResult> {
        let sem = Arc::new(Semaphore::new(BATCH_CONCURRENCY));
        let steps = Arc::new(steps);
        let mut set = JoinSet::new();
        for serial in serials {
            let me = self.clone();
            let sem = sem.clone();
            let steps = steps.clone();
            let progress = progress.clone();
            set.spawn(async move {
                me.run_steps(task_id, &serial, &steps, progress.as_ref(), Some(&sem)).await
            });
            // 历史实现：整台设备的流程（含延迟、等待开机）全程占用名额，
            // 超过 16 台时后面的设备要等前面设备整个流程结束才开始，延迟被串行叠加：
            // set.spawn(async move {
            //     let _p = sem.acquire_owned().await;
            //     me.run_steps(task_id, &serial, &steps, progress.as_ref()).await
            // });
        }
        let mut out = Vec::new();
        while let Some(r) = set.join_next().await {
            match r {
                Ok(r) => out.push(r),
                Err(e) => tracing::warn!("设备流程异常退出: {e}"),
            }
        }
        out.sort_by(|a, b| a.label.cmp(&b.label));
        out
    }

    pub async fn run_batch(self: &Arc<Self>, serials: Vec<String>, action: TaskAction) -> Vec<BatchResult> {
        let sem = Arc::new(Semaphore::new(BATCH_CONCURRENCY));
        let action = Arc::new(action);
        let mut set = JoinSet::new();
        for serial in serials {
            let me = self.clone();
            let sem = sem.clone();
            let action = action.clone();
            set.spawn(async move {
                let _p = sem.acquire_owned().await;
                match me.run_one(&serial, &action).await {
                    Ok(output) => BatchResult { serial, ok: true, output: truncate(&output, 2000) },
                    Err(e) => BatchResult { serial, ok: false, output: e.to_string() },
                }
            });
        }
        let mut out = Vec::new();
        while let Some(r) = set.join_next().await {
            if let Ok(r) = r {
                out.push(r);
            }
        }
        out.sort_by(|a, b| a.serial.cmp(&b.serial));
        out
    }
}

/// 开机判定所需的系统属性快照
#[derive(Debug, PartialEq)]
struct BootProps {
    boot_completed: String,
    dev_bootcomplete: String,
    bootanim: String,
    boot_id: String,
}

impl BootProps {
    /// 解析 `a|b|c|d` 形式的单行输出；缺失字段视为空
    fn parse(out: &str) -> Self {
        let line = out.lines().map(str::trim).find(|l| l.contains('|')).unwrap_or("");
        let mut it = line.split('|').map(|s| s.trim().to_string());
        Self {
            boot_completed: it.next().unwrap_or_default(),
            dev_bootcomplete: it.next().unwrap_or_default(),
            bootanim: it.next().unwrap_or_default(),
            boot_id: it.next().unwrap_or_default(),
        }
    }

    /// 判定是否开机完成。`pending_boot_id`：
    /// - None：本次流程中没有待确认的重启；
    /// - Some(Some(id))：重启前的 boot_id，当前值必须已变化；
    /// - Some(None)：重启前读不到 boot_id，由调用方按时间兜底。
    /// 厂商 ROM 可能不提供 dev.bootcomplete / init.svc.bootanim，属性为空时跳过该项。
    fn evaluate(&self, pending_boot_id: Option<Option<&str>>) -> Result<(), String> {
        if let Some(Some(old)) = pending_boot_id {
            if !self.boot_id.is_empty() && self.boot_id == old {
                return Err("重启尚未生效（boot_id 未变化）".into());
            }
        }
        if self.boot_completed != "1" {
            return Err(format!("sys.boot_completed={}", or_empty(&self.boot_completed)));
        }
        if !self.dev_bootcomplete.is_empty() && self.dev_bootcomplete != "1" {
            return Err(format!("dev.bootcomplete={}", self.dev_bootcomplete));
        }
        if !self.bootanim.is_empty() && self.bootanim != "stopped" {
            return Err(format!("init.svc.bootanim={}", self.bootanim));
        }
        Ok(())
    }
}

fn or_empty(s: &str) -> &str {
    if s.is_empty() {
        "(空)"
    } else {
        s
    }
}

/// 从 `cmd package resolve-activity --brief` 输出取桌面包名（最后一行 `包名/类名`）。
/// 存在多个桌面且未设默认时系统返回 ResolverActivity，此时取不到确定的桌面
fn parse_home_package(out: &str) -> Option<String> {
    let comp = out.lines().map(str::trim).rev().find(|l| l.contains('/'))?;
    let pkg = comp.split('/').next()?.trim();
    (!pkg.is_empty() && !comp.contains("ResolverActivity")).then(|| pkg.to_string())
}

/// 在延迟区间内均匀随机取值（秒）；区间退化为单点时返回固定值。
/// 随机数在 await 之前生成完毕，ThreadRng 不跨 await 持有（非 Send）
fn random_delay(min_secs: f64, max_secs: Option<f64>) -> f64 {
    use rand::Rng;
    let (lo, hi) = delay_range(min_secs.max(0.0), max_secs);
    if hi > lo {
        rand::thread_rng().gen_range(lo..=hi)
    } else {
        lo
    }
}

/// `input text` 参数转义：空格须写成 `%s`，其余交给单引号转义防注入
fn escape_input_text(text: &str) -> String {
    sh_quote(&text.replace(' ', "%s"))
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_props_parse_and_evaluate() {
        let p = BootProps::parse("1|1|stopped|abc-123\n");
        assert_eq!(p.boot_completed, "1");
        assert!(p.evaluate(None).is_ok());
        // 重启尚未生效：boot_id 与重启前相同
        assert!(p.evaluate(Some(Some("abc-123"))).is_err());
        assert!(p.evaluate(Some(Some("old-id"))).is_ok());
        // 开机动画仍在播放
        assert!(BootProps::parse("1|1|running|x").evaluate(None).is_err());
        // 厂商 ROM 缺少可选属性时跳过
        assert!(BootProps::parse("1|||").evaluate(None).is_ok());
        // 尚未完成
        assert!(BootProps::parse("|||").evaluate(None).unwrap_err().contains("(空)"));
    }

    #[test]
    fn home_package_parse() {
        let out = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\ncom.android.launcher3/.uioverrides.QuickstepLauncher\n";
        assert_eq!(parse_home_package(out).as_deref(), Some("com.android.launcher3"));
        assert_eq!(parse_home_package("android/com.android.internal.app.ResolverActivity"), None);
        assert_eq!(parse_home_package("No activity found"), None);
    }

    #[test]
    fn random_delay_in_range() {
        for _ in 0..200 {
            let v = random_delay(1.5, Some(3.0));
            assert!((1.5..=3.0).contains(&v));
        }
        assert_eq!(random_delay(2.0, None), 2.0, "缺省 max 为固定延迟");
        // 每次调用独立取值：组内多台设备各自执行延迟步骤时得到不同的随机数
        let samples: std::collections::HashSet<u64> = (0..20).map(|_| random_delay(30.0, Some(60.0)).to_bits()).collect();
        assert!(samples.len() > 1, "多台设备的随机延迟不应相同");
        assert_eq!(random_delay(2.0, Some(1.0)), 2.0, "max 小于 min 时按 min");
    }

    #[test]
    fn input_text_escape() {
        assert_eq!(escape_input_text("a b"), "'a%sb'");
        assert_eq!(escape_input_text("it's"), r"'it'\''s'");
    }
}
