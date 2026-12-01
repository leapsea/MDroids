//! 领域模型与仓储接口。服务层只依赖这里的 trait（DIP），具体实现在 storage。

use serde::{Deserialize, Serialize};

use crate::error::AppResult;

/// 已知设备（持久化）。以硬件序列号 ro.serialno 作为 uid，
/// 这样同一台手机经 USB 或 WiFi 连接都能对应到同一条备注。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownDevice {
    pub uid: String,
    pub alias: String,
    pub note: String,
    pub model: String,
    pub brand: String,
    pub last_serial: String,
    pub last_seen: i64,
}

/// 推送给前端的设备视图：在线设备 + 离线的已知设备。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    /// 列表主键：在线设备为 adb serial，离线已知设备为 "uid:<uid>"
    pub key: String,
    pub serial: Option<String>,
    /// 界面展示用地址：adb 经 mDNS 自动连接的设备 serial 为服务名（adb-xxx._adb-tls-connect._tcp），
    /// 这里换成解析出的 ip:port；其他情况与 serial 相同。操作设备仍须使用 serial
    pub address: Option<String>,
    pub uid: Option<String>,
    /// device / unauthorized / offline / disconnected(离线已知设备) 等
    pub state: String,
    /// usb / tcp / emulator
    pub transport: String,
    pub model: String,
    pub brand: String,
    pub android_version: String,
    pub sdk: String,
    pub alias: String,
    pub note: String,
    pub last_seen: Option<i64>,
}

/// 任务行为（快捷指令中的一个「动作」）。
/// 既用于编排任务中的单个步骤，也用于「批量操作」对多台设备立即执行单个行为。
/// JSON 以 `type` 字段区分变体，前端 `TaskAction` 联合类型与之一一对应。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TaskAction {
    /// 打开 App
    LaunchApp {
        package: String,
        /// 入口 Activity（完整类名、`.短名` 或 `包名/类名`）；为空时自动识别启动入口
        #[serde(default, skip_serializing_if = "Option::is_none")]
        activity: Option<String>,
    },
    /// 关闭 App（am force-stop）
    StopApp { package: String },
    /// 执行任意 shell 命令
    Shell { command: String },
    /// 从本机路径安装 APK
    InstallApk { path: String },
    /// 重启设备；之后通常接「等待开机完成」
    Reboot,
    /// 关机；之后的步骤将因设备离线而失败
    Shutdown,
    /// 延迟：在 [min_secs, max_secs] 区间内随机取值（可为小数），模拟人工操作节奏。
    /// 兼容旧数据：旧格式 `{ "secs": n }` 经 alias 读为 min_secs，max_secs 缺省时等于 min_secs（固定延迟）。
    #[serde(rename_all = "camelCase")]
    Delay {
        #[serde(alias = "secs")]
        min_secs: f64,
        #[serde(default)]
        max_secs: Option<f64>,
    },
    // 固定延迟（已由上方区间随机延迟取代）：
    // #[serde(rename_all = "camelCase")]
    // Delay { secs: f64 },
    /// 点击屏幕坐标（设备当前方向下的物理像素，与 screencap 一致）
    Tap { x: i32, y: i32 },
    /// 滑动；起止点相同且时长较长时等同于长按
    #[serde(rename_all = "camelCase")]
    Swipe { x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: u32 },
    /// 按键
    Key { key: KeyCode },
    /// 输入文本（adb input text，仅支持 ASCII）
    InputText { text: String },
    /// 等待开机完成：综合多项系统属性判定，而不是「adb 能连上」
    #[serde(rename_all = "camelCase")]
    WaitBoot {
        /// 超时秒数
        timeout_secs: u32,
        /// 是否额外要求桌面（HOME Activity）已处于前台
        #[serde(default)]
        require_launcher: bool,
    },
    /// 截取原图保存到本机 `<图片目录>/MDroids/`
    Screenshot,
}

/// 「按键」行为支持的按键，映射到 Android KEYCODE
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KeyCode {
    Back,
    Home,
    Power,
    VolumeUp,
    VolumeDown,
    Menu,
    AppSwitch,
    Enter,
    /// 唤醒屏幕（已亮屏时无副作用，适合放在点击前）
    Wakeup,
}

impl KeyCode {
    /// `input keyevent` 使用的按键名
    pub fn keycode(self) -> &'static str {
        match self {
            KeyCode::Back => "KEYCODE_BACK",
            KeyCode::Home => "KEYCODE_HOME",
            KeyCode::Power => "KEYCODE_POWER",
            KeyCode::VolumeUp => "KEYCODE_VOLUME_UP",
            KeyCode::VolumeDown => "KEYCODE_VOLUME_DOWN",
            KeyCode::Menu => "KEYCODE_MENU",
            KeyCode::AppSwitch => "KEYCODE_APP_SWITCH",
            KeyCode::Enter => "KEYCODE_ENTER",
            KeyCode::Wakeup => "KEYCODE_WAKEUP",
        }
    }
}

/// 「延迟」允许的最长秒数（24 小时）
pub const MAX_DELAY_SECS: f64 = 86_400.0;
/// 「等待开机完成」允许的最长超时（1 小时）
pub const MAX_BOOT_TIMEOUT_SECS: u32 = 3_600;
/// 单个任务最多步骤数，防止误操作生成超长流程
pub const MAX_TASK_STEPS: usize = 200;

impl TaskAction {
    /// 与 JSON `type` 字段一致的类型名
    pub fn type_name(&self) -> &'static str {
        match self {
            TaskAction::LaunchApp { .. } => "launchApp",
            TaskAction::StopApp { .. } => "stopApp",
            TaskAction::Shell { .. } => "shell",
            TaskAction::InstallApk { .. } => "installApk",
            TaskAction::Reboot => "reboot",
            TaskAction::Shutdown => "shutdown",
            TaskAction::Delay { .. } => "delay",
            TaskAction::Tap { .. } => "tap",
            TaskAction::Swipe { .. } => "swipe",
            TaskAction::Key { .. } => "key",
            TaskAction::InputText { .. } => "inputText",
            TaskAction::WaitBoot { .. } => "waitBoot",
            TaskAction::Screenshot => "screenshot",
        }
    }

    /// 是否为「等待型」步骤：执行期间几乎不占用 adb（延迟只是计时，等待开机只做轻量轮询）。
    /// 批量执行时这类步骤不占并发名额，避免一台设备的等待阻塞其他设备开始执行。
    pub fn is_waiting(&self) -> bool {
        matches!(self, TaskAction::Delay { .. } | TaskAction::WaitBoot { .. })
    }

    /// 执行记录中的行为描述快照（任务后续被修改也不影响历史记录的可读性）
    pub fn summary(&self) -> String {
        match self {
            TaskAction::LaunchApp { package, activity: Some(a) } => format!("打开 {package} ({a})"),
            TaskAction::LaunchApp { package, activity: None } => format!("打开 {package}"),
            TaskAction::StopApp { package } => format!("关闭 {package}"),
            TaskAction::Shell { command } => format!("shell: {command}"),
            TaskAction::InstallApk { path } => format!("安装 {}", path.rsplit(['/', '\\']).next().unwrap_or(path)),
            TaskAction::Reboot => "重启".into(),
            TaskAction::Shutdown => "关机".into(),
            TaskAction::Delay { min_secs, max_secs } => {
                let (lo, hi) = delay_range(*min_secs, *max_secs);
                if hi > lo {
                    format!("随机延迟 {lo}–{hi} 秒")
                } else {
                    format!("延迟 {lo} 秒")
                }
            }
            // TaskAction::Delay { secs } => format!("延迟 {secs} 秒"),
            TaskAction::Tap { x, y } => format!("点击 ({x}, {y})"),
            TaskAction::Swipe { x1, y1, x2, y2, duration_ms } => format!("滑动 ({x1}, {y1}) → ({x2}, {y2}) {duration_ms}ms"),
            TaskAction::Key { key } => format!("按键 {}", key.keycode()),
            TaskAction::InputText { text } => format!("输入「{text}」"),
            TaskAction::WaitBoot { timeout_secs, .. } => format!("等待开机完成（超时 {timeout_secs}s）"),
            TaskAction::Screenshot => "截图".into(),
        }
    }

    /// 保存任务前的参数校验；返回面向用户的中文错误
    pub fn validate(&self) -> Result<(), String> {
        match self {
            TaskAction::LaunchApp { package, .. } | TaskAction::StopApp { package } if package.trim().is_empty() => {
                Err("请填写包名".into())
            }
            TaskAction::Shell { command } if command.trim().is_empty() => Err("请填写 shell 命令".into()),
            TaskAction::InstallApk { path } if path.trim().is_empty() => Err("请选择 APK".into()),
            TaskAction::Delay { min_secs, max_secs } => {
                let ok = |v: f64| v.is_finite() && v > 0.0 && v <= MAX_DELAY_SECS;
                let max = max_secs.unwrap_or(*min_secs);
                if !ok(*min_secs) || !ok(max) {
                    Err(format!("延迟秒数须在 0–{MAX_DELAY_SECS} 之间"))
                } else if max < *min_secs {
                    Err("延迟的最大值不能小于最小值".into())
                } else {
                    Ok(())
                }
            }
            // TaskAction::Delay { secs } if !(secs.is_finite() && *secs > 0.0 && *secs <= MAX_DELAY_SECS) => {
            //     Err(format!("延迟秒数须在 0–{MAX_DELAY_SECS} 之间"))
            // }
            TaskAction::Tap { x, y } if *x < 0 || *y < 0 => Err("点击坐标不能为负数".into()),
            TaskAction::Swipe { x1, y1, x2, y2, .. } if [*x1, *y1, *x2, *y2].iter().any(|v| *v < 0) => {
                Err("滑动坐标不能为负数".into())
            }
            TaskAction::InputText { text } if text.is_empty() => Err("请填写要输入的文本".into()),
            // adb input text 只能可靠输入可打印 ASCII
            TaskAction::InputText { text } if !text.chars().all(|c| c.is_ascii_graphic() || c == ' ') => {
                Err("输入文本仅支持英文字母、数字、符号与空格".into())
            }
            TaskAction::WaitBoot { timeout_secs, .. } if *timeout_secs == 0 || *timeout_secs > MAX_BOOT_TIMEOUT_SECS => {
                Err(format!("等待开机超时须在 1–{MAX_BOOT_TIMEOUT_SECS} 秒之间"))
            }
            _ => Ok(()),
        }
    }
}

/// 延迟区间规整：max 缺省或小于 min 时视为固定延迟 min
pub fn delay_range(min_secs: f64, max_secs: Option<f64>) -> (f64, f64) {
    let max = max_secs.unwrap_or(min_secs);
    (min_secs, if max < min_secs { min_secs } else { max })
}

impl TaskAction {
    /// 读取存储后的规整：旧格式固定延迟补齐 max_secs，保证前端总能拿到完整区间
    pub fn normalize(&mut self) {
        if let TaskAction::Delay { min_secs, max_secs } = self {
            let (_, hi) = delay_range(*min_secs, *max_secs);
            *max_secs = Some(hi);
        }
    }
}

/// 编排任务中的一个步骤：行为 + 失败策略。步骤在同一台设备上按列表顺序串行执行。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskStep {
    /// 前端生成的稳定 id（列表渲染 key、拖拽排序用），后端不解析
    pub id: String,
    pub action: TaskAction,
    /// 本步失败后是否继续执行后续步骤；默认失败即终止该设备的流程
    #[serde(default)]
    pub continue_on_error: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct TaskTargets {
    pub all: bool,
    pub uids: Vec<String>,
    /// 目标分组：执行时取这些分组当前的成员，之后往组里加设备无需修改任务
    #[serde(default)]
    pub group_ids: Vec<i64>,
}

/// 设备分组（标签语义）：一台设备可属于多个分组，成员按 uid 记录，离线设备也保留归属
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceGroup {
    pub id: i64,
    pub name: String,
    /// 标签颜色（前端调色板中的键）
    pub color: String,
    #[serde(default)]
    pub uids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: i64,
    pub name: String,
    /// 5 段（分 时 日 月 周）或 6 段（秒 分 时 日 月 周）cron
    pub cron: String,
    /// 有序步骤列表（快捷指令式编排）
    pub steps: Vec<TaskStep>,
    // 单行为模型（已由 steps 取代，开发阶段不保留旧数据兼容）：
    // pub action: TaskAction,
    pub targets: TaskTargets,
    pub enabled: bool,
    pub last_run_at: Option<i64>,
    #[serde(default)]
    pub next_run_at: Option<i64>,
}

/// 一次任务执行的汇总记录
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    pub id: i64,
    pub task_id: i64,
    pub task_name: String,
    pub started_at: i64,
    pub finished_at: i64,
    /// 全部步骤成功的设备数
    pub success: u32,
    /// 存在失败步骤的设备数
    pub failed: u32,
    /// 文本摘要（无在线设备等情况的说明）
    pub detail: String,
    /// 每台设备逐步的执行结果
    pub devices: Vec<DeviceRunResult>,
}

/// 单台设备上一次流程的执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRunResult {
    /// 开始执行时的 serial（重启后可能变化，见 steps 中的输出）
    pub serial: String,
    pub uid: Option<String>,
    /// 设备显示名（备注名 / 型号）
    pub label: String,
    pub ok: bool,
    /// 第一个导致流程终止或失败的步骤序号（0 起）
    pub failed_step: Option<usize>,
    pub duration_ms: u64,
    pub steps: Vec<StepResult>,
}

/// 单个步骤的执行结果
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepResult {
    pub index: usize,
    /// 行为类型（与 TaskAction 的 type 一致），便于记录脱离任务定义独立展示
    pub action_type: String,
    /// 执行时的行为描述快照
    pub summary: String,
    pub ok: bool,
    /// 因前序步骤失败而未执行
    pub skipped: bool,
    pub output: String,
    pub duration_ms: u64,
}

/// 执行进度事件 `tasks:progress`：每台设备每完成一步推送一次
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StepProgress {
    pub task_id: i64,
    pub serial: String,
    pub index: usize,
    pub total: usize,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub serial: String,
    pub ok: bool,
    pub output: String,
}

pub trait DeviceRepository: Send + Sync {
    fn list_known(&self) -> AppResult<Vec<KnownDevice>>;
    fn touch_seen(&self, uid: &str, model: &str, brand: &str, serial: &str, now: i64) -> AppResult<()>;
    fn set_note(&self, uid: &str, alias: &str, note: &str) -> AppResult<()>;
    fn delete(&self, uid: &str) -> AppResult<()>;
}

/// 某设备某项能力下单个策略的探测结果。
/// 一行 = (设备 uid, 能力, 策略)：同一能力的多个策略各自记录成败，
/// 选择时据此跳过已知失败的策略、优先已知成功的策略。
#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityRecord {
    pub uid: String,
    /// 能力键，如 `screencap`；后续扩展如 `scrcpy.encoder`、`backup.channel`
    pub capability: String,
    /// 策略键，如 `raw_gzip` / `png`
    pub strategy: String,
    pub ok: bool,
    /// 记录时设备的 SDK 版本；系统升级后旧结论作废、重新探测
    pub sdk: u32,
    /// 连续失败次数（成功时清零）
    pub fail_count: u32,
    pub last_error: String,
    pub updated_at: i64,
}

pub trait CapabilityRepository: Send + Sync {
    /// 某设备某能力下全部策略的记录
    fn list_capabilities(&self, uid: &str, capability: &str) -> AppResult<Vec<CapabilityRecord>>;
    /// 按 (uid, capability, strategy) 写入或覆盖
    fn upsert_capability(&self, rec: &CapabilityRecord) -> AppResult<()>;
}

pub trait GroupRepository: Send + Sync {
    /// 全部分组及成员，按创建顺序
    fn list_groups(&self) -> AppResult<Vec<DeviceGroup>>;
    /// id 为 0 时新建，返回分组 id；名称唯一
    fn save_group(&self, id: i64, name: &str, color: &str) -> AppResult<i64>;
    fn delete_group(&self, id: i64) -> AppResult<()>;
    fn add_members(&self, group_id: i64, uids: &[String]) -> AppResult<()>;
    fn remove_members(&self, group_id: i64, uids: &[String]) -> AppResult<()>;
    /// 多个分组成员的并集（去重）
    fn uids_of_groups(&self, group_ids: &[i64]) -> AppResult<Vec<String>>;
}

pub trait TaskRepository: Send + Sync {
    fn list_tasks(&self) -> AppResult<Vec<Task>>;
    fn get_task(&self, id: i64) -> AppResult<Option<Task>>;
    fn save_task(&self, task: &Task) -> AppResult<i64>;
    fn delete_task(&self, id: i64) -> AppResult<()>;
    fn set_enabled(&self, id: i64, enabled: bool) -> AppResult<()>;
    fn set_last_run(&self, id: i64, at: i64) -> AppResult<()>;
    fn record_run(&self, run: &TaskRun) -> AppResult<()>;
    fn list_runs(&self, limit: u32) -> AppResult<Vec<TaskRun>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 只有延迟、等待开机属于等待型步骤（批量执行时不占并发名额）
    #[test]
    fn waiting_steps_release_batch_slot() {
        assert!(TaskAction::Delay { min_secs: 30.0, max_secs: Some(60.0) }.is_waiting());
        assert!(TaskAction::WaitBoot { timeout_secs: 120, require_launcher: false }.is_waiting());
        assert!(!TaskAction::Reboot.is_waiting());
        assert!(!TaskAction::Tap { x: 1, y: 1 }.is_waiting());
    }
}
