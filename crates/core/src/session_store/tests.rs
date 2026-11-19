//! session_store 单元测试：会话追加/加载/列表/归档/清理/迁移。

use super::schema::{
    effective_db_path, migrate_add_column, open_with_recovery, pick_backup_base,
    purge_old_sessions, set_test_db_path,
};
use super::*;
use crate::message::{Message, Role};

/// Per-test 隔离库：把本测试线程的 session_store 调用指到一个新建
/// TempDir，drop 时还原为进程共享的临时库 fallback。Rust 测试 harness
/// 每个测试一个线程，线程局部注入让每个测试拿到私有库，并行安全，
/// 且任何路径都落不到真实 `~/.dtcloud-code/sessions.db`。
struct TestDb {
    _dir: tempfile::TempDir,
}

fn temp_db() -> TestDb {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    set_test_db_path(Some(dir.path().join("sessions.db")));
    TestDb { _dir: dir }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        set_test_db_path(None);
    }
}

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
    let _db = temp_db();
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
fn append_message_does_not_rewrite_existing_rows() {
    // 回归：append 曾用 `UPDATE sessions ... WHERE id=?` 重写整个会话的所有
    // 消息行（O(消息数) 写放大）。现在 updated_at 随单行 INSERT 写入，历史
    // 行的值必须保持不变。
    let _db = temp_db();
    let sid = format!("append-o1-{}", new_session_id());
    append_message(&sid, &Message::user("first")).unwrap();
    super::schema::with_db(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = '2000-01-01 00:00:00' WHERE id = ?1 AND seq = 1",
            rusqlite::params![sid],
        )?;
        Ok(())
    })
    .unwrap();

    append_message(&sid, &Message::user("second")).unwrap();

    let rows: Vec<(i64, String)> = super::schema::with_db(|conn| {
        let mut stmt =
            conn.prepare("SELECT seq, updated_at FROM sessions WHERE id = ?1 ORDER BY seq")?;
        let rows = stmt
            .query_map(rusqlite::params![sid], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].1, "2000-01-01 00:00:00",
        "旧行 updated_at 不应被追加操作重写"
    );
    assert!(
        !rows[1].1.is_empty(),
        "新行必须显式写入 updated_at（迁移库 ALTER DEFAULT '' 回归）"
    );

    let info = list_sessions()
        .unwrap()
        .into_iter()
        .find(|session| session.id == sid)
        .expect("session should be listed");
    assert_eq!(info.message_count, 2);
    assert!(!info.updated_at.is_empty());
    delete_session(&sid).unwrap();
}

#[test]
fn list_sessions_works() {
    let _db = temp_db();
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
    let sessions = list_sessions().unwrap();
    assert!(sessions.iter().any(|s| s.id == sid));
    delete_session(&sid).unwrap();
}

#[test]
fn load_nonexistent_session() {
    let _db = temp_db();
    let msgs = load_session("nonexistent-session-99999").unwrap();
    assert!(msgs.is_empty());
}

#[test]
fn session_exists_distinguishes_saved_and_unknown_ids() {
    let _db = temp_db();
    let sid = format!("exists-{}", new_session_id());
    append_message(&sid, &Message::user("saved")).unwrap();

    assert!(session_exists(&sid).unwrap());
    assert!(!session_exists("missing-session").unwrap());
}

#[test]
fn session_exists_propagates_storage_errors() {
    let dir = tempfile::TempDir::new().expect("create invalid test db path");
    set_test_db_path(Some(dir.path().to_path_buf()));
    let _reset = TestDb { _dir: dir };

    let error = session_exists("any-session").expect_err("directory cannot be opened as SQLite");
    assert!(!error.to_string().is_empty());
}

#[test]
fn list_sessions_propagates_storage_errors() {
    let dir = tempfile::TempDir::new().expect("create invalid test db path");
    set_test_db_path(Some(dir.path().to_path_buf()));
    let _reset = TestDb { _dir: dir };

    let error = list_sessions().expect_err("directory cannot be opened as SQLite");
    assert!(!error.to_string().is_empty());
}

#[test]
fn branch_session_copies_prefix_without_mutating_source() {
    let _db = temp_db();
    let source = format!("branch-source-{}", new_session_id());
    append_message(&source, &Message::user("第一轮")).unwrap();
    append_message(&source, &Message::assistant("第一轮回复")).unwrap();
    append_message(&source, &Message::user("第二轮")).unwrap();
    append_message(&source, &Message::assistant("第二轮回复")).unwrap();

    let stored = load_session_with_seq(&source).unwrap();
    let target = branch_session(&source, stored[2].seq).unwrap();

    let source_messages = load_session(&source).unwrap();
    let target_messages = load_session(&target).unwrap();
    assert_eq!(source_messages.len(), 4);
    assert_eq!(target_messages.len(), 3);
    assert_eq!(target_messages[2].content, "第二轮");
    assert_ne!(source, target);
    delete_session(&source).unwrap();
    delete_session(&target).unwrap();
}

#[test]
fn branch_session_rejects_unknown_boundary() {
    let _db = temp_db();
    let source = format!("branch-missing-{}", new_session_id());
    append_message(&source, &Message::user("存在的消息")).unwrap();

    let error = branch_session(&source, 999).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
    assert_eq!(load_session(&source).unwrap().len(), 1);
    delete_session(&source).unwrap();
}

#[test]
fn branch_session_rejects_incomplete_tool_call_boundary() {
    let _db = temp_db();
    let source = format!("branch-tool-{}", new_session_id());
    let mut assistant = Message::assistant("");
    assistant.tool_calls.push(crate::message::ToolCall {
        id: "call-1".to_string(),
        name: "read_file".to_string(),
        arguments: "{}".to_string(),
    });
    append_message(&source, &assistant).unwrap();

    let error = branch_session(&source, 1).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    delete_session(&source).unwrap();
}

#[test]
fn append_multiple_messages() {
    let _db = temp_db();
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
    let _db = temp_db();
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
        (sid_a.clone(), mk("a1"), "model-a".to_string()),
        (sid_a.clone(), mk("a2"), "model-a".to_string()),
        (sid_b.clone(), mk("b1"), "model-b".to_string()),
        (sid_a.clone(), mk("a3"), "model-a-new".to_string()),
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
    let sessions = list_sessions().unwrap();
    let a_info = sessions.iter().find(|session| session.id == sid_a).unwrap();
    assert_eq!(a_info.model, "model-a-new");
    assert_eq!(a_info.turn_count, 3);
    assert_eq!(a_info.recovery_point, "a3");
    assert!(!a_info.updated_at.is_empty());
    delete_session(&sid_a).unwrap();
    delete_session(&sid_b).unwrap();
}

#[test]
fn append_messages_batch_empty_is_noop() {
    // Empty input must not touch the DB (no transaction, no error).
    let _db = temp_db();
    append_messages_batch(&[]).unwrap();
}

#[test]
fn session_info_has_preview() {
    let _db = temp_db();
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
    let sessions = list_sessions().unwrap();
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
    let _db = temp_db();
    let result = delete_session("definitely-not-a-real-session-id-99999");
    assert!(result.is_ok());
}

/// First open must enable WAL (via `init_db`). Without WAL the
/// serve runtime's reader-vs-writer contention would serialize every
/// chat history fetch behind an in-flight message append. We probe
/// `PRAGMA journal_mode` to confirm the toggle actually took — SQLite
/// can silently fall back to DELETE on a network filesystem without
/// locking, in which case this test still passes (the toggle was
/// attempted) but the warn! in `init_db()` would surface it in
/// production logs.
#[test]
fn db_connection_enables_wal_mode() {
    let _db = temp_db();
    // Force the first open through with_db → init_db runs on the
    // per-test temp DB.
    let _ = list_sessions().unwrap();
    // Open a separate connection to the same DB file and check the mode
    // (WAL is a persistent property of the DB file, so a fresh probe
    // connection sees it too).
    let path = effective_db_path();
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
    let _db = temp_db();
    let sid = format!("arch-empty-{}", new_session_id());
    // No-op on empty slice; should not error.
    archive_messages_batch(&sid, &[]).unwrap();
    let loaded = load_archived(&sid).unwrap();
    assert!(loaded.is_empty());
}

#[test]
fn archive_batch_roundtrip_preserves_order_and_fields() {
    let _db = temp_db();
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
    let _db = temp_db();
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

// ---- I11 regression: schema migration must propagate unexpected errors ----
//
// Bug: `ALTER TABLE ... .ok()` silently swallowed every error, and the
// migration runs inside OnceLock::set_or_init which caches the broken
// connection forever. The fix distinguishes "duplicate column" (expected
// on second-run) from any other error and aborts initialization for the latter.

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
    )
    .expect("add title column");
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
fn migrate_add_column_is_idempotent() {
    // Running the same ALTER twice must succeed — second run
    // hits "duplicate column name" which the helper swallows.
    let conn = fresh_test_db();
    migrate_add_column(
        &conn,
        "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
        "title",
    )
    .expect("first migration succeeds");
    // Second invocation on the same connection — this is the regression
    // case: a duplicate-column error remains a successful no-op.
    migrate_add_column(
        &conn,
        "ALTER TABLE sessions ADD COLUMN title TEXT NOT NULL DEFAULT ''",
        "title",
    )
    .expect("duplicate migration is idempotent");
}

#[test]
fn migrate_add_column_propagates_unexpected_error() {
    // Targeting a non-existent table produces a "no such table" error,
    // NOT a "duplicate column" error. Initialization must fail rather than
    // caching a connection with an incomplete schema.
    let conn = fresh_test_db();
    let error = migrate_add_column(
        &conn,
        "ALTER TABLE definitely_does_not_exist ADD COLUMN ghost TEXT",
        "ghost",
    )
    .expect_err("unexpected migration errors must propagate");
    assert!(error.contains("ghost"));
    assert!(error.contains("no such table"));
}

#[test]
fn pending_turn_roundtrip_and_clear() {
    let _db = temp_db();
    assert!(pending_turn("s-pending-1").unwrap().is_none());
    mark_turn_pending("s-pending-1", "fix the bug", "2026-08-25T00:00:00+08:00").unwrap();
    let (input, started_at) = pending_turn("s-pending-1")
        .unwrap()
        .expect("pending must exist");
    assert_eq!(input, "fix the bug");
    assert_eq!(started_at, "2026-08-25T00:00:00+08:00");
    // 同会话新 turn 覆盖旧标记。
    mark_turn_pending("s-pending-1", "second attempt", "2026-08-25T00:01:00+08:00").unwrap();
    let (input, _) = pending_turn("s-pending-1")
        .unwrap()
        .expect("overwritten pending");
    assert_eq!(input, "second attempt");
    // clear 后消失。
    clear_turn_pending("s-pending-1").unwrap();
    assert!(pending_turn("s-pending-1").unwrap().is_none());
}

#[test]
fn pending_turn_is_scoped_per_session() {
    let _db = temp_db();
    mark_turn_pending("s-a", "task a", "now").unwrap();
    assert!(pending_turn("s-b").unwrap().is_none());
    clear_turn_pending("s-b").unwrap(); // 清不存在的会话是 no-op
    assert!(pending_turn("s-a").unwrap().is_some());
}

#[test]
fn resume_note_contains_context() {
    let note = super::resume_note("修复登录 bug", "2026-09-02T10:00:00Z");
    assert!(note.starts_with("[SYSTEM:"), "{note}");
    assert!(note.contains("修复登录 bug"));
    assert!(note.contains("2026-09-02T10:00:00Z"));
    assert!(note.contains("未完成"));
    assert!(note.ends_with("]"));
}

// ── compaction journal（omp 吸收）──

#[test]
fn compaction_event_record_and_list_roundtrip() {
    let sid = format!("journal-test-{}", std::process::id());
    crate::session_store::record_compaction_event(
        &sid,
        12,
        40,
        28,
        "summarized 12 messages",
        Some(81_920),
    )
    .unwrap();
    crate::session_store::record_compaction_event(&sid, 8, 52, 44, "second fold", None).unwrap();
    let events = crate::session_store::list_compaction_events(&sid).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].folded_count, 12);
    assert_eq!(events[0].partition_len, 40);
    assert_eq!(events[0].summary, "summarized 12 messages");
    assert_eq!(events[0].tokens_before, Some(81_920));
    assert_eq!(events[1].tokens_before, None);
    assert_eq!(events[1].folded_count, 8);
    // 时间正序（自增 id）。
    assert!(events[0].id < events[1].id);
    // 其他会话查不到。
    let other = crate::session_store::list_compaction_events("no-such-session").unwrap();
    assert!(other.is_empty());
}

/// 压缩投影必须落盘：apply_plan 之后 `load_session` 读到的就是压缩后
/// 视图（digest 在、被折叠内容不在、kept 原样在），seq 从历史最大值之后
/// 续编保持单调——resume 不再「回弹」到压缩前上下文。
#[tokio::test]
async fn apply_plan_persists_projection_and_resume_sees_compacted_view() {
    use crate::compaction::{apply_plan, plan_and_archive, CompactionConfig};
    use crate::message::{Message, Role};
    use crate::session::Session;
    let sid = format!("projection-test-{}", std::process::id());
    let mk = |r: Role, c: &str| Message {
        role: r,
        content: c.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        is_error: None,
        attachments: Vec::new(),
    };
    // 8 条持久化消息（1 system + 7 轮），与内存会话一致。
    let rows = vec![
        mk(Role::System, "sys"),
        mk(Role::User, "q1"),
        mk(Role::Assistant, "foldable a"),
        mk(Role::Tool, "foldable t"),
        mk(Role::User, "q2"),
        mk(Role::Assistant, "old a2"),
        mk(Role::User, "q3"),
        mk(Role::Assistant, "recent"),
    ];
    for m in &rows {
        crate::session_store::append_message(&sid, m).unwrap();
    }
    let cfg = CompactionConfig {
        context_window: 1,
        compact_ratio: 0.0,
        archive_dir: std::env::temp_dir().join("projection-test-archive"),
        max_summary_tokens: 100,
        keep_recent: 2,
    };
    let mut session = Session::from_messages(rows.clone());
    let plan = plan_and_archive(&session, &cfg, Some(&sid))
        .await
        .unwrap()
        .expect("something to fold");
    let folded = apply_plan(&mut session, &plan, "S".into(), Some(&sid), Some(1000)).await;
    assert!(folded > 0, "expected folded messages, got {folded}");

    let persisted = crate::session_store::load_session(&sid).unwrap();
    let joined = persisted
        .iter()
        .map(|m| m.content.as_str())
        .collect::<Vec<_>>()
        .join(
            "
",
        );
    assert!(joined.contains("[Compacted folded="), "digest persisted");
    assert!(
        !joined.contains("foldable a"),
        "folded content must be gone from the view"
    );
    assert!(
        joined.contains("q1") && joined.contains("q3"),
        "user turns kept verbatim"
    );
    // seq 单调且全部大于历史最大值（8）——重写不重置编号。
    let with_seq = crate::session_store::load_session_with_seq(&sid).unwrap();
    assert_eq!(with_seq.len(), persisted.len());
    for w in &with_seq {
        assert!(
            w.seq > 8,
            "rewritten seq must continue after historical max, got {}",
            w.seq
        );
    }
    let _ = crate::session_store::delete_session(&sid);
}

/// rewrite_session 的 seq 续编语义：新行 seq 从历史最大值之后开始。
#[test]
fn rewrite_session_continues_seqs_after_historical_max() {
    use crate::message::{Message, Role};
    let sid = format!("rewrite-seq-test-{}", std::process::id());
    let mk = |r: Role, c: &str| Message {
        role: r,
        content: c.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        is_error: None,
        attachments: Vec::new(),
    };
    for m in [
        mk(Role::System, "sys"),
        mk(Role::User, "a"),
        mk(Role::User, "b"),
    ] {
        crate::session_store::append_message(&sid, &m).unwrap();
    }
    crate::session_store::rewrite_session(&sid, &[mk(Role::System, "sys"), mk(Role::User, "z")])
        .unwrap();
    let rows = crate::session_store::load_session_with_seq(&sid).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows[0].seq, 4,
        "first rewritten row continues after max seq 3"
    );
    assert_eq!(rows[1].seq, 5);
    assert_eq!(rows[1].message.content, "z");
    let _ = crate::session_store::delete_session(&sid);
}

#[tokio::test]
async fn apply_plan_digest_carries_anchor_and_records_event() {
    use crate::compaction::{apply_plan, CompactionPlan};
    use crate::message::{Message, Role};
    use crate::session::Session;
    let sid = format!("apply-plan-test-{}", std::process::id());
    let mk = |r: Role, c: &str| Message {
        role: r,
        content: c.to_string(),
        tool_calls: Vec::new(),
        tool_call_id: None,
        is_error: None,
        attachments: Vec::new(),
    };
    let mut session = Session::from_messages(vec![
        mk(Role::System, "sys"),
        mk(Role::User, "q1"),
        mk(Role::Assistant, "foldable a"),
        mk(Role::Tool, "foldable t"),
        mk(Role::User, "q2"),
        mk(Role::Assistant, "recent"),
    ]);
    let plan = CompactionPlan {
        kept: vec![
            mk(Role::System, "sys"),
            mk(Role::User, "q1"),
            mk(Role::User, "q2"),
            mk(Role::Assistant, "recent"),
        ],
        to_fold: vec![
            mk(Role::Assistant, "foldable a"),
            mk(Role::Tool, "foldable t"),
        ],
        partition_len: 6,
        max_summary_tokens: 100,
    };
    let folded = apply_plan(
        &mut session,
        &plan,
        "test summary".into(),
        Some(&sid),
        Some(65_536),
    )
    .await;
    assert_eq!(folded, 2);
    // digest 带锚点。
    let digest_msg = session
        .messages()
        .iter()
        .find(|m| m.content.starts_with("[Compacted"))
        .expect("digest present");
    assert!(digest_msg
        .content
        .contains("[Compacted folded=2 boundary=6]"));
    // 事件已落库且可查。
    let events = crate::session_store::list_compaction_events(&sid).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].folded_count, 2);
    assert_eq!(events[0].partition_len, 6);
    assert_eq!(events[0].kept_count, 4);
    assert_eq!(events[0].tokens_before, Some(65_536));
}

// ---- Batch 6.4: sessions.db 损坏自检自愈 ----

/// 列出目录下所有 `*.corrupt-*` 备份文件名（排序后）。
fn corrupt_backups_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("list temp dir")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".corrupt-"))
        .collect();
    names.sort();
    names
}

/// 完好库的打开路径必须原样工作（含首次 integrity_check），且绝不产生备份。
#[test]
fn healthy_db_opens_without_recovery_backups() {
    let _db = temp_db();
    let sid = format!("healthy-{}", new_session_id());
    append_message(&sid, &Message::user("survives")).unwrap();
    assert_eq!(load_session(&sid).unwrap().len(), 1);
    let db_file = effective_db_path();
    let dir = db_file.parent().expect("db path has parent");
    assert!(
        corrupt_backups_in(dir).is_empty(),
        "healthy db must never produce corrupt-* backups"
    );
}

/// 损坏库首次打开（走完整 with_db 路径）：主库文件被改名备份且字节原样
/// 保留，原路径重建为可正常读写的空库。
///
/// 注意：这里不断言 sidecar 备份——SQLite 打开无效主库时会自行吸收/删除
/// 它认为陈旧的 -wal/-shm（库自身行为，见 backup_corrupt_db 文档注释），
/// 依赖它会陷入版本相关的不确定性。sidecar 一并改名的行为由
/// backup_renames_main_and_sidecars_without_deleting 直测 backup_corrupt_db
/// 锁定。
#[test]
fn corrupt_db_is_backed_up_and_rebuilt() {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    let db_path = dir.path().join("sessions.db");
    std::fs::write(&db_path, b"not a sqlite database at all").expect("write corrupt db");
    set_test_db_path(Some(db_path));
    let _reset = TestDb { _dir: dir };

    // 首次打开：自愈路径接管，返回重建后的可用库。
    assert!(
        !session_exists("probe").unwrap(),
        "rebuilt database must be empty and usable"
    );

    let dir = _reset._dir.path();
    let backups = corrupt_backups_in(dir);
    assert!(
        !backups.is_empty(),
        "corrupt db must produce at least one backup"
    );
    let main_backup = backups
        .iter()
        .find(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .expect("main db backup");
    assert!(
        main_backup.starts_with("sessions.db.corrupt-"),
        "unexpected backup name {main_backup}"
    );
    assert_eq!(
        std::fs::read(dir.join(main_backup)).unwrap(),
        &b"not a sqlite database at all"[..],
        "corrupt main file must be preserved verbatim"
    );

    // 重建后的新库可正常读写，且旧损坏内容不在其中。
    let sid = format!("rebuilt-{}", new_session_id());
    append_message(&sid, &Message::user("after recovery")).unwrap();
    let loaded = load_session(&sid).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].content, "after recovery");
    assert!(!session_exists("probe").unwrap());
}

/// sidecar 一并改名的行为直测 backup_corrupt_db（不经 SQLite 打开路径，
/// 避免 SQLite 自身对陈旧 sidecar 的清理干扰夹具）：主库 + -wal + -shm
/// 三个文件全部改名备份、字节原样保留，原位置不再留任何同名文件。
#[test]
fn backup_renames_main_and_sidecars_without_deleting() {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    std::fs::write(dir.path().join("sessions.db"), b"corrupt main bytes").expect("write main");
    std::fs::write(dir.path().join("sessions.db-wal"), b"stale wal frames").expect("write wal");
    std::fs::write(dir.path().join("sessions.db-shm"), b"stale shm index").expect("write shm");

    let backup =
        super::schema::backup_corrupt_db(&dir.path().join("sessions.db"), "test corruption")
            .expect("backup must succeed");

    let backup_name = backup
        .file_name()
        .and_then(|n| n.to_str())
        .expect("backup name");
    assert!(
        backup_name.starts_with("sessions.db.corrupt-"),
        "backup name must carry the corrupt- timestamp marker, got {backup_name}"
    );
    assert_eq!(
        std::fs::read(&backup).unwrap(),
        &b"corrupt main bytes"[..],
        "main bytes preserved verbatim"
    );
    let wal_backup = backup.with_file_name(format!("{backup_name}-wal"));
    let shm_backup = backup.with_file_name(format!("{backup_name}-shm"));
    assert_eq!(
        std::fs::read(&wal_backup).unwrap(),
        &b"stale wal frames"[..],
        "wal sidecar renamed and preserved verbatim"
    );
    assert_eq!(
        std::fs::read(&shm_backup).unwrap(),
        &b"stale shm index"[..],
        "shm sidecar renamed and preserved verbatim"
    );
    // 原位置不再有残留（只改名，不删除也不复制）。
    assert!(!dir.path().join("sessions.db").exists());
    assert!(!dir.path().join("sessions.db-wal").exists());
    assert!(!dir.path().join("sessions.db-shm").exists());
}

/// 备份名含 unix 时间戳；同一损坏库经首次自愈后，第二次启动（绕过
/// per-path 连接缓存直接走打开路径，模拟新进程）不得再堆积备份。
#[test]
fn recovery_backup_name_carries_timestamp_and_is_not_duplicated_on_second_start() {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    let db_path = dir.path().join("sessions.db");
    std::fs::write(&db_path, b"garbage").expect("write corrupt db");
    set_test_db_path(Some(db_path.clone()));
    let _reset = TestDb { _dir: dir };

    // 第一次启动：损坏 → 备份 + 重建。
    session_exists("probe").unwrap();
    let dir = _reset._dir.path();
    let backups = corrupt_backups_in(dir);
    assert_eq!(
        backups.len(),
        1,
        "exactly one backup after first start, got {backups:?}"
    );
    let ts = backups[0]
        .strip_prefix("sessions.db.corrupt-")
        .and_then(|ts| ts.parse::<u64>().ok())
        .expect("backup name must embed a unix timestamp");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system time before unix epoch")
        .as_secs();
    assert!(ts <= now, "backup timestamp {ts} must not be in the future");
    assert!(
        ts > 1_700_000_000,
        "backup timestamp {ts} must be a plausible epoch second"
    );

    // 第二次启动：库已重建完好，不得再产生备份。
    let _ = open_with_recovery(&db_path).expect("second start on rebuilt db");
    assert_eq!(
        corrupt_backups_in(dir).len(),
        1,
        "second start on the same recovered path must not stack another backup"
    );
}

/// 备份名冲突时按 -<n> 递增跳过被占用名字，绝不复用既有备份名。
#[test]
fn backup_base_name_skips_taken_names_without_overwriting() {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    for name in [
        "sessions.db.corrupt-42",
        "sessions.db.corrupt-42-1",
        "sessions.db.corrupt-42-2",
    ] {
        std::fs::write(dir.path().join(name), b"existing backup").expect("pre-create backup");
    }
    let base = pick_backup_base(dir.path(), "sessions.db", 42).expect("must find a free name");
    assert_eq!(base, "sessions.db.corrupt-42-3");
}

/// 恢复绝不覆盖既有备份：预先存在的历史备份必须原样保留。
#[test]
fn recovery_preserves_preexisting_backups() {
    let dir = tempfile::TempDir::new().expect("create per-test temp dir");
    std::fs::write(
        dir.path().join("sessions.db.corrupt-1000000000"),
        b"old backup kept",
    )
    .expect("write stale backup");
    let db_path = dir.path().join("sessions.db");
    std::fs::write(&db_path, b"new garbage").expect("write corrupt db");
    set_test_db_path(Some(db_path));
    let _reset = TestDb { _dir: dir };

    session_exists("probe").unwrap();
    let dir = _reset._dir.path();
    assert_eq!(
        corrupt_backups_in(dir).len(),
        2,
        "stale backup + fresh backup must coexist"
    );
    assert_eq!(
        std::fs::read(dir.join("sessions.db.corrupt-1000000000")).unwrap(),
        &b"old backup kept"[..],
        "pre-existing backup must never be overwritten"
    );
}

// ---- rewind_last_turn（P2 重新生成的持久化语义）--------------------------

fn rewind_fixture(sid: &str) {
    for m in [
        Message::system("sys"),
        Message::user("q1"),
        Message::assistant("a1"),
        Message {
            role: Role::Tool,
            content: "tool-result".to_string(),
            tool_calls: Vec::new(),
            tool_call_id: Some("call-1".to_string()),
            is_error: None,
            attachments: Vec::new(),
        },
        Message::user("q2"),
        Message::assistant("a2"),
    ] {
        append_message(sid, &m).unwrap();
    }
}

#[test]
fn rewind_last_turn_keeps_boundary_and_clears_tail() {
    let _db = temp_db();
    let sid = format!("rewind-{}", new_session_id());
    rewind_fixture(&sid);

    let rewound = super::rewind_last_turn(&sid)
        .unwrap()
        .expect("user row exists");
    assert_eq!(rewound.input, "q2");
    assert_eq!(rewound.user_seq, 5);

    let rows = load_session_with_seq(&sid).unwrap();
    assert_eq!(rows.len(), 5, "only rows after the boundary are removed");
    assert_eq!(rows[4].seq, 5);
    assert_eq!(rows[4].message.content, "q2");
    assert_eq!(rows[4].message.role, Role::User);

    // pending 与回滚同事务落盘：崩溃后仍可 resume 原任务。
    let pending = pending_turn(&sid).unwrap().expect("pending marker written");
    assert_eq!(pending.0, "q2");

    // 新行从 U+1 复用序号。
    append_message(&sid, &Message::assistant("regenerated")).unwrap();
    let rows = load_session_with_seq(&sid).unwrap();
    assert_eq!(rows.len(), 6);
    assert_eq!(rows[5].seq, 6);
    assert_eq!(rows[5].message.content, "regenerated");
    let _ = delete_session(&sid);
}

#[test]
fn rewind_last_turn_without_tail_is_valid() {
    let _db = temp_db();
    let sid = format!("rewind-empty-tail-{}", new_session_id());
    append_message(&sid, &Message::system("sys")).unwrap();
    append_message(&sid, &Message::user("only")).unwrap();

    let rewound = super::rewind_last_turn(&sid)
        .unwrap()
        .expect("user row exists");
    assert_eq!(rewound.input, "only");
    assert_eq!(rewound.user_seq, 2);
    assert_eq!(load_session_with_seq(&sid).unwrap().len(), 2);
    let _ = delete_session(&sid);
}

#[test]
fn rewind_last_turn_without_user_returns_none() {
    let _db = temp_db();
    let sid = format!("rewind-no-user-{}", new_session_id());
    append_message(&sid, &Message::system("sys")).unwrap();
    append_message(&sid, &Message::assistant("a")).unwrap();

    assert!(super::rewind_last_turn(&sid).unwrap().is_none());
    assert_eq!(load_session_with_seq(&sid).unwrap().len(), 2);
    assert!(super::rewind_last_turn("").unwrap().is_none());
    let _ = delete_session(&sid);
}
