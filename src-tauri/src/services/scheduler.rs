//! 定时任务调度：每秒检查一次，判断 (上次检查, 现在] 区间内是否有 cron 触发点。
//! 不做补跑：应用未运行期间错过的触发点直接跳过。

use std::collections::HashSet;
use std::str::FromStr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, Local};
use tauri::{AppHandle, Emitter};

use super::devices::DeviceService;
use super::executor::{truncate, Executor, ProgressFn};
use crate::domain::{DeviceRunResult, GroupRepository, StepProgress, Task, TaskRepository, TaskRun};
use crate::error::{AppError, AppResult};

pub struct Scheduler {
    app: AppHandle,
    repo: Arc<dyn TaskRepository>,
    groups: Arc<dyn GroupRepository>,
    devices: Arc<DeviceService>,
    executor: Arc<Executor>,
    /// 正在执行的任务 id：编排任务可能持续数分钟（如等待开机），同一任务不重入
    running: Mutex<HashSet<i64>>,
}

/// 运行标记守卫：drop 时（含 panic / 提前返回）移除任务 id
struct RunningGuard<'a> {
    set: &'a Mutex<HashSet<i64>>,
    id: i64,
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().expect("running lock").remove(&self.id);
    }
}

/// 5 段表达式补齐秒字段；cron crate 要求 6/7 段。
pub fn normalize_cron(expr: &str) -> String {
    let parts = expr.split_whitespace().count();
    if parts == 5 {
        format!("0 {}", expr.trim())
    } else {
        expr.trim().to_string()
    }
}

pub fn parse_cron(expr: &str) -> AppResult<cron::Schedule> {
    cron::Schedule::from_str(&normalize_cron(expr)).map_err(|e| AppError::msg(format!("cron 表达式无效: {e}")))
}

pub fn next_run(expr: &str, after: DateTime<Local>) -> Option<i64> {
    parse_cron(expr).ok()?.after(&after).next().map(|t| t.timestamp_millis())
}

impl Scheduler {
    pub fn new(
        app: AppHandle,
        repo: Arc<dyn TaskRepository>,
        groups: Arc<dyn GroupRepository>,
        devices: Arc<DeviceService>,
        executor: Arc<Executor>,
    ) -> Self {
        Self { app, repo, groups, devices, executor, running: Mutex::new(HashSet::new()) }
    }

    pub fn start(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut last = Local::now();
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let now = Local::now();
                let tasks = match this.repo.list_tasks() {
                    Ok(t) => t,
                    Err(e) => {
                        tracing::warn!("读取任务失败: {e}");
                        continue;
                    }
                };
                for task in tasks.into_iter().filter(|t| t.enabled) {
                    let Ok(schedule) = parse_cron(&task.cron) else { continue };
                    let due = schedule.after(&last).next().map(|t| t <= now).unwrap_or(false);
                    if due {
                        let me = this.clone();
                        tauri::async_runtime::spawn(async move {
                            if let Err(e) = me.fire(task).await {
                                tracing::warn!("任务执行失败: {e}");
                            }
                        });
                    }
                }
                last = now;
            }
        });
    }

    /// 执行一次任务：解析目标设备 → 各设备并发、设备内串行执行步骤 → 记录并推送结果。
    /// 同一任务正在执行时直接返回错误（定时触发时仅记录日志）。
    pub async fn fire(&self, task: Task) -> AppResult<TaskRun> {
        if !self.running.lock().expect("running lock").insert(task.id) {
            return Err(AppError::msg(format!("任务「{}」正在执行中", task.name)));
        }
        let _guard = RunningGuard { set: &self.running, id: task.id };

        let started = chrono::Utc::now().timestamp_millis();
        let serials = if task.targets.all {
            self.devices.online_serials().await
        } else {
            // 指定设备 ∪ 分组当前成员，去重后只取在线的
            let mut uids = task.targets.uids.clone();
            uids.extend(self.groups.uids_of_groups(&task.targets.group_ids)?);
            uids.sort();
            uids.dedup();
            self.devices.serials_for_uids(&uids).await
        };
        let app = self.app.clone();
        let progress: ProgressFn = Arc::new(move |p: StepProgress| {
            let _ = app.emit("tasks:progress", p);
        });
        let results = self.executor.run_steps_batch(task.id, serials, task.steps.clone(), Some(progress)).await;
        let success = results.iter().filter(|r| r.ok).count() as u32;
        let failed = results.len() as u32 - success;
        let detail = results.iter().map(summarize_device).collect::<Vec<_>>().join("\n");
        let run = TaskRun {
            id: 0,
            task_id: task.id,
            task_name: task.name.clone(),
            started_at: started,
            finished_at: chrono::Utc::now().timestamp_millis(),
            success,
            failed,
            detail: if detail.is_empty() { "无在线目标设备".into() } else { detail },
            devices: results,
        };
        self.repo.set_last_run(task.id, started)?;
        self.repo.record_run(&run)?;
        let _ = self.app.emit("tasks:run", run.clone());
        Ok(run)
    }

    /// 某任务当前是否在执行
    pub fn running_ids(&self) -> Vec<i64> {
        self.running.lock().expect("running lock").iter().copied().collect()
    }

    // 单行为模型的 fire（已由上方逐步执行版本取代）：
    //     pub async fn fire(&self, task: Task) -> AppResult<TaskRun> {
    //         let started = chrono::Utc::now().timestamp_millis();
    //         let serials = if task.targets.all {
    //             self.devices.online_serials().await
    //         } else {
    //             // 指定设备 ∪ 分组当前成员，去重后只取在线的
    //             let mut uids = task.targets.uids.clone();
    //             uids.extend(self.groups.uids_of_groups(&task.targets.group_ids)?);
    //             uids.sort();
    //             uids.dedup();
    //             self.devices.serials_for_uids(&uids).await
    //         };
    //         let results = self.executor.run_batch(serials, task.action.clone()).await;
    //         let success = results.iter().filter(|r| r.ok).count() as u32;
    //         let failed = results.len() as u32 - success;
    //         let detail = results
    //             .iter()
    //             .map(|r| format!("[{}] {} {}", if r.ok { "OK" } else { "ERR" }, r.serial, truncate(r.output.trim(), 200)))
    //             .collect::<Vec<_>>()
    //             .join("\n");
    //         let run = TaskRun {
    //             id: 0,
    //             task_id: task.id,
    //             task_name: task.name.clone(),
    //             started_at: started,
    //             finished_at: chrono::Utc::now().timestamp_millis(),
    //             success,
    //             failed,
    //             detail: if detail.is_empty() { "无在线目标设备".into() } else { detail },
    //         };
    //         self.repo.set_last_run(task.id, started)?;
    //         self.repo.record_run(&run)?;
    //         let _ = self.app.emit("tasks:run", run.clone());
    //         Ok(run)
    //     }

    pub fn list_with_next(&self) -> AppResult<Vec<Task>> {
        let now = Local::now();
        let mut tasks = self.repo.list_tasks()?;
        for t in &mut tasks {
            t.next_run_at = if t.enabled { next_run(&t.cron, now) } else { None };
        }
        Ok(tasks)
    }
}

/// 单台设备结果的一行文本摘要（用于 detail 列与无结构化数据时的回退展示）
fn summarize_device(r: &DeviceRunResult) -> String {
    let secs = r.duration_ms as f64 / 1000.0;
    match r.failed_step.and_then(|i| r.steps.get(i)) {
        None => format!("[OK] {} 共 {} 步 {secs:.1}s", r.label, r.steps.len()),
        Some(s) => format!(
            "[ERR] {} 第 {} 步「{}」失败：{}（{secs:.1}s）",
            r.label,
            s.index + 1,
            s.summary,
            truncate(s.output.trim(), 200)
        ),
    }
}
