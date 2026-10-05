//! SQLite 连接管理、schema 初始化/迁移与保留期清理。
//!
//! 生产路径：进程级单例连接（OnceLock 缓存，schema 仅首次初始化）。
//! 测试路径：线程局部路径注入 + per-path 连接缓存，绝不触碰真实用户库。

use crate::util::dtcloud_data_dir;
use std::path::PathBuf;
use std::sync::Mutex;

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
pub(super) fn migrate_add_column(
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

pub(super) fn purge_old_sessions(conn: &rusqlite::Connection) {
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
        );
        CREATE TABLE IF NOT EXISTS compaction_events (
            id            INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id    TEXT NOT NULL,
            folded_count  INTEGER NOT NULL,
            partition_len INTEGER NOT NULL,
            kept_count    INTEGER NOT NULL,
            summary       TEXT NOT NULL,
            tokens_before INTEGER,
            created_at    TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_compaction_session
            ON compaction_events(session_id);",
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
    // compaction_events.tokens_before：触发压缩时上下文的 prompt token 数
    //（NULL = 手动 /compact 或旧版本数据，无从得知）。用于调阈值与审计。
    migrate_add_column(
        conn,
        "ALTER TABLE compaction_events ADD COLUMN tokens_before INTEGER",
        "tokens_before",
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
pub(super) fn with_db<F, T>(f: F) -> Result<T, Box<dyn std::error::Error>>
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
pub(super) fn effective_db_path() -> PathBuf {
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
pub(super) fn data_dir() -> PathBuf {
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
