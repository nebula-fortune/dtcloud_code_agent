//! Automation store：daemon automations 的 SQLite 持久层（Batch 7.2 M2，
//! RFC batch7_rfc_daemon_automations.md §D5）。
//!
//! 独立于 sessions 库（`~/.dtcloud-code/automations.db`）——调度元数据不混进
//! 会话历史库。打开范式复用 task_registry（WAL + synchronous NORMAL），另加
//! `busy_timeout`：daemon 内多个调用方（调度器、/daemon/automation 处理器）
//! 共享一个连接句柄，写写并发时等锁而不是立刻报 `SQLITE_BUSY`。
//!
//! 迁移可重复执行：`CREATE TABLE IF NOT EXISTS` + `PRAGMA user_version` 版本号；
//! 空库 → v1 的迁移幂等（连续 init 无错、无重复列），损坏库启动报错可诊断
//! （回归测试同 task_registry 范式）。
//!
//! 所有操作都是同步短事务（亚毫秒级），异步调用方必须经 `spawn_blocking`
//! 进入（异步红线：异步路径不直接执行 SQLite I/O）。

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// automations 库的连接句柄。内部 `Mutex<Connection>`：调度器与 HTTP 处理器
/// 共享一份打开的库；临界区都是短事务，std Mutex（非 tokio）+ 调用方
/// `spawn_blocking` 即可，不在异步路径持锁跨 `.await`。
pub struct AutomationStore {
    conn: Mutex<Connection>,
}

impl std::fmt::Debug for AutomationStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutomationStore").finish_non_exhaustive()
    }
}

/// 一条 automation 定义（`automations` 表一行）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub struct Automation {
    pub id: String,
    pub name: String,
    /// cron 表达式；5 字段按分钟级归一化（见 automation::parse_cron）。
    pub cron: String,
    /// 触发时投给 agent 的 prompt。
    pub prompt: String,
    /// 会话策略：shared = 本 automation 固定一个会话；fresh = 每次 run 新会话。
    pub session_policy: SessionPolicy,
    /// 绑定的 mode preset（plan/build/auto/yolo）。缺省 `plan`——RFC §D4 的
    /// restricted 缺省落在现有最严格 posture（只读 + ask 即拒），不新增
    /// `/mode` 循环项（M2 纯新增边界）。
    pub mode_preset: String,
    pub enabled: bool,
    pub created_at: String,
    pub last_fired_at: Option<String>,
    /// 下次应触发的时刻（RFC3339 UTC）。调度器据此唤醒；停机跨过的触发点
    /// 由 missed_policy 决定补跑语义。
    pub next_run_at: Option<String>,
    pub missed_policy: MissedPolicy,
}

/// 错过的触发处理策略（RFC §D5）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MissedPolicy {
    /// 默认：合并为一次执行，run log 记 `missed: n`。
    #[default]
    RunOnce,
    /// 直接推进 next_run_at 到未来，记 skipped。
    Skip,
    /// 逐次补跑，上限 [`automation::CATCHUP_MAX`] 次/条（仅显式配置）。
    Catchup,
}

impl MissedPolicy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RunOnce => "run_once",
            Self::Skip => "skip",
            Self::Catchup => "catchup",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "run_once" | "" => Some(Self::RunOnce),
            "skip" => Some(Self::Skip),
            "catchup" => Some(Self::Catchup),
            _ => None,
        }
    }
}

/// 会话策略（RFC §D4：automation 专属 session）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionPolicy {
    /// 本 automation 固定一个会话（历史在同一会话内累积）。
    #[default]
    Shared,
    /// 每次 run 一个新会话。
    Fresh,
}

impl SessionPolicy {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Fresh => "fresh",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "shared" | "" => Some(Self::Shared),
            "fresh" => Some(Self::Fresh),
            _ => None,
        }
    }
}

/// 一次触发的 run 记录（`automation_runs` 表一行）。
/// 落库先于执行（RFC §D5）：run 以 `running` 先插入，crash 后重启可见
/// 「已触发未完成」，由启动扫描标 `interrupted`。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub struct AutomationRun {
    pub id: String,
    pub automation_id: String,
    /// 触发时刻。run_once 合并时为实际执行时刻（missed_count 记合并数）；
    /// catchup 逐次补跑时为原定触发时刻。
    pub fired_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    /// running | done | failed | skipped | interrupted
    pub status: String,
    pub session_id: Option<String>,
    /// 关联的重活 task-run 子进程 id（经 registry.db fork 时填写；M2 预留）。
    pub task_id: Option<String>,
    pub error: Option<String>,
    /// run_once 合并补记：本次执行合并了多少个错过的触发点。
    pub missed_count: u64,
    /// ask 类权限被自动拒绝的次数（无人值守红线，RFC §D4；执行层回写）。
    pub denied_count: u64,
}

/// 当前 schema 版本。迁移只前进：`version < N` 时执行第 N 版的 DDL。
const SCHEMA_VERSION: i64 = 1;

/// v1 建表 DDL。全部 `IF NOT EXISTS`，重复执行无副作用（幂等）。
const V1_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS automations (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    cron TEXT NOT NULL,
    prompt TEXT NOT NULL,
    session_policy TEXT NOT NULL DEFAULT 'shared',
    mode_preset TEXT NOT NULL DEFAULT 'plan',
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    last_fired_at TEXT,
    next_run_at TEXT,
    missed_policy TEXT NOT NULL DEFAULT 'run_once'
);
CREATE TABLE IF NOT EXISTS automation_runs (
    id TEXT PRIMARY KEY,
    automation_id TEXT NOT NULL,
    fired_at TEXT NOT NULL,
    started_at TEXT,
    finished_at TEXT,
    status TEXT NOT NULL DEFAULT 'running',
    session_id TEXT,
    task_id TEXT,
    error TEXT,
    missed_count INTEGER NOT NULL DEFAULT 0,
    denied_count INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_automation_runs_auto
    ON automation_runs(automation_id, fired_at);
";

/// 缺省库路径：`~/.dtcloud-code/automations.db`（RFC §D5；home 不可解析时
/// 沿 goals.db 先例回退到按用户隔离的临时目录，不写进程 cwd）。
#[must_use]
pub fn default_db_path() -> PathBuf {
    crate::util::dtcloud_data_dir_or_temp().join("automations.db")
}

/// 打开（或创建）缺省路径的 automations 库。
pub fn open_default() -> rusqlite::Result<AutomationStore> {
    open_at(&default_db_path())
}

/// 打开（或创建）指定路径的 automations 库。测试用它隔离临时目录。
pub fn open_at(db_path: &Path) -> rusqlite::Result<AutomationStore> {
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ffi::ErrorCode::Unknown,
                    extended_code: 0,
                },
                Some(format!(
                    "failed to create automations dir {}: {e}",
                    parent.display()
                )),
            )
        })?;
    }
    let conn = Connection::open(db_path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "busy_timeout", 5_000_i64)?;
    migrate(&conn)?;
    Ok(AutomationStore {
        conn: Mutex::new(conn),
    })
}

/// 可重复执行的版本化迁移。`user_version` 只前进；空库 → v1。
fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if version < 1 {
        conn.execute_batch(V1_SCHEMA)?;
        conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    Ok(())
}

/// 生成 UTC RFC3339 时间戳（表内时间统一此格式，字典序即时间序）。
#[must_use]
pub fn now_iso() -> String {
    let dt: DateTime<Utc> = SystemTime::now().into();
    dt.to_rfc3339()
}

/// 新 automation / run 的 id。
#[must_use]
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

const AUTOMATION_COLS: &str = "id, name, cron, prompt, session_policy, mode_preset, enabled, \
     created_at, last_fired_at, next_run_at, missed_policy";
const RUN_COLS: &str = "id, automation_id, fired_at, started_at, finished_at, status, \
     session_id, task_id, error, missed_count, denied_count";

impl AutomationStore {
    /// 直接借用连接（测试与特殊操作用；常规读写走下面封装的方法）。
    pub fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 新建或整体更新一条 automation（`INSERT OR REPLACE` upsert，范式同
    /// task_registry::create_task）。
    pub fn upsert_automation(&self, a: &Automation) -> rusqlite::Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO automations
             (id, name, cron, prompt, session_policy, mode_preset, enabled,
              created_at, last_fired_at, next_run_at, missed_policy)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                a.id,
                a.name,
                a.cron,
                a.prompt,
                a.session_policy.as_str(),
                a.mode_preset,
                i64::from(a.enabled),
                a.created_at,
                a.last_fired_at,
                a.next_run_at,
                a.missed_policy.as_str(),
            ],
        )?;
        Ok(())
    }

    pub fn get_automation(&self, id: &str) -> rusqlite::Result<Option<Automation>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {AUTOMATION_COLS} FROM automations WHERE id = ?1"
        ))?;
        let mut rows = stmt.query([id])?;
        match rows.next()? {
            Some(row) => Ok(Some(automation_from_row(row)?)),
            None => Ok(None),
        }
    }

    /// 按 id 输入解析目标 automation：先全等匹配；未命中则按前缀匹配，
    /// 恰好一条即采用（TUI/CLI 展示截断 id 后仍可操作），多条返回歧义。
    /// 返回 (解析后的完整 id, 是否歧义)。
    pub fn resolve_automation_id(&self, input: &str) -> rusqlite::Result<Option<(String, bool)>> {
        if self.get_automation(input)?.is_some() {
            return Ok(Some((input.to_string(), false)));
        }
        let conn = self.lock_conn();
        let mut stmt =
            conn.prepare("SELECT id FROM automations WHERE id LIKE ?1 || '%' ORDER BY id")?;
        let mut ids: Vec<String> = stmt
            .query_map([input], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(match ids.len() {
            1 => Some((ids.remove(0), false)),
            2.. => Some((input.to_string(), true)),
            0 => None,
        })
    }

    pub fn list_automations(&self) -> rusqlite::Result<Vec<Automation>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {AUTOMATION_COLS} FROM automations ORDER BY created_at, id"
        ))?;
        let rows = stmt.query_map([], automation_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 到期待触发的 automation（enabled 且 next_run_at <= now），调度器每次
    /// 唤醒与启动扫描共用此查询。
    pub fn list_due(&self, now: &str) -> rusqlite::Result<Vec<Automation>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {AUTOMATION_COLS} FROM automations
             WHERE enabled = 1 AND next_run_at IS NOT NULL AND next_run_at <= ?1
             ORDER BY next_run_at, id"
        ))?;
        let rows = stmt.query_map([now], automation_from_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 所有 enabled automation 里最早的 next_run_at（调度器睡眠终点）。
    pub fn next_wake(&self) -> rusqlite::Result<Option<String>> {
        let conn = self.lock_conn();
        let wake: Option<String> = conn.query_row(
            "SELECT MIN(next_run_at) FROM automations
             WHERE enabled = 1 AND next_run_at IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        Ok(wake)
    }

    pub fn delete_automation(&self, id: &str) -> rusqlite::Result<bool> {
        let conn = self.lock_conn();
        let n = conn.execute("DELETE FROM automations WHERE id = ?1", [id])?;
        Ok(n == 1)
    }

    /// 启停切换。返回是否存在该行。
    pub fn set_enabled(&self, id: &str, enabled: bool) -> rusqlite::Result<bool> {
        let conn = self.lock_conn();
        let n = conn.execute(
            "UPDATE automations SET enabled = ?1 WHERE id = ?2",
            (i64::from(enabled), id),
        )?;
        Ok(n == 1)
    }

    /// 触发后推进调度指针。`last_fired_at = None` 表示保持原值（skip 策略
    /// 没有实际触发）；next_run_at 写为传入值（None = 调度耗尽，不再触发）。
    pub fn advance_schedule(
        &self,
        id: &str,
        last_fired_at: Option<&str>,
        next_run_at: Option<&str>,
    ) -> rusqlite::Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE automations SET last_fired_at = COALESCE(?1, last_fired_at), \
             next_run_at = ?2 WHERE id = ?3",
            (last_fired_at, next_run_at, id),
        )?;
        Ok(())
    }

    /// 运行期触发的原子簿记：run 记录落库 + 调度指针推进在**同一事务**内
    /// 完成。分开写会出现「指针已推进但 run 未落库」（crash 丢触发）或
    /// 「run 已落库但指针未推进」（重启后按 missed 重复补跑）两种半截态。
    /// 调用方（fire_single）必须先构造好 run 行（status=running，
    /// missed_count=0），执行收尾由 finish_run 完成。
    pub fn record_run_and_advance(
        &self,
        run: &AutomationRun,
        last_fired_at: &str,
        next_run_at: Option<&str>,
    ) -> rusqlite::Result<()> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO automation_runs
             (id, automation_id, fired_at, started_at, finished_at, status,
              session_id, task_id, error, missed_count, denied_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                run.id,
                run.automation_id,
                run.fired_at,
                run.started_at,
                run.finished_at,
                run.status,
                run.session_id,
                run.task_id,
                run.error,
                run.missed_count as i64,
                run.denied_count as i64,
            ],
        )?;
        tx.execute(
            "UPDATE automations SET last_fired_at = ?1, next_run_at = ?2 WHERE id = ?3",
            (last_fired_at, next_run_at, run.automation_id.as_str()),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 插入 run 记录（落库先于执行；status 通常为 running，skip 策略为 skipped）。
    pub fn record_run(&self, run: &AutomationRun) -> rusqlite::Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO automation_runs
             (id, automation_id, fired_at, started_at, finished_at, status,
              session_id, task_id, error, missed_count, denied_count)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            rusqlite::params![
                run.id,
                run.automation_id,
                run.fired_at,
                run.started_at,
                run.finished_at,
                run.status,
                run.session_id,
                run.task_id,
                run.error,
                run.missed_count as i64,
                run.denied_count as i64,
            ],
        )?;
        Ok(())
    }

    /// 收尾一个 run：写终态 + finished_at（+ 可选 session_id/error/denied）。
    pub fn finish_run(
        &self,
        run_id: &str,
        status: &str,
        session_id: Option<&str>,
        error: Option<&str>,
        denied_count: u64,
    ) -> rusqlite::Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE automation_runs
             SET status = ?1, finished_at = ?2, session_id = COALESCE(?3, session_id),
                 error = COALESCE(?4, error), denied_count = ?5
             WHERE id = ?6",
            (
                status,
                now_iso(),
                session_id,
                error,
                denied_count as i64,
                run_id,
            ),
        )?;
        Ok(())
    }

    /// 该 automation 是否有 in-flight run（防同条 automation 并发双跑）。
    pub fn has_active_run(&self, automation_id: &str) -> rusqlite::Result<bool> {
        let conn = self.lock_conn();
        let n: i64 = conn.query_row(
            "SELECT COUNT(*) FROM automation_runs
             WHERE automation_id = ?1 AND status = 'running'",
            [automation_id],
            |row| row.get(0),
        )?;
        Ok(n > 0)
    }

    /// 某 automation 的 run 历史（新→旧），`limit` 上限。
    pub fn list_runs(
        &self,
        automation_id: &str,
        limit: u32,
    ) -> rusqlite::Result<Vec<AutomationRun>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {RUN_COLS} FROM automation_runs
             WHERE automation_id = ?1 ORDER BY fired_at DESC, id DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(rusqlite::params![automation_id, i64::from(limit)], |row| {
            run_from_row(row)
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 启动扫描：把上个进程遗留的 `running` 孤儿 run 标 `interrupted`
    /// （RFC §D5：crash 后可见「已触发未完成」→ 可诊断）。返回标记条数。
    pub fn mark_interrupted_orphans(&self) -> rusqlite::Result<usize> {
        let conn = self.lock_conn();
        let n = conn.execute(
            "UPDATE automation_runs
             SET status = 'interrupted', finished_at = ?1
             WHERE status = 'running'",
            [now_iso()],
        )?;
        Ok(n)
    }
}

fn automation_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Automation> {
    let session_policy: String = row.get(4)?;
    let mode_preset: String = row.get(5)?;
    let enabled: i64 = row.get(6)?;
    let missed_policy: String = row.get(10)?;
    Ok(Automation {
        id: row.get(0)?,
        name: row.get(1)?,
        cron: row.get(2)?,
        prompt: row.get(3)?,
        session_policy: SessionPolicy::parse(&session_policy).unwrap_or_default(),
        mode_preset,
        enabled: enabled != 0,
        created_at: row.get(7)?,
        last_fired_at: row.get(8)?,
        next_run_at: row.get(9)?,
        missed_policy: MissedPolicy::parse(&missed_policy).unwrap_or_default(),
    })
}

fn run_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AutomationRun> {
    let missed: i64 = row.get(9)?;
    let denied: i64 = row.get(10)?;
    Ok(AutomationRun {
        id: row.get(0)?,
        automation_id: row.get(1)?,
        fired_at: row.get(2)?,
        started_at: row.get(3)?,
        finished_at: row.get(4)?,
        status: row.get(5)?,
        session_id: row.get(6)?,
        task_id: row.get(7)?,
        error: row.get(8)?,
        missed_count: missed.max(0) as u64,
        denied_count: denied.max(0) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (tempfile::TempDir, AutomationStore) {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join(format!("{tag}.db"));
        let store = open_at(&path).expect("open store");
        (dir, store)
    }

    fn sample(id: &str) -> Automation {
        Automation {
            id: id.to_string(),
            name: "nightly-report".to_string(),
            cron: "0 3 * * *".to_string(),
            prompt: "汇总昨日进展".to_string(),
            session_policy: SessionPolicy::Shared,
            mode_preset: "plan".to_string(),
            enabled: true,
            created_at: now_iso(),
            last_fired_at: None,
            next_run_at: None,
            missed_policy: MissedPolicy::RunOnce,
        }
    }

    #[test]
    fn empty_db_migrates_to_v1_and_reinit_is_idempotent() {
        let (_dir, store) = temp_store("migrate");
        {
            let conn = store.lock_conn();
            let version: i64 = conn
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(version, 1, "空库迁移后 user_version 应为 1");
        }
        // 幂等：同一文件再开一次，无错、版本不变、已有数据保留。
        let a = sample("keep-1");
        store.upsert_automation(&a).expect("upsert");
        drop(store);
        // 目录由 TempDir 持有，直接按原路径重开。
        let path = _dir.path().join("migrate.db");
        let reopened = open_at(&path).expect("reopen");
        let version: i64 = reopened
            .lock_conn()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 1, "重复 init 不应推进版本");
        assert_eq!(reopened.list_automations().unwrap().len(), 1, "数据保留");
        // 连续两次 init 无重复列（列数恒定）。
        let cols: i64 = reopened
            .lock_conn()
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('automations')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(cols, 11);
    }

    #[test]
    fn corrupt_db_fails_with_diagnostic_error() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("corrupt.db");
        std::fs::write(&path, b"this is not a sqlite database at all").expect("write garbage");
        let err = open_at(&path).expect_err("损坏库必须报错");
        let msg = err.to_string();
        assert!(
            msg.contains("not a database") || msg.contains("file is not a database"),
            "错误应可诊断（sqlite not a database），实际: {msg}"
        );
    }

    #[test]
    fn automation_crud_roundtrip() {
        let (_dir, store) = temp_store("crud");
        let mut a = sample("a-1");
        a.session_policy = SessionPolicy::Fresh;
        a.missed_policy = MissedPolicy::Catchup;
        a.mode_preset = "auto".to_string();
        a.next_run_at = Some(now_iso());
        store.upsert_automation(&a).expect("insert");

        let got = store.get_automation("a-1").unwrap().expect("exists");
        assert_eq!(got, a, "roundtrip 应保真（含枚举字段）");

        let mut listed = store.list_automations().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed.remove(0).id, "a-1");

        // upsert 覆盖更新。
        let mut updated = a.clone();
        updated.name = "renamed".to_string();
        updated.enabled = false;
        store.upsert_automation(&updated).expect("update");
        let got = store.get_automation("a-1").unwrap().unwrap();
        assert_eq!(got.name, "renamed");
        assert!(!got.enabled);

        assert!(store.set_enabled("a-1", true).unwrap());
        assert!(store.get_automation("a-1").unwrap().unwrap().enabled);
        assert!(
            !store.set_enabled("missing", true).unwrap(),
            "不存在应返回 false"
        );

        assert!(store.delete_automation("a-1").unwrap());
        assert!(store.get_automation("a-1").unwrap().is_none());
        assert!(
            !store.delete_automation("a-1").unwrap(),
            "重复删除返回 false"
        );
    }

    #[test]
    fn run_lifecycle_and_orphan_recovery() {
        let (_dir, store) = temp_store("runs");
        store.upsert_automation(&sample("a-1")).expect("insert");

        // 落库先于执行：running 插入后立即有 active run。
        let run = AutomationRun {
            id: new_id(),
            automation_id: "a-1".to_string(),
            fired_at: now_iso(),
            started_at: Some(now_iso()),
            finished_at: None,
            status: "running".to_string(),
            session_id: None,
            task_id: None,
            error: None,
            missed_count: 3,
            denied_count: 0,
        };
        store.record_run(&run).expect("record");
        assert!(store.has_active_run("a-1").unwrap());

        // 终态收尾后不再是 active。
        store
            .finish_run(&run.id, "done", Some("sess-1"), None, 2)
            .expect("finish");
        assert!(!store.has_active_run("a-1").unwrap());

        let runs = store.list_runs("a-1", 10).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, "done");
        assert_eq!(runs[0].missed_count, 3, "missed 计数落库");
        assert_eq!(runs[0].denied_count, 2, "ask 拒绝计数落库");
        assert_eq!(runs[0].session_id.as_deref(), Some("sess-1"));
        assert!(runs[0].finished_at.is_some());

        // 模拟 crash：再来一条 running 孤儿，启动扫描标 interrupted。
        let orphan = AutomationRun {
            id: new_id(),
            automation_id: "a-1".to_string(),
            fired_at: now_iso(),
            started_at: Some(now_iso()),
            finished_at: None,
            status: "running".to_string(),
            session_id: None,
            task_id: None,
            error: None,
            missed_count: 0,
            denied_count: 0,
        };
        store.record_run(&orphan).expect("record orphan");
        let marked = store.mark_interrupted_orphans().expect("scan");
        assert_eq!(marked, 1);
        assert!(!store.has_active_run("a-1").unwrap());
        let runs = store.list_runs("a-1", 10).unwrap();
        assert_eq!(runs[0].status, "interrupted");
        assert!(runs[0].finished_at.is_some(), "interrupted 也要有终态时间");
    }

    #[test]
    fn record_run_and_advance_is_atomic() {
        let (_dir, store) = temp_store("atomic");
        store.upsert_automation(&sample("a-1")).expect("insert");
        let run = AutomationRun {
            id: new_id(),
            automation_id: "a-1".to_string(),
            fired_at: now_iso(),
            started_at: Some(now_iso()),
            finished_at: None,
            status: "running".to_string(),
            session_id: None,
            task_id: None,
            error: None,
            missed_count: 0,
            denied_count: 0,
        };
        store
            .record_run_and_advance(&run, &run.fired_at, Some("2098-01-01T00:00:00+00:00"))
            .expect("atomic record+advance");
        // run 已落库且为唯一 in-flight；指针已推进。
        assert!(store.has_active_run("a-1").unwrap());
        let a = store.get_automation("a-1").unwrap().unwrap();
        assert_eq!(a.next_run_at.as_deref(), Some("2098-01-01T00:00:00+00:00"));
        assert_eq!(a.last_fired_at.as_deref(), Some(run.fired_at.as_str()));
        assert_eq!(
            store.list_runs("a-1", 10).unwrap().len(),
            1,
            "恰好一行 run，不双记"
        );
    }

    #[test]
    fn resolve_automation_id_supports_unique_prefix() {
        let (_dir, store) = temp_store("resolve");
        let mut a = sample("aaaa1111-1111-1111-1111-111111111111");
        store.upsert_automation(&a).expect("insert");
        a.id = "bbbb2222-2222-2222-2222-222222222222".to_string();
        a.name = "other".to_string();
        store.upsert_automation(&a).expect("insert 2");

        // 全等匹配。
        assert_eq!(
            store
                .resolve_automation_id("aaaa1111-1111-1111-1111-111111111111")
                .unwrap(),
            Some(("aaaa1111-1111-1111-1111-111111111111".to_string(), false))
        );
        // 唯一前缀。
        assert_eq!(
            store.resolve_automation_id("aaaa").unwrap(),
            Some(("aaaa1111-1111-1111-1111-111111111111".to_string(), false))
        );
        // 歧义前缀（共享首字符 a/b 不重叠，用空串制造多匹配）。
        assert_eq!(
            store.resolve_automation_id("").unwrap().map(|(_, amb)| amb),
            Some(true)
        );
        // 未命中。
        assert_eq!(store.resolve_automation_id("zzzz").unwrap(), None);
    }

    #[test]
    fn list_due_and_next_wake_cover_enabled_only() {
        let (_dir, store) = temp_store("due");
        let mut past = sample("past");
        past.next_run_at = Some("2026-01-01T00:00:00+00:00".to_string());
        let mut future = sample("future");
        future.next_run_at = Some("2099-01-01T00:00:00+00:00".to_string());
        let mut disabled = sample("disabled");
        disabled.enabled = false;
        disabled.next_run_at = Some("2026-01-01T00:00:00+00:00".to_string());
        let mut no_schedule = sample("nosched");
        no_schedule.next_run_at = None;
        for a in [&past, &future, &disabled, &no_schedule] {
            store.upsert_automation(a).expect("insert");
        }

        let due = store.list_due("2026-06-01T00:00:00+00:00").unwrap();
        assert_eq!(due.len(), 1, "只包含 enabled 且 next_run_at <= now");
        assert_eq!(due[0].id, "past");

        let wake = store.next_wake().unwrap();
        // due 项（past，enabled）也在集合里，MIN 自然是它。
        assert_eq!(wake.as_deref(), Some("2026-01-01T00:00:00+00:00"));

        // 推进调度指针后到期集合随之变化。
        store
            .advance_schedule("past", Some(&now_iso()), Some("2098-01-01T00:00:00+00:00"))
            .expect("advance");
        assert!(store
            .list_due("2026-06-01T00:00:00+00:00")
            .unwrap()
            .is_empty());
        assert_eq!(
            store.next_wake().unwrap().as_deref(),
            Some("2098-01-01T00:00:00+00:00")
        );
    }

    #[test]
    fn policy_strings_roundtrip() {
        assert_eq!(MissedPolicy::default(), MissedPolicy::RunOnce);
        assert_eq!(SessionPolicy::default(), SessionPolicy::Shared);
        for (raw, expect) in [
            ("run_once", MissedPolicy::RunOnce),
            ("skip", MissedPolicy::Skip),
            ("catchup", MissedPolicy::Catchup),
        ] {
            assert_eq!(MissedPolicy::parse(raw), Some(expect));
            assert_eq!(expect.as_str(), raw);
        }
        assert_eq!(MissedPolicy::parse("bogus"), None);
        assert_eq!(SessionPolicy::parse("fresh"), Some(SessionPolicy::Fresh));
        assert_eq!(SessionPolicy::parse("bogus"), None);
    }
}
