//! 会话持久化写路径：消息追加（单条/批量）、pending turn 标记、会话分支、
//! 标题、归档与删除。

use super::schema::with_db;
use crate::message::Message;
use rusqlite::OptionalExtension;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter to guarantee uniqueness within the same nanosecond.
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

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
        // updated_at 直接在 INSERT 时写入：`sessions` 是消息表（PK (id,seq)），
        // 旧实现的 `UPDATE ... WHERE id=?` 会把该会话所有消息行重写一遍，
        // 长会话下每次追加都是 O(消息数) 的写放大。读取方（list_sessions /
        // retention）用 MAX(updated_at)，单行写入即可得到同一语义。
        // 显式赋值也统一了新建库与迁移库（ALTER 的 DEFAULT ''）的差异。
        tx.execute(
            "INSERT INTO sessions (id, seq, role, content, tool_calls, tool_call_id, is_error, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, datetime('now'))",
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

/// `rewind_last_turn` 的结果：边界 user 消息的持久化序号与内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewoundTurn {
    /// 最后一条 user 行的 seq；回滚后新行从 `user_seq + 1` 重新取号。
    pub user_seq: i64,
    /// 边界 user 行的完整内容（重新生成时作为 turn 输入）。
    pub input: String,
}

/// 回滚到最后一条持久化 user 消息之后（「重新生成」的持久化语义）。
///
/// 保留 seq ≤ U 的全部行（content/seq/created_at 原样不动），删除 seq > U 的
/// assistant/tool 行；同一事务内 upsert `pending_turns`，回滚与 pending 一起
/// 落盘——若进程在重跑前崩溃，恢复提示仍能指向原任务。
///
/// 没有 tail 是合法状态（首轮就失败/取消，assistant 行尚未落库）：删除 0 行，
/// 调用方仍从 U 重跑，因此失败重试与成功重生成共用这一个入口。
///
/// 新行 seq 复用被删区间（从 U+1 起），不维护单调高水位：读取方每次都从
/// `/api/chat/history` 重新取序号，`branchable` 由服务端判定，不存在跨回滚
/// 的陈旧锚点；`rewrite_session` 的 `MAX(seq)+1` 续编是压缩场景的独立取舍。
///
/// 返回 `None` 表示会话没有 user 行（无从重生成）；SQL/IO 错误原样上抛。
pub fn rewind_last_turn(id: &str) -> std::io::Result<Option<RewoundTurn>> {
    if id.is_empty() {
        return Ok(None);
    }
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        let boundary: Option<(i64, String)> = tx
            .query_row(
                "SELECT seq, content FROM sessions
                 WHERE id = ?1 AND role = 'user'
                 ORDER BY seq DESC LIMIT 1",
                rusqlite::params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((user_seq, input)) = boundary else {
            return Ok(None);
        };
        tx.execute(
            "DELETE FROM sessions WHERE id = ?1 AND seq > ?2",
            rusqlite::params![id, user_seq],
        )?;
        // 与 turn 启动时的 mark_turn_pending 同形（截断 200 字符），
        // 但在同一事务内写入，消除「已删除 tail 但 pending 未落盘」的窗口。
        let snapshot: String = input.chars().take(200).collect();
        let started_at = chrono::Utc::now().to_rfc3339();
        tx.execute(
            "INSERT OR REPLACE INTO pending_turns (session_id, input, started_at)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![id, snapshot, started_at],
        )?;
        tx.commit()?;
        Ok(Some(RewoundTurn { user_seq, input }))
    })
    .map_err(|e| std::io::Error::other(e.to_string()))
}

/// 整体重写会话消息行（压缩投影落盘）。
///
/// 压缩不再只改内存：投影结果（kept + digest + tail）整体写回，`sessions`
/// 表从此代表「当前可见视图」——原件在 `archived_messages`、审计在
/// `compaction_events`，resume 直接加载投影，上下文不再「回弹」到压缩前。
///
/// 新 seq 从历史最大值之后续编（不重置为 1）：追加路径按 MAX(seq)+1 取号，
/// 保持单调可避免 UI 锚点/进行中会话被重编号干扰。单事务：删旧行→批量插。
pub fn rewrite_session(id: &str, msgs: &[Message]) -> std::io::Result<()> {
    if id.is_empty() {
        return Ok(());
    }
    with_db(|conn| {
        let tx = conn.unchecked_transaction()?;
        let base: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM sessions WHERE id = ?1",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .unwrap_or(0);
        // model 是会话级冗余列（append 时整表 UPDATE），重写前取当前值回填。
        let model: String = tx
            .query_row(
                "SELECT COALESCE((SELECT model FROM sessions WHERE id = ?1 LIMIT 1), '')",
                rusqlite::params![id],
                |row| row.get(0),
            )
            .unwrap_or_default();
        tx.execute("DELETE FROM sessions WHERE id = ?1", rusqlite::params![id])?;
        let mut stmt = tx.prepare(
            "INSERT INTO sessions (id, seq, role, content, tool_calls, tool_call_id, is_error, model)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for (i, msg) in msgs.iter().enumerate() {
            let tool_calls = serde_json::to_string(&msg.tool_calls).unwrap_or_default();
            let is_error = i32::from(msg.is_error.unwrap_or(false));
            let role_str = match msg.role {
                crate::message::Role::User => "user",
                crate::message::Role::Assistant => "assistant",
                crate::message::Role::Tool => "tool",
                crate::message::Role::System => "system",
            };
            stmt.execute(rusqlite::params![
                id,
                base + 1 + i as i64,
                role_str,
                &msg.content,
                &tool_calls,
                msg.tool_call_id.as_deref().unwrap_or(""),
                is_error,
                &model,
            ])?;
        }
        drop(stmt);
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
