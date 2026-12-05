//! Session persistence: save/restore conversation sessions to disk.
//!
//! Uses `SQLite` (rusqlite) for structured storage with indexing.
//! DB: `~/.dtcloud-code/sessions.db`
//!
//! 模块划分：[`schema`]（连接/损坏自愈/迁移/保留期清理）、[`persistence`]（写路径）、
//! [`query`]（读路径）。本文件只做门面 re-export，公开 API 保持不变。

mod persistence;
mod query;
mod schema;

pub use persistence::{
    append_message, append_messages_batch, archive_messages_batch, branch_session,
    clear_turn_pending, delete_session, mark_turn_pending, new_session_id, pending_turn,
    resume_note, rewind_last_turn, rewrite_session, set_session_title, RewoundTurn,
};
pub use query::{
    earliest_session_epoch, last_session_epoch_for_prefix, list_compaction_events, list_sessions,
    load_archived, load_last_session, load_session, load_session_with_seq, record_compaction_event,
    save_last_session, session_exists, CompactionEvent, SessionInfo, StoredMessage,
};
pub use schema::isolation_notice;

#[cfg(test)]
mod tests;
