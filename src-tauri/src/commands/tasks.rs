use tauri::State;

use crate::domain::{BatchResult, DeviceRunResult, Task, TaskAction, TaskRun, TaskStep, MAX_TASK_STEPS};
use crate::error::{AppError, AppResult};
use crate::services::scheduler::parse_cron;
use crate::state::AppState;

#[tauri::command]
pub fn list_tasks(state: State<'_, AppState>) -> AppResult<Vec<Task>> {
    state.scheduler.list_with_next()
}

#[tauri::command]
pub fn save_task(state: State<'_, AppState>, task: Task) -> AppResult<i64> {
    if task.name.trim().is_empty() {
        return Err(AppError::msg("任务名称不能为空"));
    }
    parse_cron(&task.cron)?;
    if !task.targets.all && task.targets.uids.is_empty() && task.targets.group_ids.is_empty() {
        return Err(AppError::msg("请选择目标设备或分组"));
    }
    validate_steps(&task.steps)?;
    state.tasks_repo.save_task(&task)
}

#[tauri::command]
pub fn delete_task(state: State<'_, AppState>, id: i64) -> AppResult<()> {
    state.tasks_repo.delete_task(id)
}

#[tauri::command]
pub fn set_task_enabled(state: State<'_, AppState>, id: i64, enabled: bool) -> AppResult<()> {
    state.tasks_repo.set_enabled(id, enabled)
}

#[tauri::command]
pub async fn run_task_now(state: State<'_, AppState>, id: i64) -> AppResult<TaskRun> {
    let task = state.tasks_repo.get_task(id)?.ok_or_else(|| AppError::msg("任务不存在"))?;
    state.scheduler.fire(task).await
}

#[tauri::command]
pub fn list_task_runs(state: State<'_, AppState>, limit: Option<u32>) -> AppResult<Vec<TaskRun>> {
    state.tasks_repo.list_runs(limit.unwrap_or(100))
}

/// 立即对选中设备批量执行动作（不入任务表）。
#[tauri::command]
pub async fn batch_run(
    state: State<'_, AppState>,
    serials: Vec<String>,
    action: TaskAction,
) -> AppResult<Vec<BatchResult>> {
    // 设备页「执行命令」可选择任意动作，执行前按与任务步骤相同的规则校验参数
    action.validate().map_err(AppError::msg)?;
    Ok(state.executor.run_batch(serials, action).await)
}

/// 预览接下来 5 次触发时间，便于用户校验 cron。
#[tauri::command]
pub fn preview_cron(cron: String) -> AppResult<Vec<i64>> {
    let schedule = parse_cron(&cron)?;
    Ok(schedule.upcoming(chrono::Local).take(5).map(|t| t.timestamp_millis()).collect())
}

/// 步骤列表校验：非空、数量上限、逐步参数合法；错误信息带步骤序号便于定位
fn validate_steps(steps: &[TaskStep]) -> AppResult<()> {
    if steps.is_empty() {
        return Err(AppError::msg("请至少添加一个步骤"));
    }
    if steps.len() > MAX_TASK_STEPS {
        return Err(AppError::msg(format!("步骤数不能超过 {MAX_TASK_STEPS}")));
    }
    for (i, s) in steps.iter().enumerate() {
        s.action.validate().map_err(|e| AppError::msg(format!("第 {} 步：{e}", i + 1)))?;
    }
    Ok(())
}

/// 在单台设备上试运行步骤（编辑器「测试」），不写执行记录。
#[tauri::command]
pub async fn test_task_steps(state: State<'_, AppState>, serial: String, steps: Vec<TaskStep>) -> AppResult<DeviceRunResult> {
    validate_steps(&steps)?;
    state.devices.require_online(&serial).await?;
    Ok(state.executor.run_steps(0, &serial, &steps, None, None).await)
}

/// 截取设备原分辨率 PNG，供编辑器在截图上拾取点击 / 滑动坐标。
/// 以原始二进制返回（前端得到 ArrayBuffer），避免数 MB 图片按 JSON 数组序列化。
#[tauri::command]
pub async fn capture_screen(state: State<'_, AppState>, serial: String) -> AppResult<tauri::ipc::Response> {
    state.devices.require_online(&serial).await?;
    let png = state.screenshots.capture_png(&serial).await?;
    Ok(tauri::ipc::Response::new(png))
}

/// 正在执行中的任务 id（任务页据此显示「执行中」并禁用重复执行）
#[tauri::command]
pub fn list_running_tasks(state: State<'_, AppState>) -> Vec<i64> {
    state.scheduler.running_ids()
}
