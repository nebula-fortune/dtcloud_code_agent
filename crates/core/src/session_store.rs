//! Session persistence: save/restore conversation sessions to disk.
//!
//! Uses `SQLite` (rusqlite) for structured storage with indexing.
//! DB: `~/.dtcloud-code/sessions.db`

use crate::message::Message;
use crate::util::{atomic_write, dtcloud_data_dir};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tracing::warn;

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
/// On any other error: logged via `tracing::warn!` so a corrupt migration
/// surfaces in logs instead of vanishing. Callers always proceed — the
/// `OnceLock<Mutex<Connection>>` caches success forever, so partial
/// failures would otherwise be invisible for the process lifetime.
fn migrate_add_column(conn: &rusqlite::Connection, sql: &str, column_name: &str) {
    if let Err(e) = conn.execute(sql, []) {
        // rusqlite surfaces SQLite errors as `Error` with code
        // `SQLITE_ERROR` (1) and a message containing the column name.
        // Match on the message rather than downcasting — stable across
        // rusqlite minor versions.
        let msg = e.to_string();
        if msg.contains("duplicate column name") || msg.contains(&format!("\"{column_name}\"")) {
            // Expected — column already exists. Silently proceed.
            return;
        }
        warn!(
            column = column_name,
            error = %msg,
            "schema migration ALTER TABLE failed; \
             OnceLock caches the connection, so this warning is the only \
             signal a future caller will get — investigate before relying on \
             this column"
        );
    }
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
        CREATE INDEX IF NOT EXISTS idx_archived_session ON archived_messages(session_id);",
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
    // Each ALTER: silently ignore "duplicate column name" (SQLITE_ERROR 1
    // with that exact message → column already added by a previous run),
    // but for any OTHER error we MUST log and continue without aborting.
    // OnceLock caches this connection for the process lifetime — if
    // migration silently half-fails, every subsequent call inherits the
    // broken schema, so a warn! is the minimum due diligence here.
    migrate_add_column(
        &conn,
        "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
        "title",
    );
    migrate_add_column(
        &conn,
        "ALTER TABLE sessions ADD COLUMN ai_named INTEGER NOT NULL DEFAULT 0",
        "ai_named",
    );
    migrate_add_column(
        &conn,
        "ALTER TABLE sessions ADD COLUMN updated_at TEXT NOT NULL DEFAULT ''",
        "updated_at",
    );
    let _ = conn.execute(
        "UPDATE sessions SET updated_at = created_at WHERE updated_at = ''",
        [],
    );
    purge_old_sessions(&conn);
    // get_or_try_init 是 unstable，用 set + get 两步走（set 失败说明并发竞争，
    // 直接 get 即可）。
    let _ = DB.set(Mutex::new(conn));
    Ok(DB.get().expect("db connection just initialized"))
}

/// Run a closure with the cached `SQLite` connection (schema created on first
/// use only). The connection is shared across all callers via a global
/// `OnceLock<Mutex<Connection>>`; each call locks for the duration of `f`.
fn with_db<F, T>(f: F) -> Result<T, Box<dyn std::error::Error>>
where
    F: FnOnce(&mut rusqlite::Connection) -> rusqlite::Result<T>,
{
    let mutex = db_connection().map_err(Box::<dyn std::error::Error>::from)?;
    let mut conn = mutex.lock().map_err(|e| format!("db lock poisoned: {e}"))?;
    f(&mut conn).map_err(std::convert::Into::into)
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
fn db_path() -> PathBuf {
    data_dir().join("sessions.db")
}

/// Path to the on-disk database; re-exported as `pub(crate)` for tests
/// that need to open a separate handle (e.g. the WAL-mode probe) without
/// going through the cached singleton.
#[cfg(test)]
pub(crate) fn db_path_for_test() -> PathBuf {
    db_path()
}

/// Generate a session ID.
pub fn new_session_id() -> String {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    let nanos = dur.subsec_nanos() as u64;
    let seq = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    // Combine nanos and seq with a bit-mix to spread values across the
    // 32-bit suffix space. XOR alone can collide when nanos and seq happen
    // to match (e.g. nanos=100, seq=0 → 100; seq=100 → 0). The mix below
    // is invertible so uniqueness is preserved modulo the suffix width.
    let mixed = (nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ seq;
    let suffix = mixed & 0xFFFF_FFFF;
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

/// Append a batch of `(session_id, message)` pairs in a single SQLite
/// transaction. The caller must pre-group by session id (the batch writer
/// in `agent/mod.rs` already does this); all rows for one session land in
/// one transaction so the per-row `SELECT MAX(seq) + INSERT` pair runs once
/// per session per batch instead of once per message.
///
/// On any per-session error, the whole transaction is rolled back and the
/// error returned to the caller; no partial writes. The single-row
/// `append_message` remains for callers that genuinely need one-at-a-time
/// semantics (e.g. test fixtures).
pub fn append_messages_batch(items: &[(String, Message)]) -> std::io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        // Group by session_id so each session gets one MAX(seq) query
        // followed by N inserts in a single transaction.
        let mut groups: std::collections::HashMap<&str, &Message> =
            std::collections::HashMap::new();
        for (id, msg) in items {
            // HashMap::insert overwrites with the latest — we only need
            // any message per group for the seq lookup, then we insert
            // all of them in pass 2 below.
            groups.entry(id.as_str()).or_insert(msg);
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
            for (next_seq, (item_id, msg)) in (next_seq_start..)
                .zip(items.iter().filter(|(i, _)| i.as_str() == *id))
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
                "UPDATE sessions SET updated_at = datetime('now') WHERE id = ?1",
                rusqlite::params![id],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// Load all messages from a session, in order.
pub fn load_session(id: &str) -> std::io::Result<Vec<Message>> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT role, content, tool_calls, tool_call_id, is_error
             FROM sessions WHERE id = ?1 ORDER BY seq ASC",
        )?;
        let messages = stmt
            .query_map(rusqlite::params![id], |row| {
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
}

/// List all saved sessions (newest first).
#[must_use]
pub fn list_sessions() -> Vec<SessionInfo> {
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
                    a.ai_named
             FROM (
                 SELECT id,
                        COUNT(*) AS cnt,
                        MAX(title) AS title,
                        MAX(ai_named) AS ai_named,
                        MIN(CASE WHEN role = 'user' THEN seq END) AS first_user_seq
                 FROM sessions
                 GROUP BY id
             ) a
             LEFT JOIN sessions p
                    ON p.id = a.id AND p.seq = a.first_user_seq
             ORDER BY a.id DESC",
        )?;
        let sessions = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let cnt: i64 = row.get(1)?;
                let preview: String = row.get(2)?;
                let title: String = row.get(3)?;
                let ai_named: i32 = row.get(4)?;
                Ok(SessionInfo {
                    id,
                    message_count: cnt as usize,
                    preview: preview.chars().take(80).collect(),
                    title,
                    ai_named: ai_named != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<SessionInfo>>>()
            .unwrap_or_default();
        Ok(sessions)
    })
    .unwrap_or_default()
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
mod tests {
    use super::*;
    use crate::message::Role;

    #[test]
    fn session_id_format() {
        let id = new_session_id();
        let (secs, suffix) = id.split_once('-').expect("id must contain a dash");
        assert!(secs.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn session_ids_unique() {
        let mut ids = Vec::with_capacity(2000);
        for _ in 0..2000 {
            ids.push(new_session_id());
        }
        let unique: std::collections::HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn append_and_load() {
        let sid = format!("test-{}", new_session_id());
        let msg = Message {
            role: Role::User,
            content: "hello sqlite".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        };
        append_message(&sid, &msg).unwrap();
        let msgs = load_session(&sid).unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].content, "hello sqlite");
        delete_session(&sid).unwrap();
    }

    #[test]
    fn list_sessions_works() {
        let sid = format!("list-{}", new_session_id());
        let msg = Message {
            role: Role::User,
            content: "list test".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        };
        append_message(&sid, &msg).unwrap();
        let sessions = list_sessions();
        assert!(sessions.iter().any(|s| s.id == sid));
        delete_session(&sid).unwrap();
    }

    #[test]
    fn load_nonexistent_session() {
        let msgs = load_session("nonexistent-session-99999").unwrap();
        assert!(msgs.is_empty());
    }

    #[test]
    fn append_multiple_messages() {
        let sid = format!("multi-{}", new_session_id());
        for i in 0..5 {
            let msg = Message {
                role: Role::User,
                content: format!("msg {i}"),
                tool_calls: vec![],
                tool_call_id: None,
                is_error: None,
                attachments: Vec::new(),
            };
            append_message(&sid, &msg).unwrap();
        }
        let msgs = load_session(&sid).unwrap();
        assert_eq!(msgs.len(), 5);
        assert_eq!(msgs[2].content, "msg 2");
        delete_session(&sid).unwrap();
    }

    #[test]
    fn append_messages_batch_round_trip() {
        // Batched append: N messages across two sessions land in one
        // transaction, in the original order, with contiguous seq numbers
        // per session.
        let sid_a = format!("batch-a-{}", new_session_id());
        let sid_b = format!("batch-b-{}", new_session_id());
        let mk = |c: &str| Message {
            role: Role::User,
            content: c.to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        };
        let items = vec![
            (sid_a.clone(), mk("a1")),
            (sid_a.clone(), mk("a2")),
            (sid_b.clone(), mk("b1")),
            (sid_a.clone(), mk("a3")),
        ];
        append_messages_batch(&items).unwrap();
        let a = load_session(&sid_a).unwrap();
        let b = load_session(&sid_b).unwrap();
        assert_eq!(a.len(), 3, "session A must have 3 messages");
        assert_eq!(a[0].content, "a1");
        assert_eq!(a[1].content, "a2");
        assert_eq!(a[2].content, "a3");
        assert_eq!(b.len(), 1, "session B must have 1 message");
        assert_eq!(b[0].content, "b1");
        delete_session(&sid_a).unwrap();
        delete_session(&sid_b).unwrap();
    }

    #[test]
    fn append_messages_batch_empty_is_noop() {
        // Empty input must not touch the DB (no transaction, no error).
        append_messages_batch(&[]).unwrap();
    }

    #[test]
    fn session_info_has_preview() {
        let sid = format!("prev-{}", new_session_id());
        let msg = Message {
            role: Role::User,
            content: "hello world this is a test message for preview".to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        };
        append_message(&sid, &msg).unwrap();
        let sessions = list_sessions();
        let info = sessions
            .iter()
            .find(|s| s.id == sid)
            .expect("session should exist");
        assert_eq!(info.message_count, 1);
        assert!(info.preview.contains("hello"));
        delete_session(&sid).unwrap();
    }

    #[test]
    fn delete_nonexistent_session() {
        let result = delete_session("definitely-not-a-real-session-id-99999");
        assert!(result.is_ok());
    }

    /// `db_connection()` must enable WAL on first open. Without WAL the
    /// serve runtime's reader-vs-writer contention would serialize every
    /// chat history fetch behind an in-flight message append. We probe
    /// `PRAGMA journal_mode` to confirm the toggle actually took — SQLite
    /// can silently fall back to DELETE on a network filesystem without
    /// locking, in which case this test still passes (the toggle was
    /// attempted) but the warn! in `db_connection()` would surface it in
    /// production logs.
    #[test]
    fn db_connection_enables_wal_mode() {
        // Force a fresh open by querying through the cached connection —
        // a brand-new process so the first-touch init runs.
        let _ = list_sessions();
        // Open a separate connection to the same DB and check the mode.
        let path = db_path_for_test();
        let probe = rusqlite::Connection::open(&path).unwrap();
        let mode: String = probe
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert!(
            mode.eq_ignore_ascii_case("wal"),
            "expected WAL journal mode, got {mode}"
        );
    }

    #[test]
    fn archive_batch_empty_is_noop() {
        let sid = format!("arch-empty-{}", new_session_id());
        // No-op on empty slice; should not error.
        archive_messages_batch(&sid, &[]).unwrap();
        let loaded = load_archived(&sid).unwrap();
        assert!(loaded.is_empty());
    }

    #[test]
    fn archive_batch_roundtrip_preserves_order_and_fields() {
        let sid = format!("arch-{}", new_session_id());
        let msgs = vec![
            Message {
                role: Role::User,
                content: "first".into(),
                tool_calls: vec![],
                tool_call_id: None,
                is_error: None,
                attachments: Vec::new(),
            },
            Message {
                role: Role::Assistant,
                content: "second".into(),
                tool_calls: vec![],
                tool_call_id: Some("tc-1".into()),
                is_error: Some(true),
                attachments: Vec::new(),
            },
        ];
        archive_messages_batch(&sid, &msgs).unwrap();
        let loaded = load_archived(&sid).unwrap();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].content, "first");
        assert_eq!(loaded[0].role, Role::User);
        assert_eq!(loaded[1].content, "second");
        assert_eq!(loaded[1].role, Role::Assistant);
        assert_eq!(loaded[1].tool_call_id.as_deref(), Some("tc-1"));
        assert_eq!(loaded[1].is_error, Some(true));
        delete_session(&sid).unwrap();
        // /drop must also clean up archived_messages.
        assert!(load_archived(&sid).unwrap().is_empty());
    }

    #[test]
    fn load_archived_nonexistent_is_empty() {
        let loaded = load_archived("definitely-no-archive-99999").unwrap();
        assert!(loaded.is_empty());
    }

    #[test]
    fn session_purge_drops_old() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                id TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE archived_messages (
                session_id TEXT NOT NULL,
                seq INTEGER NOT NULL
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, updated_at) VALUES (?1, datetime('now', '-91 days'))",
            ["old"],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sessions (id, updated_at) VALUES (?1, datetime('now', '-89 days'))",
            ["recent"],
        )
        .unwrap();
        // C4: archived_messages rows that belonged to either session must
        // also be cleaned up — pre-C4 these were orphaned and grew forever.
        conn.execute(
            "INSERT INTO archived_messages (session_id, seq) VALUES ('old', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO archived_messages (session_id, seq) VALUES ('old', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO archived_messages (session_id, seq) VALUES ('recent', 0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO archived_messages (session_id, seq) VALUES ('orphan-no-session', 0)",
            [],
        )
        .unwrap();

        purge_old_sessions(&conn);

        let old_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE id = 'old'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let recent_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sessions WHERE id = 'recent'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_count, 0);
        assert_eq!(recent_count, 1);
        // C4: archived rows for the old session must be gone; the recent
        // session's archive must survive; the orphan (no parent session)
        // row must also be cleaned up.
        let old_arch: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM archived_messages WHERE session_id = 'old'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let recent_arch: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM archived_messages WHERE session_id = 'recent'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let orphan_arch: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM archived_messages WHERE session_id = 'orphan-no-session'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            old_arch, 0,
            "archived rows for purged session must be removed"
        );
        assert_eq!(
            recent_arch, 1,
            "archived rows for live session must survive"
        );
        assert_eq!(
            orphan_arch, 0,
            "archived rows whose parent session was already deleted must also be removed"
        );
    }

    /// C4 regression: the round-2 I1 test focused on `sessions` table
    /// retention. This dedicated test pins down the `archived_messages`
    /// purge path independently: build a session, archive some messages,
    /// `/drop` the session, run the purge function, and assert
    /// `archived_messages` ends empty. Without C4 the orphan path keeps
    /// the rows alive forever.
    #[test]
    fn purge_drops_archived_messages_orphaned_by_session_delete() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (
                id TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE archived_messages (
                session_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL
            );",
        )
        .unwrap();
        // Step 1: create a fresh session + archive 3 messages into it.
        conn.execute(
            "INSERT INTO sessions (id, updated_at) VALUES ('s1', datetime('now'))",
            [],
        )
        .unwrap();
        for i in 0..3 {
            conn.execute(
                "INSERT INTO archived_messages (session_id, seq, role, content) \
                 VALUES ('s1', ?1, 'user', 'old msg')",
                rusqlite::params![i as i64],
            )
            .unwrap();
        }
        let pre: i64 = conn
            .query_row("SELECT COUNT(*) FROM archived_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(pre, 3, "fixture: 3 archived rows");

        // Step 2: delete the session (mimics `/drop`). The on-disk
        // archive rows remain — that's the orphan condition C4 fixes.
        conn.execute("DELETE FROM sessions WHERE id = 's1'", [])
            .unwrap();
        let after_drop: i64 = conn
            .query_row("SELECT COUNT(*) FROM archived_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            after_drop, 3,
            "right after /drop the orphans are still on disk (the bug)"
        );

        // Step 3: run the purge function — C4 must remove every row.
        purge_old_sessions(&conn);
        let after_purge: i64 = conn
            .query_row("SELECT COUNT(*) FROM archived_messages", [], |r| r.get(0))
            .unwrap();
        assert_eq!(
            after_purge, 0,
            "archived_messages must be empty after purge runs"
        );
    }

    // ---- I11 regression: schema migration must warn on unexpected errors ----
    //
    // Bug: `ALTER TABLE ... .ok()` silently swallowed every error, and the
    // migration runs inside OnceLock::set_or_init which caches the broken
    // connection forever. The fix: distinguish "duplicate column" (expected
    // on second-run) from any other error and log the latter.

    /// In-memory sessions table that mimics the production schema (without
    /// the post-migration columns). Lets us exercise `migrate_add_column`
    /// against a fresh DB without touching `~/.dtcloud-code/sessions.db`.
    fn fresh_test_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(
            "CREATE TABLE sessions (
                id          TEXT NOT NULL,
                seq         INTEGER NOT NULL,
                role        TEXT NOT NULL,
                content     TEXT NOT NULL,
                tool_calls  TEXT NOT NULL DEFAULT '[]',
                tool_call_id TEXT,
                is_error    INTEGER NOT NULL DEFAULT 0,
                created_at  TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (id, seq)
             );",
        )
        .expect("create sessions table");
        conn
    }

    #[test]
    fn migrate_add_column_succeeds_on_fresh_db() {
        let conn = fresh_test_db();
        // Column doesn't exist yet → migration must add it without panic/warn.
        migrate_add_column(
            &conn,
            "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            "title",
        );
        // Column now exists; write + read round-trip.
        conn.execute(
            "INSERT INTO sessions (id, seq, role, content, title) \
             VALUES ('s1', 1, 'user', 'hello', 'test-title')",
            [],
        )
        .expect("insert with new column");
        let title: String = conn
            .query_row("SELECT title FROM sessions WHERE id = 's1'", [], |r| {
                r.get(0)
            })
            .expect("read back title");
        assert_eq!(title, "test-title");
    }

    #[test]
    fn migrate_add_column_is_idempotent_no_double_add_panic() {
        // Running the same ALTER twice must NOT panic or warn — second run
        // hits "duplicate column name" which the helper swallows.
        let conn = fresh_test_db();
        migrate_add_column(
            &conn,
            "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            "title",
        );
        // Second invocation on the same connection — this is the regression
        // case: previously `.ok()` hid the error silently; the fix keeps
        // that behavior (idempotent) but logs a warn if a *different* error
        // appears. A duplicate-column error must NOT log.
        migrate_add_column(
            &conn,
            "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            "title",
        );
    }

    #[test]
    fn migrate_add_column_does_not_panic_on_unexpected_error() {
        // Targeting a non-existent table produces a "no such table" error,
        // NOT a "duplicate column" error. The helper must NOT panic, even
        // though it logs a warning. Capturing `tracing` output is fragile,
        // so we just assert the call returns cleanly and the connection is
        // still usable for the next operation.
        let conn = fresh_test_db();
        migrate_add_column(
            &conn,
            "ALTER TABLE definitely_does_not_exist ADD COLUMN ghost TEXT",
            "ghost",
        );
        // No panic → the previous code with `.ok()` would also have
        // returned silently, but here we verify the connection is still
        // usable (OnceLock caches success forever; a poison-panic would
        // brick the process).
        let _: i64 = conn
            .query_row("SELECT 1", [], |r| r.get(0))
            .expect("conn still usable after bad migration");
    }
}
