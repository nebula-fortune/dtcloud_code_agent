//! 会话读取路径：历史加载、会话列表/存在性、归档读取与 last-session 指针。

use super::schema::{data_dir, with_db};
use crate::message::Message;
use crate::util::atomic_write;
use std::path::PathBuf;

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

/// Load all archived (compacted-out) messages for a session, oldest first.
/// Mirrors `load_session` but reads from `archived_messages`. Useful for
/// auditing what was dropped during compaction.
/// 单条压缩事件（journal 化的审计/回放锚点）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct CompactionEvent {
    pub id: i64,
    pub session_id: String,
    pub folded_count: i64,
    pub partition_len: i64,
    pub kept_count: i64,
    pub summary: String,
    /// 触发压缩时的 prompt token 数；NULL = 手动 /compact 或旧数据。
    pub tokens_before: Option<i64>,
    pub created_at: String,
}

/// 记录一次压缩事件（apply_plan 成功后调用；best-effort，失败只告警）。
pub fn record_compaction_event(
    session_id: &str,
    folded_count: usize,
    partition_len: usize,
    kept_count: usize,
    summary: &str,
    tokens_before: Option<u32>,
) -> std::io::Result<()> {
    super::schema::with_db(|conn| {
        conn.execute(
            "INSERT INTO compaction_events (session_id, folded_count, partition_len, kept_count, summary, tokens_before)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                session_id,
                folded_count as i64,
                partition_len as i64,
                kept_count as i64,
                summary,
                tokens_before
            ],
        )
        .map(|_| ())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
}

/// 查询某会话的全部压缩事件（时间正序）。
pub fn list_compaction_events(session_id: &str) -> std::io::Result<Vec<CompactionEvent>> {
    super::schema::with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, session_id, folded_count, partition_len, kept_count, summary, tokens_before, created_at
             FROM compaction_events WHERE session_id = ?1 ORDER BY id ASC",
        )?;
        let rows = stmt.query_map(rusqlite::params![session_id], |row| {
            Ok(CompactionEvent {
                id: row.get(0)?,
                session_id: row.get(1)?,
                folded_count: row.get(2)?,
                partition_len: row.get(3)?,
                kept_count: row.get(4)?,
                summary: row.get(5)?,
                tokens_before: row.get(6)?,
                created_at: row.get(7)?,
            })
        })?;
        rows.collect()
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
}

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
