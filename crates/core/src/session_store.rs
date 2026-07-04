//! Session persistence: save/restore conversation sessions to disk.
//!
//! Uses `SQLite` (rusqlite) for structured storage with indexing.
//! DB: `~/.dtcloud-code/sessions.db`

use crate::message::Message;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter to guarantee uniqueness within the same nanosecond.
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Base data directory.
fn data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join(".dtcloud-code");
    std::fs::create_dir_all(&dir).ok();
    dir
}

/// Path to the `SQLite` database.
fn db_path() -> PathBuf {
    data_dir().join("sessions.db")
}

/// Run a closure with a fresh `SQLite` connection (schema created on first use).
fn with_db<F, T>(f: F) -> Result<T, Box<dyn std::error::Error>>
where
    F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
{
    let conn = rusqlite::Connection::open(db_path())?;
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
            PRIMARY KEY (id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_sessions_id ON sessions(id);
        -- Archived (compacted-out) messages. Written by compaction.rs when the
        -- context window fills and old turns are folded into a digest. Storing
        -- them in the same SQLite DB (instead of loose .jsonl files under
        -- ~/.dtcloud-code/archive/) gives us a single source of truth, indexed
        -- lookup by session id, and atomic transactions.
        CREATE TABLE IF NOT EXISTS archived_messages (
            session_id  TEXT NOT NULL,
            seq         INTEGER NOT NULL,
            role        TEXT NOT NULL,
            content     TEXT NOT NULL,
            tool_calls  TEXT NOT NULL DEFAULT '[]',
            tool_call_id TEXT,
            is_error    INTEGER NOT NULL DEFAULT 0,
            archived_at TEXT NOT NULL DEFAULT (datetime('now')),
            PRIMARY KEY (session_id, seq)
        );
        CREATE INDEX IF NOT EXISTS idx_archived_session ON archived_messages(session_id);",
    )?;
    f(&conn).map_err(std::convert::Into::into)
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

    let seq: i64 = with_db(|conn| {
        let max: Option<i64> = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM sessions WHERE id = ?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .ok()
            .flatten();
        Ok(max.unwrap_or(1))
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;

    with_db(|conn| {
        conn.execute(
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
        )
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
}

/// List all saved sessions (newest first).
#[must_use]
pub fn list_sessions() -> Vec<SessionInfo> {
    with_db(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, cnt, preview FROM (
                SELECT s.id,
                       (SELECT COUNT(*) FROM sessions WHERE id = s.id) AS cnt,
                       COALESCE((SELECT content FROM sessions WHERE id = s.id AND role = 'user' ORDER BY seq ASC LIMIT 1), '') AS preview
                FROM (SELECT DISTINCT id FROM sessions) s
            ) ORDER BY id DESC",
        )?;
        let sessions = stmt
            .query_map([], |row| {
                let id: String = row.get(0)?;
                let cnt: i64 = row.get(1)?;
                let preview: String = row.get(2)?;
                Ok(SessionInfo {
                    id,
                    message_count: cnt as usize,
                    preview: preview.chars().take(80).collect(),
                })
            })?
            .collect::<rusqlite::Result<Vec<SessionInfo>>>()
            .unwrap_or_default();
        Ok(sessions)
    })
    .unwrap_or_default()
}

/// Delete a session.
pub fn delete_session(id: &str) -> std::io::Result<()> {
    with_db(|conn| {
        // Also remove any archived messages for this session so /drop fully
        // cleans up both the live and the compacted-out history.
        conn.execute("DELETE FROM archived_messages WHERE session_id = ?1", rusqlite::params![id])?;
        conn.execute("DELETE FROM sessions WHERE id = ?1", rusqlite::params![id])?;
        Ok(())
    })
    .map_err(|e| std::io::Error::other(e.to_string()))?;
    Ok(())
}

/// Archive a batch of messages that were folded out by context compaction.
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
                })
            })?
            .collect::<rusqlite::Result<Vec<Message>>>()?;
        Ok(messages)
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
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
            };
            append_message(&sid, &msg).unwrap();
        }
        let msgs = load_session(&sid).unwrap();
        assert_eq!(msgs.len(), 5);
        assert_eq!(msgs[2].content, "msg 2");
        delete_session(&sid).unwrap();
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
            },
            Message {
                role: Role::Assistant,
                content: "second".into(),
                tool_calls: vec![],
                tool_call_id: Some("tc-1".into()),
                is_error: Some(true),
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
}
