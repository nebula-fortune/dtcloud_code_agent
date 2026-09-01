//! Session persistence: save/restore conversation sessions to disk.
//!
//! Uses `SQLite` (rusqlite) for structured storage with indexing.
//! DB: `~/.dtcloud-code/sessions.db`

use crate::message::Message;
use crate::util::{atomic_write, dtcloud_data_dir};
use rusqlite::OptionalExtension;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Monotonic counter to guarantee uniqueness within the same nanosecond.
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 全局缓存的 SQLite 连接 + schema 初始化标记。
///
/// 之前每次 `with_db` 都 `Connection::open` + 跑 CREATE TABLE/ALTER，
/// 在 agent 的 hot loop（persist_message 每条消息一次）里开销很大。
/// 改为 OnceCell 缓存一个 Connection，schema 只在首次打开时初始化。
static DB: std::sync::OnceLock<Mutex<rusqlite::Connection>> = std::sync::OnceLock::new();
static DB_INIT: Mutex<()> = Mutex::new(());
const SESSION_RETENTION_DAYS: i64 = 90;

/// Run a single idempotent `ALTER TABLE ... ADD COLUMN` migration.
///
/// On success: no-op.
/// On "duplicate column name" error (column already added by an earlier
/// schema version): swallowed silently — expected.
/// On any other error: return it to the initializer. The connection must not
/// enter the process-wide cache with a partially migrated schema.
fn migrate_add_column(
    conn: &rusqlite::Connection,
    sql: &str,
    column_name: &str,
) -> Result<(), String> {
    if let Err(error) = conn.execute(sql, []) {
        // rusqlite surfaces SQLite errors as `Error` with code
        // `SQLITE_ERROR` (1) and a message containing the column name.
        // Match on the message rather than downcasting — stable across
        // rusqlite minor versions.
        let message = error.to_string();
        if message.contains("duplicate column name") {
            // Expected — column already exists. Silently proceed.
            return Ok(());
        }
        return Err(format!("add column {column_name} failed: {message}"));
    }
    Ok(())
}

fn purge_old_sessions(conn: &rusqlite::Connection) {
    let modifier = format!("-{SESSION_RETENTION_DAYS} days");
    let _ = conn.execute(
        "DELETE FROM sessions WHERE updated_at < datetime('now', ?1)",
        rusqlite::params![modifier],
    );
    // C4 fix: archived_messages (compaction history) used to be orphaned.
    // There is no FK on purpose — the schema is intentionally denormalized
    // so compaction can stay fast — but that means the row cleanup has to
    // happen here, mirroring the cascade that `delete_session` does for the
    // `/drop` path. We drop archived rows whose parent session is older
    // than the retention window, OR whose parent has already been deleted
    // (catches sessions that were `/drop`'d by hand before the retention
    // sweep ran).
    let _ = conn.execute(
        "DELETE FROM archived_messages
         WHERE session_id NOT IN (
             SELECT id FROM sessions WHERE updated_at >= datetime('now', ?1)
         )",
        rusqlite::params![modifier],
    );
    // Also catch the orphan tail: sessions that have already been deleted
    // (e.g. via `/drop`) but left their archived rows behind pre-C4.
    let _ = conn.execute(
        "DELETE FROM archived_messages
         WHERE session_id NOT IN (SELECT id FROM sessions)",
        [],
    );
}

/// 获取或创建全局缓存的 SQLite 连接（首次调用时初始化 schema）。
///
/// 仅在非测试构建中使用——测试构建下 `with_db` 走 `effective_db_path()`
/// 的临时库注入点，绝不会打开真实 `~/.dtcloud-code/sessions.db`。
#[cfg_attr(test, allow(dead_code))]
fn db_connection() -> Result<&'static Mutex<rusqlite::Connection>, String> {
    if let Some(m) = DB.get() {
        return Ok(m);
    }
    let _init_guard = DB_INIT
        .lock()
        .map_err(|e| format!("db init lock poisoned: {e}"))?;
    if let Some(m) = DB.get() {
        return Ok(m);
    }
    let conn = rusqlite::Connection::open(db_path()).map_err(|e| format!("open db failed: {e}"))?;
    init_db(&conn)?;
    // get_or_try_init 是 unstable，用 set + get 两步走（set 失败说明并发竞争，
    // 直接 get 即可）。
    let _ = DB.set(Mutex::new(conn));
    Ok(DB.get().expect("db connection just initialized"))
}

/// Initialize a freshly opened connection: WAL + busy_timeout pragmas,
/// schema, migrations, retention purge. Shared by the production singleton
/// (`db_connection`) and the test-only per-path connections so both run
/// exactly the same setup.
fn init_db(conn: &rusqlite::Connection) -> Result<(), String> {
    // Enable WAL (write-ahead log) journal mode. The default DELETE-mode
    // journal forces all readers to wait when a writer holds the lock; with
    // WAL, a single writer can proceed concurrently with readers, which
    // matters for the serve runtime where 32 browser tabs (each a session)
    // may be reading history while another tab is appending. The `-wal` and
    // `-shm` sidecar files appear next to `sessions.db`; SQLite manages
    // them automatically. Safe no-op if the file already exists in WAL mode
    // (PRAGMA journal_mode is idempotent).
    conn.execute_batch("PRAGMA journal_mode = WAL;")
        .map_err(|e| format!("PRAGMA journal_mode failed: {e}"))?;
    // Wait up to 5s for the write lock instead of failing instantly with
    // "database is locked". Multiple dtcode processes (TUI + serve + CLI)
    // share this file, and WAL still allows only one writer at a time;
    // rusqlite's default busy timeout is 0, so any cross-process write
    // collision used to surface as a hard error.
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(|e| format!("PRAGMA busy_timeout failed: {e}"))?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS sessions (
            id          TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            role        TEXT NOT NULL,
            content     TEXT NOT NULL,
            tool_calls  TEXT NOT NULL DEFAULT '[]',
            tool_call_id TEXT,
            is_error    INTEGER NOT NULL DEFAULT 0,
            created_at  TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at  TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_id ON sessions(id);
        CREATE TABLE IF NOT EXISTS archived_messages (
            session_id  TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            role        TEXT NOT NULL,
            content     TEXT NOT NULL,
            tool_calls  TEXT NOT NULL DEFAULT '[]',
            tool_call_id TEXT,
            is_error    INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (session_id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_archived_session ON archived_messages(session_id);
        CREATE TABLE IF NOT EXISTS pending_turns (
            session_id TEXT PRIMARY KEY,
            input      TEXT NOT NULL,
            started_at TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("init schema failed: {e}"))?;
    // Verify WAL actually took effect. `PRAGMA journal_mode` returns the
    // effective mode; if SQLite couldn't enable WAL (e.g. read-only mount,
    // network filesystem without locking) it silently falls back to
    // DELETE-mode and we want to surface that at startup, not on the first
    // concurrent read/write race.
    let mode: String = conn
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap_or_else(|_| "unknown".to_string());
    if mode.to_lowercase() != "wal" {
        tracing::warn!(
            journal_mode = %mode,
            "WAL not enabled; falling back. Concurrent reads may block on writes."
        );
    }
    // Schema migration: ADD COLUMN has no IF NOT EXISTS in SQLite — must
    // run each as a separate statement (execute_batch is atomic: if the
    // first fails the second never runs).
    //
    // Each ALTER silently ignores "duplicate column name" (the expected
    // idempotent case). Every other error aborts initialization so OnceLock
    // never caches a connection with a partially migrated schema.
    migrate_add_column(
        conn,
        "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
        "title",
    )?;
    migrate_add_column(
        conn,
        "ALTER TABLE sessions ADD COLUMN ai_named INTEGER NOT NULL DEFAULT 0",
        "ai_named",
    )?;
    migrate_add_column(
        conn,
        "ALTER TABLE sessions ADD COLUMN updated_at TEXT NOT NULL DEFAULT ''",
        "updated_at",
    )?;
    migrate_add_column(
        conn,
        "ALTER TABLE sessions ADD COLUMN model TEXT NOT NULL DEFAULT ''",
        "model",
    )?;
    conn.execute(
        "UPDATE sessions SET updated_at = created_at WHERE updated_at = ''",
        [],
    )
    .map_err(|error| format!("backfill sessions.updated_at failed: {error}"))?;
    purge_old_sessions(conn);
    Ok(())
}

/// Run a closure with the cached `SQLite` connection (schema created on first
/// use only). The connection is shared across all callers via a global
/// `OnceLock<Mutex<Connection>>`; each call locks for the duration of `f`.
///
/// 测试构建下整个函数走另一条路（见下方 cfg(test) 分支）：所有调用都被
/// 重定向到临时库，绝不触碰真实 `~/.dtcloud-code/sessions.db`。
fn with_db<F, T>(f: F) -> Result<T, Box<dyn std::error::Error>>
where
    F: FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
{
    #[cfg(test)]
    {
        let path = effective_db_path();
        let conn_arc = test_db_connection(&path).map_err(Box::<dyn std::error::Error>::from)?;
        let mut conn = conn_arc
            .lock()
            .map_err(|e| format!("db lock poisoned: {e}"))?;
        f(&mut conn).map_err(std::convert::Into::into)
    }
    #[cfg(not(test))]
    {
        let mutex = db_connection().map_err(Box::<dyn std::error::Error>::from)?;
        let mut conn = mutex.lock().map_err(|e| format!("db lock poisoned: {e}"))?;
        f(&mut conn).map_err(std::convert::Into::into)
    }
}

// ---- 测试注入点（仅 cfg(test)）-------------------------------------------
//
// 与 `util::home_dir_from` 的「纯函数注入」同一思路：不碰进程全局 env
// （并行测试共享 env，曾导致 util 测试 flaky），而是让测试显式指定路径。
// 两级解析：
// 1. 线程局部覆盖 `TEST_DB_PATH`——session_store 自己的测试各用一个
//    per-test TempDir，互不干扰（Rust 测试 harness 每测试一个线程）。
// 2. 进程级共享临时库——跨线程写者（batcher 的 `spawn_blocking` flush、
//    session_manager 的 revive）拿不到线程局部值，落到这个整个测试进程
//    共享的临时库；各测试本来就用唯一 session id，WAL + busy_timeout
//    保证并行安全。
// 两级都指向临时目录，因此测试进程没有任何路径能落到真实用户库。
#[cfg(test)]
thread_local! {
    static TEST_DB_PATH: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

/// Test-only: point this thread's session_store calls at `path`
/// (`None` restores the process-shared fallback). Used by the
/// per-test `TempDir` guard in `session_store::tests`.
#[cfg(test)]
pub(crate) fn set_test_db_path(path: Option<PathBuf>) {
    TEST_DB_PATH.with(|p| *p.borrow_mut() = path);
}

/// Resolve which DB file `with_db` should open under cfg(test): the
/// thread-local per-test override if set, else the process-shared temp DB.
#[cfg(test)]
fn effective_db_path() -> PathBuf {
    TEST_DB_PATH
        .with(|p| p.borrow().clone())
        .unwrap_or_else(|| {
            static SHARED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
            SHARED
                .get_or_init(|| {
                    let dir = tempfile::TempDir::new()
                        .expect("create shared test temp dir")
                        // Keep the dir for the rest of the process: every
                        // cross-thread test (batcher, session_manager) shares
                        // it; the OS reclaims it with the temp-dir hierarchy.
                        .keep();
                    dir.join("sessions.db")
                })
                .clone()
        })
}

/// Per-path connection cache for test builds: one initialized connection
/// per temp DB, so schema/migrations run once per test DB (not per call)
/// while parallel tests on different paths never share a connection.
#[cfg(test)]
fn test_db_connection(
    path: &std::path::Path,
) -> Result<std::sync::Arc<Mutex<rusqlite::Connection>>, String> {
    type TestConnection = std::sync::Arc<Mutex<rusqlite::Connection>>;
    type TestConnectionMap = std::collections::HashMap<PathBuf, TestConnection>;
    static CONNS: std::sync::OnceLock<Mutex<TestConnectionMap>> = std::sync::OnceLock::new();
    static INIT_LOCKS: std::sync::OnceLock<
        Mutex<std::collections::HashMap<PathBuf, std::sync::Arc<Mutex<()>>>>,
    > = std::sync::OnceLock::new();
    let map = CONNS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    {
        let guard = map
            .lock()
            .map_err(|e| format!("test db map poisoned: {e}"))?;
        if let Some(connection) = guard.get(path) {
            return Ok(connection.clone());
        }
    }

    let init_lock = {
        let locks = INIT_LOCKS.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
        let mut guard = locks
            .lock()
            .map_err(|e| format!("test db init-lock map poisoned: {e}"))?;
        guard
            .entry(path.to_path_buf())
            .or_insert_with(|| std::sync::Arc::new(Mutex::new(())))
            .clone()
    };
    let _init_guard = init_lock
        .lock()
        .map_err(|e| format!("test db init lock poisoned: {e}"))?;
    {
        let guard = map
            .lock()
            .map_err(|e| format!("test db map poisoned: {e}"))?;
        if let Some(connection) = guard.get(path) {
            return Ok(connection.clone());
        }
    }

    // 每个测试通常使用不同路径。打开数据库、设置 WAL 和执行迁移可能较慢，
    // 不能持有全局 map 锁，否则并行测试会在初始化阶段完全串行。同一路径
    // 由上面的细粒度锁保护，避免共享 fallback 库并发迁移时 SQLITE_BUSY。
    let conn = rusqlite::Connection::open(path).map_err(|e| format!("open test db failed: {e}"))?;
    init_db(&conn)?;
    let arc = std::sync::Arc::new(Mutex::new(conn));
    let mut guard = map
        .lock()
        .map_err(|e| format!("test db map poisoned: {e}"))?;
    Ok(guard
        .entry(path.to_path_buf())
        .or_insert_with(|| arc.clone())
        .clone())
}

/// Base data directory.
///
/// Resolves through [`crate::util::dtcloud_data_dir`]. On `$HOME` unset
/// the agent can't function (no writable sessions.db → can't record
/// any turns), so we panic with a clear message — same contract the
/// other data-dir call sites enforce via shared helper logic.
fn data_dir() -> PathBuf {
    match dtcloud_data_dir() {
        Some(dir) => {
            // Best-effort create the directory tree so callers don't have
            // to chase down ENOENT on the first sqlite open.
            let _ = std::fs::create_dir_all(&dir);
            dir
        }
        None => {
            panic!(
                "$HOME is unset; cannot determine where to store sessions.db. \
                 Set the HOME environment variable to a writable directory and retry."
            );
        }
    }
}

/// Path to the `SQLite` database.
///
/// 生产构建下结果与之前完全一致（`<data_dir>/sessions.db`）；测试构建
/// 中不被调用——`with_db` 走 `effective_db_path()` 注入点。
#[cfg_attr(test, allow(dead_code))]
fn db_path() -> PathBuf {
    data_dir().join("sessions.db")
}

/// Generate a session ID.
pub fn new_session_id() -> String {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let seq = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    // 32 位 suffix = 进程号（高 16 位）| 全局单调序号（低 16 位）。
    // - 同进程同秒：低 16 位 seq 单调 → 唯一（同一秒内 65535 个新会话内安全）。
    // - 跨进程：高 16 位 pid 区分，即使同秒同 seq 也不撞。
    // 历史实现用 nanos 混合，在"同秒大量生成"（如测试循环）时因 32 位
    // 截断 + 时钟精度问题存在生日悖论碰撞；seq 单调从根上消除同进程碰撞。
    let suffix = ((std::process::id() as u64 & 0xFFFF) << 16) | (seq & 0xFFFF);
    format!("{secs}-{suffix:08x}")
}

/// Append a message to a session.
pub fn append_message(id: &str, msg: &Message) -> std::io::Result<()> {
    let tool_calls = serde_json::to_string(&msg.tool_calls).unwrap_or_default();
    let is_error = i32::from(msg.is_error.unwrap_or(false));
    let role_str = match msg.role {
        crate::message::Role::User => "user",
        crate::message::Role::Assistant => "assistant",
        crate::message::Role::Tool => "tool",
        crate::message::Role::System => "system",
    };

    // 查 max(seq) + INSERT 合并到单次 with_db 调用（单连接单事务），
    // 消除原来两次独立 with_db 之间的 TOCTOU 竞态——并发 append_message
    // 时两个调用可能拿到相同的 seq 导致 PRIMARY KEY 冲突。
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        let max: Option<i64> = tx
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM sessions WHERE id = ?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        let seq = max.unwrap_or(1);
        tx.execute(
            "INSERT INTO sessions (id, seq, role, content, tool_calls, tool_call_id, is_error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                seq,
                role_str,
                &msg.content,
                &tool_calls,
                msg.tool_call_id.as_deref().unwrap_or(""),
                is_error,
            ],
        )?;
        tx.execute(
            "UPDATE sessions SET updated_at = datetime('now') WHERE id = ?1",
            rusqlite::params![id],
        )?;
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// 记录一个正在执行的 turn（会话级，INSERT OR REPLACE——同一会话的新 turn
/// 覆盖旧的 pending 标记）。turn 被中断/取消时**不**清除，供恢复时提示
/// “上一轮可能已执行部分操作”。正常完成的 turn 由调用方 `clear_turn_pending`。
pub fn mark_turn_pending(id: &str, input: &str, started_at: &str) -> std::io::Result<()> {
    with_db(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO pending_turns (session_id, input, started_at)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![id, input, started_at],
        )?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// 清除 pending 标记（turn 正常完成时调用）。
pub fn clear_turn_pending(id: &str) -> std::io::Result<()> {
    with_db(|conn| {
        conn.execute(
            "DELETE FROM pending_turns WHERE session_id = ?1",
            rusqlite::params![id],
        )?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// 读取 pending turn（输入 + 开始时间），无则 None。
/// 返回 `(input, started_at)`。
pub fn pending_turn(id: &str) -> std::io::Result<Option<(String, String)>> {
    let row: Option<(String, String)> = with_db(|conn| {
        let result = conn.query_row(
            "SELECT input, started_at FROM pending_turns WHERE session_id = ?1",
            rusqlite::params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        );
        match result {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(row)
}
/// 未完成 turn 的恢复提示文案（REPL /resume、serve /api/chat/resume、
/// desktop chat_resume_turn 三端共用）：注入为持久化 user 消息，模型
/// 恢复后先检查现状再决定继续。
#[must_use]
pub fn resume_note(input: &str, started_at: &str) -> String {
    format!(
        "[SYSTEM: 上一个 turn（开始于 {started_at}，输入：{input}）未完成（进程中断/取消），可能已执行部分工具调用。请先检查当前工作区与对话状态：改动若已部分生效，确认现状后继续；如有疑问，询问用户是否重试原任务。]"
    )
}

/// Append a batch of `(session_id, message, model)` tuples in a single SQLite
/// transaction. The caller must pre-group by session id (the batch writer
/// in `agent/mod.rs` already does this); all rows for one session land in
/// one transaction so the per-row `SELECT MAX(seq) + INSERT` pair runs once
/// per session per batch instead of once per message.
///
/// On any per-session error, the whole transaction is rolled back and the
/// error returned to the caller; no partial writes. The single-row
/// `append_message` remains for callers that genuinely need one-at-a-time
/// semantics (e.g. test fixtures).
pub fn append_messages_batch(items: &[(String, Message, String)]) -> std::io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        // Group by session_id so each session gets one MAX(seq) query
        // followed by N inserts in a single transaction.
        let mut groups: std::collections::HashMap<&str, (&Message, &str)> =
            std::collections::HashMap::new();
        for (id, msg, model) in items {
            // HashMap::insert overwrites with the latest — we only need
            // any message per group for the seq lookup, then we insert
            // all of them in pass 2 below.
            groups.insert(id.as_str(), (msg, model));
        }
        for id in groups.keys() {
            let max: Option<i64> = tx
                .query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM sessions WHERE id = ?1",
                    rusqlite::params![id],
                    |row| row.get(0),
                )
                .ok()
                .flatten();
            let next_seq_start = max.unwrap_or(1);
            for (next_seq, (item_id, msg, _)) in (next_seq_start..)
                .zip(items.iter().filter(|(i, _, _)| i.as_str() == *id))
            {
                let tool_calls = serde_json::to_string(&msg.tool_calls).unwrap_or_default();
                let is_error = i32::from(msg.is_error.unwrap_or(false));
                let role_str = match msg.role {
                    crate::message::Role::User => "user",
                    crate::message::Role::Assistant => "assistant",
                    crate::message::Role::Tool => "tool",
                    crate::message::Role::System => "system",
                };
                tx.execute(
                    "INSERT INTO sessions (id, seq, role, content, tool_calls, tool_call_id, is_error)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    rusqlite::params![
                        item_id,
                        next_seq,
                        role_str,
                        &msg.content,
                        &tool_calls,
                        msg.tool_call_id.as_deref().unwrap_or(""),
                        is_error,
                    ],
                )?;
            }
            tx.execute(
                "UPDATE sessions SET updated_at = datetime('now'), model = ?2 WHERE id = ?1",
                rusqlite::params![id, groups[id].1],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// 带持久化序号的会话消息，供历史定位和会话分支使用。
#[derive(Debug, Clone)]
pub struct StoredMessage {
    pub seq: i64,
    pub message: Message,
}

/// 加载会话消息及其稳定持久化序号。
pub fn load_session_with_seq(id: &str) -> std::io::Result<Vec<StoredMessage>> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT seq, role, content, tool_calls, tool_call_id, is_error
             FROM sessions WHERE id = ?1 ORDER BY seq ASC",
        )?;
        let messages = stmt
            .query_map(rusqlite::params![id], |row| {
                let seq: i64 = row.get(0)?;
                let role_str: String = row.get(1)?;
                let content: String = row.get(2)?;
                let tc_str: String = row.get(3)?;
                let tcid: String = row.get::<_, String>(4).unwrap_or_default();
                let err: i32 = row.get(5)?;

                let role = match role_str.as_str() {
                    "user" => crate::message::Role::User,
                    "assistant" => crate::message::Role::Assistant,
                    _ => crate::message::Role::Tool,
                };
                let tool_calls = serde_json::from_str(&tc_str).unwrap_or_default();
                let tool_call_id = if tcid.is_empty() { None } else { Some(tcid) };

                Ok(StoredMessage {
                    seq,
                    message: Message {
                        role,
                        content,
                        tool_calls,
                        tool_call_id,
                        is_error: Some(err != 0),
                        attachments: Vec::new(),
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<StoredMessage>>>()?;
        Ok(messages)
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
}

/// 按持久化顺序加载会话中的全部消息。
pub fn load_session(id: &str) -> std::io::Result<Vec<Message>> {
    load_session_with_seq(id)
        .map(|messages| messages.into_iter().map(|stored| stored.message).collect())
}

/// 从指定持久化消息创建独立会话，原会话保持不变。
pub fn branch_session(source_id: &str, through_seq: i64) -> std::io::Result<String> {
    if through_seq < 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "分支消息序号必须大于 0",
        ));
    }
    let target_id = new_session_id();
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        let boundary: Option<(String, String)> = tx
            .query_row(
                "SELECT role, tool_calls FROM sessions WHERE id = ?1 AND seq = ?2",
                rusqlite::params![source_id, through_seq],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((role, tool_calls)) = boundary else {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        };
        if role != "user" && role != "assistant" {
            return Err(rusqlite::Error::InvalidQuery);
        }
        if role == "assistant" && tool_calls != "[]" {
            return Err(rusqlite::Error::InvalidQuery);
        }
        let copied = tx.execute(
            "INSERT INTO sessions (
                 id, seq, role, content, tool_calls, tool_call_id, is_error,
                 created_at, updated_at, title, ai_named, model
             )
             SELECT ?1, seq, role, content, tool_calls, tool_call_id, is_error,
                    datetime('now'), datetime('now'),
                    CASE WHEN title = '' THEN '' ELSE title || ' · 分支' END,
                    ai_named, model
             FROM sessions
             WHERE id = ?2 AND seq <= ?3
             ORDER BY seq",
            rusqlite::params![target_id, source_id, through_seq],
        )?;
        if copied == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        tx.commit()?;
        Ok(())
    })
    .map_err(|error| match error.downcast_ref::<rusqlite::Error>() {
        Some(rusqlite::Error::QueryReturnedNoRows) => {
            std::io::Error::new(std::io::ErrorKind::NotFound, "源会话或分支消息不存在")
        }
        Some(rusqlite::Error::InvalidQuery) => std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "只能从完整的用户消息或助手回复创建分支",
        ),
        _ => std::io::Error::other(error.to_string()),
    })?;
    Ok(target_id)
}

/// Session metadata.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub message_count: usize,
    pub preview: String,
    /// AI-generated title, if any. Empty string = not yet titled.
    pub title: String,
    /// Whether this session has already been AI-named (prevents re-naming
    /// on reconnect/resume).
    pub ai_named: bool,
    /// 最近一次实际使用的模型。
    pub model: String,
    /// SQLite UTC 时间，格式为 YYYY-MM-DD HH:MM:SS。
    pub updated_at: String,
    /// 用户 turn 数，可作为恢复点序号。
    pub turn_count: usize,
    /// 最近一条用户消息，恢复会话前用于确认上下文位置。
    pub recovery_point: String,
}

/// List all saved sessions (newest first).
pub fn list_sessions() -> std::io::Result<Vec<SessionInfo>> {
    with_db(|conn| {
        // 单条聚合查询：一次 GROUP BY 算出消息数 / 标题 / ai_named 以及第一条
        // user 消息的 seq，再 self-join 取该条 content 作预览。从原来的 N 行 × 4
        // 个相关子查询 (O(N²)) 降到常数次扫描 (O(N))。title / ai_named 在同一
        // session 的所有行上取值一致（set_session_title 按 id 整体 UPDATE），
        // 故 MAX() 可安全取值。
        let mut stmt = conn.prepare(
            "SELECT a.id,
                    a.cnt,
                    COALESCE(p.content, '') AS preview,
                    a.title,
                    a.ai_named,
                    a.model,
                    a.updated_at,
                    a.turn_count,
                    COALESCE(r.content, '') AS recovery_point
             FROM (
                 SELECT id,
                        COUNT(*) AS cnt,
                        MAX(title) AS title,
                        MAX(ai_named) AS ai_named,
                        MAX(model) AS model,
                        MAX(updated_at) AS updated_at,
                        SUM(CASE WHEN role = 'user' THEN 1 ELSE 0 END) AS turn_count,
                        MIN(CASE WHEN role = 'user' THEN seq END) AS first_user_seq,
                        MAX(CASE WHEN role = 'user' THEN seq END) AS last_user_seq
                 FROM sessions
                 GROUP BY id
             ) a
             LEFT JOIN sessions p
                    ON p.id = a.id AND p.seq = a.first_user_seq
             LEFT JOIN sessions r
                    ON r.id = a.id AND r.seq = a.last_user_seq
             ORDER BY a.updated_at DESC, a.id DESC",
        )?;
        let sessions = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let cnt: i64 = row.get(1)?;
                let preview: String = row.get(2)?;
                let title: String = row.get(3)?;
                let ai_named: i32 = row.get(4)?;
                let model: String = row.get(5)?;
                let updated_at: String = row.get(6)?;
                let turn_count: i64 = row.get(7)?;
                let recovery_point: String = row.get(8)?;
                Ok(SessionInfo {
                    id,
                    message_count: cnt as usize,
                    preview: preview.chars().take(80).collect(),
                    title,
                    ai_named: ai_named != 0,
                    model,
                    updated_at,
                    turn_count: turn_count as usize,
                    recovery_point: recovery_point.chars().take(120).collect(),
                })
            })?
            .collect::<rusqlite::Result<Vec<SessionInfo>>>()?;
        Ok(sessions)
    })
    .map_err(|error| std::io::Error::other(error.to_string()))
}

/// 判断持久层是否存在指定会话，不加载完整消息历史。
pub fn session_exists(id: &str) -> std::io::Result<bool> {
    with_db(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 LIMIT 1)",
            rusqlite::params![id],
            |row| row.get::<_, i32>(0),
        )
    })
    .map(|exists| exists != 0)
    .map_err(|error| std::io::Error::other(error.to_string()))
}

/// Set the AI-generated title for a session. Idempotent.
pub fn set_session_title(id: &str, title: &str) -> std::io::Result<()> {
    with_db(|conn| {
        conn.execute(
            "UPDATE sessions SET title = ?1, ai_named = 1 WHERE id = ?2",
            rusqlite::params![title, id],
        )?;
        Ok(())
    })
    .map_err(|e: Box<dyn std::error::Error>| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// Archive a batch of messages (compacted-out) for a session into SQLite.
/// Replaces the legacy `.jsonl` file write in `compaction.rs::archive_messages`.
/// The messages are stored with their original 0-based index in `seq` so the
/// archive preserves intra-session ordering. Writes are batched in a single
/// transaction for atomicity.
pub fn archive_messages_batch(session_id: &str, messages: &[Message]) -> std::io::Result<()> {
    if messages.is_empty() {
        return Ok(());
    }
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        for (i, msg) in messages.iter().enumerate() {
            let tool_calls = serde_json::to_string(&msg.tool_calls).unwrap_or_default();
            let is_error = i32::from(msg.is_error.unwrap_or(false));
            let role_str = match msg.role {
                crate::message::Role::User => "user",
                crate::message::Role::Assistant => "assistant",
                crate::message::Role::Tool => "tool",
                crate::message::Role::System => "system",
            };
            tx.execute(
                "INSERT INTO archived_messages
                    (session_id, seq, role, content, tool_calls, tool_call_id, is_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    session_id,
                    i as i64,
                    role_str,
                    &msg.content,
                    &tool_calls,
                    msg.tool_call_id.as_deref().unwrap_or(""),
                    is_error,
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// Load all archived (compacted-out) messages for a session, oldest first.
/// Mirrors `load_session` but reads from `archived_messages`. Useful for
/// auditing what was dropped during compaction.
pub fn load_archived(session_id: &str) -> std::io::Result<Vec<Message>> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT role, content, tool_calls, tool_call_id, is_error
             FROM archived_messages WHERE session_id = ?1 ORDER BY seq ASC",
        )?;
        let messages = stmt
            .query_map(rusqlite::params![session_id], |row| {
                let role_str: String = row.get(0)?;
                let content: String = row.get(1)?;
                let tc_str: String = row.get(2)?;
                let tcid: String = row.get::<_, String>(3).unwrap_or_default();
                let err: i32 = row.get(4)?;

                let role = match role_str.as_str() {
                    "user" => crate::message::Role::User,
                    "assistant" => crate::message::Role::Assistant,
                    _ => crate::message::Role::Tool,
                };
                let tool_calls = serde_json::from_str(&tc_str).unwrap_or_default();
                let tool_call_id = if tcid.is_empty() { None } else { Some(tcid) };

                Ok(Message {
                    role,
                    content,
                    tool_calls,
                    tool_call_id,
                    is_error: Some(err != 0),
                    attachments: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<Vec<Message>>>()?;
        Ok(messages)
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
}

/// Delete a session.
pub fn delete_session(id: &str) -> std::io::Result<()> {
    with_db(|conn| {
        // Also remove any archived messages for this session so /drop fully
        // cleans up both the live and the compacted-out history.
        conn.execute(
            "DELETE FROM archived_messages WHERE session_id = ?1",
            rusqlite::params![id],
        )?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// Path to the per-project "last session" pointer. A single JSON file maps
/// canonicalized project roots → most-recent session id, so multiple projects
/// don't clobber each other and `dtcode` launched in a given directory can
/// always find the conversation that was last active there.
fn last_session_path() -> PathBuf {
    data_dir().join("last_session.json")
}

/// Record the most recent session for a project (typically the canonicalized
/// cwd). Idempotent and cheap (one small JSON file); safe to call after every
/// turn so the pointer tracks the active session even if the process is
/// killed mid-conversation. The message history itself is already persisted
/// in real time by [`append_message`] / `Agent::persist_message`; this file
/// only holds the "which session was I in" pointer.
///
/// Writes via [`crate::util::atomic_write`] (temp file + rename) so a crash
/// mid-write cannot leave `last_session.json` truncated to an empty file —
/// the user would then lose their session-resume pointer and the next
/// `dtcode` launch would have no conversation to resume. Mirrors the
/// same fix in `auth::save_store` (Bug C4).
pub fn save_last_session(project_key: &str, session_id: &str) -> std::io::Result<()> {
    let path = last_session_path();
    let mut map: std::collections::HashMap<String, String> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    map.insert(project_key.to_string(), session_id.to_string());
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let bytes =
        serde_json::to_vec_pretty(&map).map_err(|e| std::io::Error::other(e.to_string()))?;
    atomic_write(&path, &bytes)
}

/// Look up the most recent session id for a project, if any. Returns `None`
/// when there's no pointer file yet or this project has no recorded session.
#[must_use]
pub fn load_last_session(project_key: &str) -> Option<String> {
    let bytes = std::fs::read(last_session_path()).ok()?;
    let map: std::collections::HashMap<String, String> = serde_json::from_slice(&bytes).ok()?;
    map.get(project_key).cloned()
}

/// Look up the `created_at` of the most recent session whose id starts with
/// `id_prefix`, returned as seconds since the UNIX epoch. `None` if no such
/// session exists yet. 对标 MiMo `auto-dream.ts` querying `MAX(time_created)
/// WHERE title = 'Auto Distill'` — 本仓 `sessions` 表无 title 列,用 id
/// 前缀标识 auto 跑(见 `distill::AUTO_DISTILL_ID_PREFIX`).
///
/// `created_at` 是 SQLite `datetime('now')` 格式(UTC `YYYY-MM-DD HH:MM:SS`),
/// 我们用 `strftime('%s', created_at)` 转回 epoch 秒整返.
#[must_use]
pub fn last_session_epoch_for_prefix(id_prefix: &str) -> Option<i64> {
    with_db(|conn| {
        let epoch: Option<i64> = conn
            .query_row(
                "SELECT MAX(strftime('%s', created_at)) FROM sessions \
                 WHERE id LIKE ?1 || '%'",
                rusqlite::params![id_prefix],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        Ok(epoch)
    })
    .ok()
    .flatten()
}

/// Look up the `created_at` of the earliest session ever recorded, as
/// seconds since the UNIX epoch. `None` if the DB has no sessions. 对标
/// MiMo `shouldAutoRun` "first time ever" branch —— 用项目最早会话作
/// 项目起点判断是否值得首次 auto 跑.
#[must_use]
pub fn earliest_session_epoch() -> Option<i64> {
    with_db(|conn| {
        let epoch: Option<i64> = conn
            .query_row(
                "SELECT MIN(strftime('%s', created_at)) FROM sessions",
                [],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        Ok(epoch)
    })
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests;
