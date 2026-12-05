//! SQLite 连接管理、损坏自检自愈、schema 初始化/迁移与保留期清理。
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

// ---- 损坏自检与自愈（Batch 6.4）-------------------------------------------
//
// sessions.db 是唯一持久化状态，磁盘写满/断电/文件系统错误都可能留下损坏
// 文件；旧行为是每次打开直接报错，CLI/TUI/serve 全部不可用，只能手工删库。
// 打开路径上先跑 PRAGMA integrity_check：确认损坏就把主库连同 -wal/-shm
// 改名备份（只改名不删除，保留现场），再重建空库。恢复只在「确认损坏」时
// 发生，天然一次性——重建后的完好库下次打开不会再进备份分支。

/// `PRAGMA integrity_check` 的健康结论。
///
/// 检测方式取舍：integrity_check 比 quick_check 多做「索引内容与表内容交叉
/// 校验 + NOT NULL/UNIQUE 复核」。quick_check 约省一半扫描时间，但会漏掉
/// 索引级损坏（页结构完好、内容错位）——那种库读起来不报错，查询却静默
/// 返回错误历史，且永不触发自愈。sessions.db 有 90 天保留期兜底，体积有
/// 界，且每次进程启动只查一次，全量校验的一次性开销可接受，故取
/// integrity_check（与对标实现 gemini-cli #29499 / Codex 0.161 的做法一致）。
enum DbHealth {
    Ok,
    /// 检测到损坏：status 非 ok，或 SQLite 直接以 CORRUPT/NOTADB 报错。
    Corrupt(String),
    /// 无法得出结论（忙锁、I/O 错误等瞬态原因）。这类失败不做恢复——把
    /// 「忙」误判成「损坏」会错杀健康库——原样报错，交给下次启动重试。
    Unavailable(String),
}

fn integrity_check(conn: &rusqlite::Connection) -> DbHealth {
    let status = conn.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0));
    match status {
        Ok(s) if s.eq_ignore_ascii_case("ok") => DbHealth::Ok,
        Ok(s) => DbHealth::Corrupt(s),
        Err(error) => {
            let reason = format!("integrity_check failed: {error}");
            let corrupt = matches!(
                &error,
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ffi::ErrorCode::DatabaseCorrupt
                        || f.code == rusqlite::ffi::ErrorCode::NotADatabase
            );
            if corrupt {
                DbHealth::Corrupt(reason)
            } else {
                DbHealth::Unavailable(reason)
            }
        }
    }
}

/// 在 `parent` 下为损坏主库选一个不冲突的备份基础名：
/// `<file_name>.corrupt-<ts>`；同一秒内再次损坏时以 `-<n>` 递增。主文件与
/// 两个 sidecar 的目标名都空闲才返回，保证恢复绝不覆盖任何既有备份
/// （「只改名不删除」的另一半：也不许同名顶替）。占用数超出上限属于
/// 现实不可达的异常，返回 Err 让恢复显式失败而不是冒险改名。
pub(super) fn pick_backup_base(
    parent: &std::path::Path,
    file_name: &str,
    ts: u64,
) -> Result<String, String> {
    for n in 0..100_000u64 {
        let base = if n == 0 {
            format!("{file_name}.corrupt-{ts}")
        } else {
            format!("{file_name}.corrupt-{ts}-{n}")
        };
        let free = !parent.join(&base).exists()
            && !parent.join(format!("{base}-wal")).exists()
            && !parent.join(format!("{base}-shm")).exists();
        if free {
            return Ok(base);
        }
    }
    Err(format!(
        "cannot find a free backup name for {file_name} (ts {ts}) under {}",
        parent.display()
    ))
}

/// 损坏自愈：把损坏主库连同 -wal/-shm 改名备份（只改名不删除，保留现场），
/// 腾空原路径后由调用方重新 `Connection::open` + `init_db` 得到全新空库。
/// 返回备份出的主文件路径。
///
/// 注意：只改名「改名时刻仍存在」的文件。SQLite 自己在打开无效主库时
/// 可能已先行吸收/删除 sidecar（0 页库 + 存在 -wal 时它会直接删，见
/// pager.c pagerOpenWalIfPresent），那部分内容本就无从抢救，不属本函数
/// 职责；本函数保证的是绝不删除、绝不同名顶替。
///
/// 改名顺序刻意先 sidecar 后主库：若中途崩溃，最坏状态是「损坏主库仍在
/// 原位、sidecar 已备份」，下次启动重走同一恢复流程即可收敛；反过来先改
/// 主库会留下孤儿 -wal，新库首次打开时可能把无关 WAL 帧应用进干净库。
/// 多进程同时恢复同一损坏库是现实中的窄竞态：改名是原子的，输家的改名
/// 全部落 NotFound（视为已备份）并继续重建，最坏情况是丢一份 sidecar
/// 备份，不产生半成品库。
pub(super) fn backup_corrupt_db(
    path: &std::path::Path,
    reason: &str,
) -> Result<std::path::PathBuf, String> {
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| format!("sessions db path has no file name: {}", path.display()))?;
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let base = pick_backup_base(parent, &file_name, ts)?;
    let backup_path = parent.join(&base);
    let rename = |from: &std::path::Path, to: std::path::PathBuf| -> Result<(), String> {
        match std::fs::rename(from, &to) {
            Ok(()) => Ok(()),
            // 源已被并发恢复进程搬走（或本就不存在）——视为已备份。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!(
                "backup rename {} -> {} failed: {e}",
                from.display(),
                to.display()
            )),
        }
    };
    rename(
        &path.with_file_name(format!("{file_name}-wal")),
        parent.join(format!("{base}-wal")),
    )?;
    rename(
        &path.with_file_name(format!("{file_name}-shm")),
        parent.join(format!("{base}-shm")),
    )?;
    // 主库改名 NotFound 说明另一进程已完成恢复，由它负责告警，这里不重发。
    let main_moved = match std::fs::rename(path, &backup_path) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => {
            return Err(format!(
                "backup rename {} -> {} failed: {e}",
                path.display(),
                backup_path.display()
            ))
        }
    };
    if main_moved {
        tracing::warn!(
            db = %path.display(),
            backup = %backup_path.display(),
            reason = %reason,
            "sessions.db failed integrity check; moved the corrupt file aside \
             (with -wal/-shm sidecars when present) and recreated an empty database"
        );
    }
    Ok(backup_path)
}

/// 打开 SQLite 连接并在首次使用前做损坏自检；确认损坏时执行
/// 「改名备份 + 腾空重建」自愈，返回一个可安全 `init_db` 的连接。
///
/// 本函数是同步阻塞 I/O（integrity_check 全库扫描 + 文件改名），与模块内
/// 其他 `with_db` 调用同一线程纪律：异步调用方一律经
/// `tokio::task::spawn_blocking` 进入（batcher flush、session_manager
/// revive、serve/cli 的 store 调用均已如此），恢复动作因此在
/// spawn_blocking 线程上完成，不会阻塞 async worker。
pub(super) fn open_with_recovery(path: &std::path::Path) -> Result<rusqlite::Connection, String> {
    let conn = rusqlite::Connection::open(path).map_err(|e| format!("open db failed: {e}"))?;
    // busy_timeout 提前到自检之前：integrity_check 需要读锁，其他进程短暂
    // 持锁时应等待而不是立刻报错；数值与 init_db 保持一致。
    conn.execute_batch("PRAGMA busy_timeout = 5000;")
        .map_err(|e| format!("PRAGMA busy_timeout failed: {e}"))?;
    match integrity_check(&conn) {
        DbHealth::Ok => Ok(conn),
        DbHealth::Unavailable(reason) => Err(reason),
        DbHealth::Corrupt(reason) => {
            // 先释放文件句柄：Windows 上打开中的文件不能改名。
            drop(conn);
            // 只对常规文件做「备份 + 重建」；目录等异常路径维持既有报错
            // 行为（把目录改名走既不安全也不属于本特性的职责）。
            if !path.is_file() {
                return Err(reason);
            }
            backup_corrupt_db(path, &reason)?;
            rusqlite::Connection::open(path)
                .map_err(|e| format!("reopen db after corruption recovery failed: {e}"))
        }
    }
}

/// 获取或创建全局缓存的 SQLite 连接（首次调用时初始化 schema）。
///
/// 仅在非测试构建中使用——测试构建下 `with_db` 走 `effective_db_path()`
/// 的临时库注入点，绝不会打开真实 `~/.dtcloud-code/sessions.db`。
#[cfg_attr(any(test, feature = "test-db-isolation"), allow(dead_code))]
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
    let conn = open_with_recovery(&db_path())?;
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
/// 测试构建下整个函数走另一条路（见下方测试注入点）：所有调用都被
/// 重定向到临时库，绝不触碰真实 `~/.dtcloud-code/sessions.db`。
pub(super) fn with_db<F, T>(f: F) -> Result<T, Box<dyn std::error::Error>>
where
    F: FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
{
    #[cfg(any(test, feature = "test-db-isolation"))]
    {
        let path = effective_db_path();
        let conn_arc = test_db_connection(&path).map_err(Box::<dyn std::error::Error>::from)?;
        let mut conn = conn_arc
            .lock()
            .map_err(|e| format!("db lock poisoned: {e}"))?;
        f(&mut conn).map_err(std::convert::Into::into)
    }
    #[cfg(not(any(test, feature = "test-db-isolation")))]
    {
        let mutex = db_connection().map_err(Box::<dyn std::error::Error>::from)?;
        let mut conn = mutex.lock().map_err(|e| format!("db lock poisoned: {e}"))?;
        f(&mut conn).map_err(std::convert::Into::into)
    }
}

/// 当前构建是否带会话库的测试隔离（见下方「测试注入点」）。
///
/// 生产构建恒为 `None`。返回 `Some` 的是 core 自己的单测，以及下游 crate 在
/// 测试构建里编出的产物：`cargo test` 把 dev-dependency 的 feature 统一给同一次
/// 构建的所有目标，其间编出的可执行文件同样不保存会话。可执行文件据此在
/// 终端里提示，免得有人直接运行它之后纳闷会话去哪了。
#[must_use]
pub fn isolation_notice() -> Option<&'static str> {
    if cfg!(any(test, feature = "test-db-isolation")) {
        Some(
            "warning: this binary was built with session-db test isolation \
             (dev-dependency feature unified by `cargo test`): sessions are NOT \
             persisted to ~/.dtcloud-code. Run `cargo build` for the normal binary.",
        )
    } else {
        None
    }
}

// ---- 测试注入点（cfg(test) 或 test-db-isolation feature）----------------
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
//
// `test-db-isolation` 让下游 crate 的测试也走这条隔离路径。`cfg(test)` 只在
// core 自己跑单测时成立：cli 等的测试把 core 当普通依赖编译，没有这个
// feature 就会直接打开真实的 `~/.dtcloud-code/sessions.db`。它只允许出现在
// dev-dependencies 里——resolver 2 下 dev-dep 的 feature 不会进 `cargo build`
// 与 release；挂在普通依赖上等于发布一个不保存会话的二进制。
#[cfg(any(test, feature = "test-db-isolation"))]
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

/// Resolve which DB file `with_db` should open in test builds (or under
/// `test-db-isolation`): the
/// thread-local per-test override if set, else the process-shared temp DB.
#[cfg(any(test, feature = "test-db-isolation"))]
pub(super) fn effective_db_path() -> PathBuf {
    TEST_DB_PATH
        .with(|p| p.borrow().clone())
        .unwrap_or_else(|| {
            static SHARED: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
            SHARED
                .get_or_init(|| {
                    // 不用 tempfile：本段在 `test-db-isolation` 下会被下游的
                    // 非 test 构建编译，那时没有 dev-dependency。目录名带 pid
                    // 和纳秒，并行的测试进程不会撞名。建目录失败也不 panic：
                    // 随后打开库会带着完整路径报错，测试照样失败且可诊断。
                    // 目录随进程留存：跨线程写者共享它，由系统的临时目录回收。
                    let nonce = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_nanos());
                    let dir = std::env::temp_dir().join(format!(
                        "dtcloud-code-test-sessions-{}-{nonce}",
                        std::process::id()
                    ));
                    let _ = std::fs::create_dir_all(&dir);
                    dir.join("sessions.db")
                })
                .clone()
        })
}

/// Per-path connection cache for test builds: one initialized connection
/// per temp DB, so schema/migrations run once per test DB (not per call)
/// while parallel tests on different paths never share a connection.
#[cfg(any(test, feature = "test-db-isolation"))]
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
    let conn = open_with_recovery(path)?;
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
#[cfg_attr(any(test, feature = "test-db-isolation"), allow(dead_code))]
fn db_path() -> PathBuf {
    data_dir().join("sessions.db")
}
