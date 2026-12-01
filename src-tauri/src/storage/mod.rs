//! SQLite 实现。数据量小（设备数百、任务数十），单连接 + Mutex 足够，
//! 每次调用都是毫秒级，直接在 async 上下文中执行。

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::domain::{
    CapabilityRecord, CapabilityRepository, DeviceGroup, DeviceRepository, GroupRepository, KnownDevice, Task, TaskRepository, TaskRun, TaskStep, TaskTargets,
};
use crate::error::AppResult;

pub struct SqliteStore {
    conn: Mutex<Connection>,
}

impl SqliteStore {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        let conn = Connection::open(path)?;
        reset_legacy_task_tables(&conn)?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS devices (
                uid         TEXT PRIMARY KEY,
                alias       TEXT NOT NULL DEFAULT '',
                note        TEXT NOT NULL DEFAULT '',
                model       TEXT NOT NULL DEFAULT '',
                brand       TEXT NOT NULL DEFAULT '',
                last_serial TEXT NOT NULL DEFAULT '',
                last_seen   INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS tasks (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                name        TEXT NOT NULL,
                cron        TEXT NOT NULL,
                steps       TEXT NOT NULL,
                targets     TEXT NOT NULL,
                enabled     INTEGER NOT NULL DEFAULT 1,
                last_run_at INTEGER
            );
            CREATE TABLE IF NOT EXISTS task_runs (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                task_id     INTEGER NOT NULL,
                task_name   TEXT NOT NULL,
                started_at  INTEGER NOT NULL,
                finished_at INTEGER NOT NULL,
                success     INTEGER NOT NULL,
                failed      INTEGER NOT NULL,
                detail      TEXT NOT NULL,
                devices     TEXT NOT NULL DEFAULT '[]'
            );
            CREATE INDEX IF NOT EXISTS idx_task_runs_started ON task_runs(started_at DESC);
            CREATE TABLE IF NOT EXISTS device_groups (
                id          INTEGER PRIMARY KEY AUTOINCREMENT,
                name        TEXT NOT NULL UNIQUE,
                color       TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS device_group_members (
                group_id    INTEGER NOT NULL,
                uid         TEXT NOT NULL,
                PRIMARY KEY (group_id, uid)
            );
            CREATE INDEX IF NOT EXISTS idx_group_members_uid ON device_group_members(uid);
            -- 设备能力探测结果：一行 = (设备, 能力, 策略)。主键即查询路径（按 uid + capability 取全部策略），
            -- 不建外键，删除设备时由 DeviceRepository::delete 显式清理
            CREATE TABLE IF NOT EXISTS device_capabilities (
                uid         TEXT NOT NULL,
                capability  TEXT NOT NULL,
                strategy    TEXT NOT NULL,
                ok          INTEGER NOT NULL,
                sdk         INTEGER NOT NULL DEFAULT 0,
                fail_count  INTEGER NOT NULL DEFAULT 0,
                last_error  TEXT NOT NULL DEFAULT '',
                updated_at  INTEGER NOT NULL,
                PRIMARY KEY (uid, capability, strategy)
            );
            "#,
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().expect("db lock poisoned")
    }
}

/// 开发阶段的表结构切换：旧版 `tasks` 表为单行为模型（含 `action` 列），
/// 检测到时直接删除 `tasks` 与 `task_runs`，随后按新结构重建。不做数据迁移（需求确认：不保留旧数据）。
fn reset_legacy_task_tables(conn: &Connection) -> AppResult<()> {
    let legacy = conn
        .prepare("SELECT 1 FROM pragma_table_info('tasks') WHERE name = 'action'")?
        .exists([])?;
    if legacy {
        tracing::info!("检测到旧版单行为任务表，按新的步骤编排结构重建");
        conn.execute_batch("DROP TABLE IF EXISTS tasks; DROP TABLE IF EXISTS task_runs;")?;
    }
    Ok(())
}

impl DeviceRepository for SqliteStore {
    fn list_known(&self) -> AppResult<Vec<KnownDevice>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT uid, alias, note, model, brand, last_serial, last_seen FROM devices ORDER BY last_seen DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(KnownDevice {
                    uid: r.get(0)?,
                    alias: r.get(1)?,
                    note: r.get(2)?,
                    model: r.get(3)?,
                    brand: r.get(4)?,
                    last_serial: r.get(5)?,
                    last_seen: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn touch_seen(&self, uid: &str, model: &str, brand: &str, serial: &str, now: i64) -> AppResult<()> {
        self.conn().execute(
            "INSERT INTO devices (uid, model, brand, last_serial, last_seen) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(uid) DO UPDATE SET model = ?2, brand = ?3, last_serial = ?4, last_seen = ?5",
            params![uid, model, brand, serial, now],
        )?;
        Ok(())
    }

    fn set_note(&self, uid: &str, alias: &str, note: &str) -> AppResult<()> {
        self.conn().execute(
            "INSERT INTO devices (uid, alias, note) VALUES (?1, ?2, ?3)
             ON CONFLICT(uid) DO UPDATE SET alias = ?2, note = ?3",
            params![uid, alias, note],
        )?;
        Ok(())
    }

    fn delete(&self, uid: &str) -> AppResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM devices WHERE uid = ?1", params![uid])?;
        // 删除设备记录时一并移出所有分组
        conn.execute("DELETE FROM device_group_members WHERE uid = ?1", params![uid])?;
        // 以及该设备的能力探测结果（无外键，显式清理）
        conn.execute("DELETE FROM device_capabilities WHERE uid = ?1", params![uid])?;
        Ok(())
    }
}

impl CapabilityRepository for SqliteStore {
    fn list_capabilities(&self, uid: &str, capability: &str) -> AppResult<Vec<CapabilityRecord>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT uid, capability, strategy, ok, sdk, fail_count, last_error, updated_at
             FROM device_capabilities WHERE uid = ?1 AND capability = ?2",
        )?;
        let rows = stmt
            .query_map(params![uid, capability], |r| {
                Ok(CapabilityRecord {
                    uid: r.get(0)?,
                    capability: r.get(1)?,
                    strategy: r.get(2)?,
                    ok: r.get(3)?,
                    sdk: r.get(4)?,
                    fail_count: r.get(5)?,
                    last_error: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn upsert_capability(&self, rec: &CapabilityRecord) -> AppResult<()> {
        self.conn().execute(
            "INSERT INTO device_capabilities (uid, capability, strategy, ok, sdk, fail_count, last_error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(uid, capability, strategy) DO UPDATE SET
                ok = ?4, sdk = ?5, fail_count = ?6, last_error = ?7, updated_at = ?8",
            params![rec.uid, rec.capability, rec.strategy, rec.ok, rec.sdk, rec.fail_count, rec.last_error, rec.updated_at],
        )?;
        Ok(())
    }
}

impl GroupRepository for SqliteStore {
    fn list_groups(&self) -> AppResult<Vec<DeviceGroup>> {
        let conn = self.conn();
        let mut groups = conn
            .prepare("SELECT id, name, color FROM device_groups ORDER BY id")?
            .query_map([], |r| Ok(DeviceGroup { id: r.get(0)?, name: r.get(1)?, color: r.get(2)?, uids: Vec::new() }))?
            .collect::<Result<Vec<_>, _>>()?;
        let members = conn
            .prepare("SELECT group_id, uid FROM device_group_members ORDER BY uid")?
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (gid, uid) in members {
            if let Some(g) = groups.iter_mut().find(|g| g.id == gid) {
                g.uids.push(uid);
            }
        }
        Ok(groups)
    }

    fn save_group(&self, id: i64, name: &str, color: &str) -> AppResult<i64> {
        let conn = self.conn();
        let res = if id == 0 {
            conn.execute("INSERT INTO device_groups (name, color) VALUES (?1, ?2)", params![name, color])
                .map(|_| conn.last_insert_rowid())
        } else {
            conn.execute("UPDATE device_groups SET name = ?2, color = ?3 WHERE id = ?1", params![id, name, color])
                .map(|_| id)
        };
        res.map_err(|e| match e {
            rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::ConstraintViolation => {
                crate::error::AppError::msg(format!("分组「{name}」已存在"))
            }
            e => e.into(),
        })
    }

    fn delete_group(&self, id: i64) -> AppResult<()> {
        let conn = self.conn();
        conn.execute("DELETE FROM device_group_members WHERE group_id = ?1", params![id])?;
        conn.execute("DELETE FROM device_groups WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn add_members(&self, group_id: i64, uids: &[String]) -> AppResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for uid in uids {
            tx.execute(
                "INSERT OR IGNORE INTO device_group_members (group_id, uid) VALUES (?1, ?2)",
                params![group_id, uid],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    fn remove_members(&self, group_id: i64, uids: &[String]) -> AppResult<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for uid in uids {
            tx.execute("DELETE FROM device_group_members WHERE group_id = ?1 AND uid = ?2", params![group_id, uid])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn uids_of_groups(&self, group_ids: &[i64]) -> AppResult<Vec<String>> {
        if group_ids.is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.conn();
        let placeholders = vec!["?"; group_ids.len()].join(",");
        let mut stmt =
            conn.prepare(&format!("SELECT DISTINCT uid FROM device_group_members WHERE group_id IN ({placeholders})"))?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(group_ids.iter()), |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<(i64, String, String, String, String, bool, Option<i64>)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get::<_, i64>(5)? != 0, r.get(6)?))
}

fn build_task(raw: (i64, String, String, String, String, bool, Option<i64>)) -> AppResult<Task> {
    let (id, name, cron, steps, targets, enabled, last_run_at) = raw;
    Ok(Task {
        id,
        name,
        cron,
        // 读取后规整（如旧格式固定延迟补齐区间上限），下次保存时即写回新格式
        steps: serde_json::from_str::<Vec<TaskStep>>(&steps)?
            .into_iter()
            .map(|mut s| {
                s.action.normalize();
                s
            })
            .collect(),
        // 单行为模型的解析：
        // action: serde_json::from_str::<TaskAction>(&action)?,
        targets: serde_json::from_str::<TaskTargets>(&targets)?,
        enabled,
        last_run_at,
        next_run_at: None,
    })
}

/// 任务表查询列；steps 为 `Vec<TaskStep>` 的 JSON
const TASK_COLS: &str = "id, name, cron, steps, targets, enabled, last_run_at";
// const TASK_COLS: &str = "id, name, cron, action, targets, enabled, last_run_at";

impl TaskRepository for SqliteStore {
    fn list_tasks(&self) -> AppResult<Vec<Task>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {TASK_COLS} FROM tasks ORDER BY id"))?;
        let raws = stmt.query_map([], row_to_task)?.collect::<Result<Vec<_>, _>>()?;
        raws.into_iter().map(build_task).collect()
    }

    fn get_task(&self, id: i64) -> AppResult<Option<Task>> {
        let raw = self
            .conn()
            .query_row(&format!("SELECT {TASK_COLS} FROM tasks WHERE id = ?1"), params![id], row_to_task)
            .optional()?;
        raw.map(build_task).transpose()
    }

    fn save_task(&self, t: &Task) -> AppResult<i64> {
        // 步骤整体序列化为一列：步骤总是随任务整体读写，无需拆表
        let steps = serde_json::to_string(&t.steps)?;
        let targets = serde_json::to_string(&t.targets)?;
        let conn = self.conn();
        if t.id > 0 {
            conn.execute(
                "UPDATE tasks SET name = ?2, cron = ?3, steps = ?4, targets = ?5, enabled = ?6 WHERE id = ?1",
                params![t.id, t.name, t.cron, steps, targets, t.enabled as i64],
            )?;
            Ok(t.id)
        } else {
            conn.execute(
                "INSERT INTO tasks (name, cron, steps, targets, enabled) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![t.name, t.cron, steps, targets, t.enabled as i64],
            )?;
            Ok(conn.last_insert_rowid())
        }
    }

    fn delete_task(&self, id: i64) -> AppResult<()> {
        self.conn().execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    fn set_enabled(&self, id: i64, enabled: bool) -> AppResult<()> {
        self.conn().execute("UPDATE tasks SET enabled = ?2 WHERE id = ?1", params![id, enabled as i64])?;
        Ok(())
    }

    fn set_last_run(&self, id: i64, at: i64) -> AppResult<()> {
        self.conn().execute("UPDATE tasks SET last_run_at = ?2 WHERE id = ?1", params![id, at])?;
        Ok(())
    }

    fn record_run(&self, run: &TaskRun) -> AppResult<()> {
        let devices = serde_json::to_string(&run.devices)?;
        let conn = self.conn();
        conn.execute(
            "INSERT INTO task_runs (task_id, task_name, started_at, finished_at, success, failed, detail, devices)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                run.task_id,
                run.task_name,
                run.started_at,
                run.finished_at,
                run.success,
                run.failed,
                run.detail,
                devices
            ],
        )?;
        // 只保留最近 500 条
        conn.execute(
            "DELETE FROM task_runs WHERE id NOT IN (SELECT id FROM task_runs ORDER BY started_at DESC LIMIT 500)",
            [],
        )?;
        Ok(())
    }

    fn list_runs(&self, limit: u32) -> AppResult<Vec<TaskRun>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, task_id, task_name, started_at, finished_at, success, failed, detail, devices
             FROM task_runs ORDER BY started_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit], |r| {
                Ok(TaskRun {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    task_name: r.get(2)?,
                    started_at: r.get(3)?,
                    finished_at: r.get(4)?,
                    success: r.get(5)?,
                    failed: r.get(6)?,
                    detail: r.get(7)?,
                    // 逐步结果 JSON；损坏时退化为空列表，前端回退显示 detail
                    devices: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_upsert_and_cleanup_on_device_delete() {
        let path = std::env::temp_dir().join(format!("mdroids-caps-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let store = SqliteStore::open(&path).unwrap();
        let mut rec = CapabilityRecord {
            uid: "u1".into(),
            capability: "screencap".into(),
            strategy: "raw_gzip".into(),
            ok: false,
            sdk: 29,
            fail_count: 1,
            last_error: "gzip: not found".into(),
            updated_at: 1,
        };
        store.upsert_capability(&rec).unwrap();
        rec.strategy = "png".into();
        rec.ok = true;
        rec.fail_count = 0;
        store.upsert_capability(&rec).unwrap();
        // 覆盖写：同一主键只保留最新结果
        rec.updated_at = 2;
        store.upsert_capability(&rec).unwrap();
        let mut got = store.list_capabilities("u1", "screencap").unwrap();
        got.sort_by(|a, b| a.strategy.cmp(&b.strategy));
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].strategy.as_str(), got[0].ok, got[0].updated_at), ("png", true, 2));
        assert_eq!((got[1].strategy.as_str(), got[1].ok), ("raw_gzip", false));
        assert!(store.list_capabilities("u1", "other").unwrap().is_empty());
        store.delete("u1").unwrap();
        assert!(store.list_capabilities("u1", "screencap").unwrap().is_empty());
    }

    #[test]
    fn groups_crud_and_membership() {
        let path = std::env::temp_dir().join(format!("mdroids-groups-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let db = SqliteStore::open(&path).unwrap();
        let tv = db.save_group(0, "电视", "sky").unwrap();
        let floor = db.save_group(0, "一楼", "amber").unwrap();
        assert!(db.save_group(0, "电视", "rose").is_err(), "名称唯一");

        db.add_members(tv, &["a".into(), "b".into()]).unwrap();
        db.add_members(tv, &["a".into()]).unwrap(); // 重复加入忽略
        db.add_members(floor, &["b".into(), "c".into()]).unwrap();
        let mut both = db.uids_of_groups(&[tv, floor]).unwrap();
        both.sort();
        assert_eq!(both, vec!["a", "b", "c"]);

        db.remove_members(tv, &["a".into()]).unwrap();
        db.delete(&"b".to_string()).unwrap(); // 删除设备时移出所有分组
        let groups = db.list_groups().unwrap();
        assert_eq!(groups.iter().find(|g| g.id == tv).unwrap().uids, Vec::<String>::new());
        assert_eq!(groups.iter().find(|g| g.id == floor).unwrap().uids, vec!["c"]);

        db.save_group(tv, "客厅电视", "sky").unwrap();
        db.delete_group(floor).unwrap();
        let groups = db.list_groups().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "客厅电视");
        assert!(db.uids_of_groups(&[floor]).unwrap().is_empty());
        drop(db);
        let _ = std::fs::remove_file(&path);
    }

    /// 旧版单行为任务表在打开时被重建；新结构的步骤与逐步执行结果可完整往返
    #[test]
    fn legacy_tasks_reset_and_steps_roundtrip() {
        use crate::domain::{DeviceRunResult, StepResult, TaskAction};
        let path = std::env::temp_dir().join(format!("mdroids-tasks-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                r#"CREATE TABLE tasks (id INTEGER PRIMARY KEY, name TEXT, cron TEXT, action TEXT, targets TEXT, enabled INTEGER, last_run_at INTEGER);
                   INSERT INTO tasks (name, cron, action, targets, enabled) VALUES ('old', '* * * * *', '{"type":"reboot"}', '{}', 1);"#,
            )
            .unwrap();
        }
        let db = SqliteStore::open(&path).unwrap();
        assert!(db.list_tasks().unwrap().is_empty(), "旧任务表已重建");

        let task = Task {
            id: 0,
            name: "开机后打开应用".into(),
            cron: "0 4 * * *".into(),
            steps: vec![
                TaskStep { id: "a".into(), action: TaskAction::Reboot, continue_on_error: false },
                TaskStep {
                    id: "b".into(),
                    action: TaskAction::WaitBoot { timeout_secs: 180, require_launcher: true },
                    continue_on_error: false,
                },
                TaskStep { id: "c".into(), action: TaskAction::Tap { x: 540, y: 1200 }, continue_on_error: true },
            ],
            targets: TaskTargets { all: true, uids: vec![], group_ids: vec![] },
            enabled: true,
            last_run_at: None,
            next_run_at: None,
        };
        let id = db.save_task(&task).unwrap();
        let back = db.get_task(id).unwrap().unwrap();
        assert_eq!(back.steps.len(), 3);
        assert!(matches!(back.steps[1].action, TaskAction::WaitBoot { timeout_secs: 180, require_launcher: true }));
        assert!(back.steps[2].continue_on_error);
        // 旧格式固定延迟 {"secs": 3} 兼容读取为 3–3 秒
        {
            let conn = db.conn();
            conn.execute(
                "UPDATE tasks SET steps = ?2 WHERE id = ?1",
                params![id, r#"[{"id":"x","action":{"type":"delay","secs":3}}]"#],
            )
            .unwrap();
        }
        let legacy = db.get_task(id).unwrap().unwrap();
        assert!(matches!(legacy.steps[0].action, TaskAction::Delay { min_secs, max_secs: Some(max) } if min_secs == 3.0 && max == 3.0));
        db.save_task(&back).unwrap();
        let back = db.get_task(id).unwrap().unwrap();
        // 前端 JSON 字段名（camelCase）
        let json = serde_json::to_string(&back.steps[1]).unwrap();
        assert!(json.contains(r#""type":"waitBoot""#) && json.contains("timeoutSecs") && json.contains("continueOnError"));

        let run = TaskRun {
            id: 0,
            task_id: id,
            task_name: task.name.clone(),
            started_at: 1,
            finished_at: 2,
            success: 0,
            failed: 1,
            detail: "x".into(),
            devices: vec![DeviceRunResult {
                serial: "s".into(),
                uid: None,
                label: "d".into(),
                ok: false,
                failed_step: Some(1),
                duration_ms: 5,
                steps: vec![StepResult {
                    index: 0,
                    action_type: "reboot".into(),
                    summary: "重启".into(),
                    ok: true,
                    skipped: false,
                    output: String::new(),
                    duration_ms: 3,
                }],
            }],
        };
        db.record_run(&run).unwrap();
        let runs = db.list_runs(10).unwrap();
        assert_eq!(runs[0].devices[0].failed_step, Some(1));
        drop(db);
        let _ = std::fs::remove_file(&path);
    }
}
