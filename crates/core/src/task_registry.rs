//! Task Registry: SQLite-backed task persistence for cross-process task chain.
//!
//! Manages the shared `~/.dtcode-task-queue/registry.db` that coordinates
//! task lifecycle across independent `dtcode` processes.

use chrono::DateTime;
use rusqlite::{Connection, Result};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

/// SQLite connection to the task registry database.
pub type RegistryConn = Connection;

/// A task record persisted in the task registry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub type_name: String,
    pub status: String,
    pub payload: String,
    pub parent_id: Option<String>,
    pub session_id: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

/// Open or create the task registry database with WAL mode enabled.
/// Creates the `tasks` table if it doesn't exist.
/// Uses `~/.dtcode-task-queue/registry.db` by default.
pub fn init_registry() -> Result<RegistryConn> {
    init_registry_at(
        crate::util::home_dir()
            .ok_or_else(|| {
                rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error {
                        code: rusqlite::ffi::ErrorCode::Unknown,
                        extended_code: 0,
                    },
                    // 统一走 util::home_dir（$HOME 优先，Windows 回退
                    // %USERPROFILE%）；不再依赖已废弃且行为漂移的
                    // std::env::home_dir。
                    Some("HOME/USERPROFILE not set".to_string()),
                )
            })?
            .join(".dtcode-task-queue")
            .join("registry.db"),
    )
}

/// Open or create the task registry at a specific path.
/// Used by tests to avoid concurrent access to the shared database.
pub fn init_registry_at(db_path: std::path::PathBuf) -> Result<RegistryConn> {
    use std::fs;
    let parent = db_path.parent().ok_or_else(|| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ffi::ErrorCode::Unknown,
                extended_code: 0,
            },
            Some(format!("db path has no parent dir: {}", db_path.display())),
        )
    })?;
    fs::create_dir_all(parent).map_err(|e| {
        rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ffi::ErrorCode::Unknown,
                extended_code: 0,
            },
            Some(format!("Failed to create task-queue dir: {e}")),
        )
    })?;
    // 任务队列目录 0700：任务 payload 含父会话上下文，同机其他用户不可读
    // （15.2a 安全加固；Windows 无此语义，跳过）。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }

    let conn = Connection::open(&db_path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            type TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            payload TEXT,
            parent_id TEXT,
            session_id TEXT,
            error TEXT,
            created_at TEXT NOT NULL,
            finished_at TEXT
        )",
    )?;
    Ok(conn)
}

/// Generate a UTC ISO-8601 timestamp string.
fn now_iso() -> String {
    let dt: DateTime<chrono::Utc> = SystemTime::now().into();
    dt.to_rfc3339()
}

/// Create or update a task record.
pub fn create_task(conn: &RegistryConn, task: &TaskRecord) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO tasks (id, type, status, payload, parent_id, session_id, error, created_at, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        (&task.id, &task.type_name, &task.status, &task.payload, &task.parent_id, &task.session_id, &task.error, &task.created_at, &task.finished_at),
    )?;
    Ok(())
}

/// Update the status of a task. Sets finished_at when status is a terminal state.
/// Terminal vocabulary: done / error / blocked / cancelled（v2 区分取消与失败）。
pub fn update_status(conn: &RegistryConn, task_id: &str, status: &str) -> Result<()> {
    if matches!(status, "done" | "error" | "blocked" | "cancelled") {
        let now = now_iso();
        conn.execute(
            "UPDATE tasks SET status = ?1, finished_at = ?2 WHERE id = ?3",
            (status, &now, task_id),
        )?;
    } else {
        conn.execute(
            "UPDATE tasks SET status = ?1 WHERE id = ?2",
            (status, task_id),
        )?;
    }
    Ok(())
}

/// Atomically claim a pending task: transitions status from `"pending"` to
/// `"running"` in a single `UPDATE ... WHERE status = 'pending'` statement.
///
/// Returns `true` when exactly one row was affected (this caller won the
/// claim), or `false` when the task was already claimed/running/terminal.
///
/// This collapses the old check-then-update (`get_task` + `update_status`)
/// into one atomic statement, eliminating the TOCTOU race in which two
/// processes (or duplicate inotify `Create` events) both observe `pending`
/// and double-fork `task-run`.
pub fn claim_task(conn: &RegistryConn, task_id: &str) -> Result<bool> {
    let rows = conn.execute(
        "UPDATE tasks SET status = 'running', finished_at = NULL WHERE id = ?1 AND status = 'pending'",
        (task_id,),
    )?;
    Ok(rows == 1)
}

/// Retrieve a task by ID.
pub fn get_task(conn: &RegistryConn, task_id: &str) -> Result<Option<TaskRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, type, status, payload, parent_id, session_id, error, created_at, finished_at FROM tasks WHERE id = ?1",
    )?;
    let mut rows = stmt.query([task_id])?;
    let row = match rows.next()? {
        Some(row) => row,
        None => return Ok(None),
    };
    Ok(Some(TaskRecord {
        id: row.get(0)?,
        type_name: row.get(1)?,
        status: row.get(2)?,
        payload: row.get(3)?,
        parent_id: row.get(4)?,
        session_id: row.get(5)?,
        error: row.get(6)?,
        created_at: row.get(7)?,
        finished_at: row.get(8)?,
    }))
}

/// List all tasks, optionally filtered by status.
pub fn list_tasks(conn: &RegistryConn, status: Option<&str>) -> Result<Vec<TaskRecord>> {
    let mut tasks = Vec::new();
    if let Some(s) = status {
        let mut stmt = conn.prepare(
            "SELECT id, type, status, payload, parent_id, session_id, error, created_at, finished_at FROM tasks WHERE status = ?1",
        )?;
        for row in stmt.query_map(rusqlite::params![s], |r| {
            Ok(TaskRecord {
                id: r.get(0)?,
                type_name: r.get(1)?,
                status: r.get(2)?,
                payload: r.get(3)?,
                parent_id: r.get(4)?,
                session_id: r.get(5)?,
                error: r.get(6)?,
                created_at: r.get(7)?,
                finished_at: r.get(8)?,
            })
        })? {
            tasks.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, type, status, payload, parent_id, session_id, error, created_at, finished_at FROM tasks",
        )?;
        for row in stmt.query_map([], |r| {
            Ok(TaskRecord {
                id: r.get(0)?,
                type_name: r.get(1)?,
                status: r.get(2)?,
                payload: r.get(3)?,
                parent_id: r.get(4)?,
                session_id: r.get(5)?,
                error: r.get(6)?,
                created_at: r.get(7)?,
                finished_at: r.get(8)?,
            })
        })? {
            tasks.push(row?);
        }
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_conn() -> RegistryConn {
        use tempfile::tempdir;
        let dir = tempdir().expect("temp dir");
        let path = dir.path().join("registry.db");
        // Hold dir alive by dropping it at end of conn scope
        init_registry_at(path).unwrap_or_else(|_| {
            // Fallback: if tempdir failed, use unique path with nanos
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let fallback = std::env::temp_dir().join(format!("task-reg-test-{unique}.db"));
            init_registry_at(fallback).expect("registry init")
        })
    }

    #[test]
    fn test_init_and_create_task() {
        let conn = test_conn();
        let task = TaskRecord {
            id: "test-001".to_string(),
            type_name: "install".to_string(),
            status: "pending".to_string(),
            payload: r#"{"task": "test payload"}"#.to_string(),
            parent_id: Some("parent-001".to_string()),
            session_id: None,
            error: None,
            created_at: now_iso(),
            finished_at: None,
        };
        create_task(&conn, &task).expect("create task");
        let fetched = get_task(&conn, "test-001").expect("get task");
        assert!(fetched.is_some());
        let t = fetched.unwrap();
        assert_eq!(t.id, "test-001");
        assert_eq!(t.status, "pending");
    }

    #[test]
    fn test_update_status_sets_finished_at() {
        let conn = test_conn();
        let task = TaskRecord {
            id: "test-002".to_string(),
            type_name: "install".to_string(),
            status: "pending".to_string(),
            payload: "".to_string(),
            parent_id: None,
            session_id: None,
            error: None,
            created_at: now_iso(),
            finished_at: None,
        };
        create_task(&conn, &task).expect("create task");
        update_status(&conn, "test-002", "running").expect("update");
        let t = get_task(&conn, "test-002").expect("get").unwrap();
        assert_eq!(t.status, "running");
        assert!(
            t.finished_at.is_none(),
            "running should not set finished_at"
        );

        update_status(&conn, "test-002", "done").expect("update");
        let t = get_task(&conn, "test-002").expect("get").unwrap();
        assert_eq!(t.status, "done");
        assert!(t.finished_at.is_some(), "done should set finished_at");
    }

    /// v2：cancelled 是终态（区别于 blocked/error），同样落 finished_at。
    /// 15.2b 之前跨进程取消只能靠 SIGINT，此前一律写 blocked——父侧
    /// 会误报「需要人工介入」。
    #[test]
    fn test_cancelled_is_terminal() {
        let conn = test_conn();
        let task = TaskRecord {
            id: "cancel-001".to_string(),
            type_name: "reviewer".to_string(),
            status: "running".to_string(),
            payload: "".to_string(),
            parent_id: None,
            session_id: None,
            error: None,
            created_at: now_iso(),
            finished_at: None,
        };
        create_task(&conn, &task).expect("create task");
        update_status(&conn, "cancel-001", "cancelled").expect("update");
        let t = get_task(&conn, "cancel-001").expect("get").unwrap();
        assert_eq!(t.status, "cancelled");
        assert!(t.finished_at.is_some(), "cancelled should set finished_at");
        // 已取消的任务不可再被认领。
        assert!(!claim_task(&conn, "cancel-001").expect("claim cancelled"));
    }

    #[test]
    fn test_claim_task_atomic() {
        let conn = test_conn();
        let mk = |id: &str, status: &str| TaskRecord {
            id: id.to_string(),
            type_name: "install".to_string(),
            status: status.to_string(),
            payload: "".to_string(),
            parent_id: None,
            session_id: None,
            error: None,
            created_at: now_iso(),
            finished_at: None,
        };

        create_task(&conn, &mk("claim-001", "pending")).expect("create pending");
        create_task(&conn, &mk("claim-002", "done")).expect("create done");

        // First claim on a pending task wins.
        assert!(claim_task(&conn, "claim-001").expect("claim 1"));
        assert_eq!(
            get_task(&conn, "claim-001").unwrap().unwrap().status,
            "running"
        );

        // Second claim on the same task loses (no longer pending).
        assert!(!claim_task(&conn, "claim-001").expect("claim 2"));

        // Claiming a terminal (done) task loses.
        assert!(!claim_task(&conn, "claim-002").expect("claim done"));

        // Claiming a non-existent task loses (no row affected).
        assert!(!claim_task(&conn, "nope").expect("claim missing"));
    }

    #[test]
    fn test_list_tasks_by_status() {
        let conn = test_conn();
        for i in 1..=3 {
            let task = TaskRecord {
                id: format!("list-{i:03}"),
                type_name: "install".to_string(),
                status: if i == 2 {
                    "done".to_string()
                } else {
                    "pending".to_string()
                },
                payload: "".to_string(),
                parent_id: None,
                session_id: None,
                error: None,
                created_at: now_iso(),
                finished_at: None,
            };
            create_task(&conn, &task).expect("create");
        }
        let all = list_tasks(&conn, None).expect("list all");
        assert_eq!(all.len(), 3);
        let done = list_tasks(&conn, Some("done")).expect("list done");
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].id, "list-002");
    }
}
