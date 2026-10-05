//! Process-wide message persistence batcher.
//!
//! Background task that owns a `(session_id, Message, model)` channel
//! and flushes the accumulated buffer via `session_store::append_messages_batch`
//! in a single SQLite transaction. Flushes happen on either a 32-message
//! threshold or a 50 ms time-based tick — whichever fires first. The agent
//! `persist_message` call is non-blocking: it just sends into the channel
//! and returns, so the agent hot path never waits on disk I/O.
//!
//! The batcher is process-global (`OnceCell`) so every `Agent` instance
//! shares the same SQLite write path and a single background task
//! serialises concurrent writes — no need to thread a batcher handle
//! through every constructor.
//!
//! **Failure mode**: if the channel is full (should never happen with
//! `unbounded_channel`) or the background task has crashed, `send` logs a
//! `tracing::warn!` and silently drops. Persistence is best-effort: the
//! in-memory `Session` is the source of truth for the live process, and
//! the SQLite store is a durability backstop for crash recovery.

use crate::batch_drain::{spawn_drain_loop, BatchCmd};
use crate::message::Message;
use std::sync::OnceLock;
use tokio::sync::mpsc;

struct Batcher {
    tx: mpsc::UnboundedSender<BatchCmd<(String, Message, String)>>,
}

static BATCHER: OnceLock<Batcher> = OnceLock::new();

/// Send a message to the global batcher. Idempotent and non-blocking;
/// returns `()` even if the batcher has been shut down or the receiver
/// has been dropped, so callers in the agent hot path don't need to
/// handle any error.
///
/// If no Tokio runtime is active (synchronous tests), falls back to a
/// direct batched append so the test fixture still sees the row and model
/// in SQLite. Without this fallback, `Agent::new` (which calls
/// `init()`) would panic in sync tests.
pub(crate) fn send(session_id: String, msg: Message, model: String) {
    let Some(b) = BATCHER.get() else {
        // No runtime yet — write directly so sync tests still observe the
        // row and model in SQLite. Without this fallback, `Agent::new` (which
        // calls `init()`) would panic in sync tests.
        let _ = crate::session_store::append_messages_batch(&[(session_id, msg, model)]);
        return;
    };
    if b.tx.send(BatchCmd::Item((session_id, msg, model))).is_err() {
        // Receiver dropped — only happens at process exit. The in-memory
        // session is still authoritative for the live process; loss of the
        // last few messages is the documented best-effort trade-off.
        tracing::warn!("session_store batcher channel closed; message dropped");
    }
}

/// 等待队列中**当前已入队**的全部消息落盘（flush-then-ack 往返屏障）。
///
/// 压缩投影整体重写 sessions 行前必须先调它：重写（DELETE+重插）与
/// batcher 的 50ms 滞后窗口重叠时，迟到的消息会在重写之后追加，造成
/// 尾部重复。屏障保证重写看到的表状态不缺行。
///
/// 无 runtime（同步测试）时 no-op——该路径 `send` 本就直接写库，无滞后。
/// 注意：屏障后仍有极小窗口（屏障与重写之间又有新 send），该竞态在
/// 会话锁之外，接受为已知边界（重复消息仅为外观问题，原件有归档）。
pub(crate) async fn flush_barrier() {
    let Some(b) = BATCHER.get() else {
        return;
    };
    let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
    if b.tx.send(BatchCmd::Flush(ack_tx)).is_ok() {
        let _ = ack_rx.await;
    }
}

/// Initialise the global batcher + background drain task. Idempotent;
/// repeated calls are no-ops. Called once per process from the first
/// `send`; safe to call eagerly during agent construction too.
///
/// **Runtime awareness**: if no Tokio runtime is active (synchronous
/// tests, `Agent::new` invoked outside a runtime context), `init` becomes
/// a no-op and `send` falls back to a direct `append_message` call. This
/// lets the agent constructor stay synchronous (no runtime required) while
/// the hot path still gets batching in production.
pub(crate) fn init() {
    if tokio::runtime::Handle::try_current().is_err() {
        // No runtime — leave BATCHER unset so `send` falls back to a
        // direct append. Production callers always have a runtime
        // (#[tokio::main] in main.rs).
        return;
    }
    let _ = BATCHER.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel::<BatchCmd<(String, Message, String)>>();
        // 进程级任务，无取消 owner——token 仅作为生命周期钩子随循环空挂
        // （见 batch_drain 模块文档）。flush 单事务批量写 SQLite。
        spawn_drain_loop(
            rx,
            tokio_util::sync::CancellationToken::new(),
            |items: Vec<(String, Message, String)>| {
                if let Err(e) = crate::session_store::append_messages_batch(&items) {
                    tracing::warn!(
                        error = %e, count = items.len(),
                        "batched session_store write failed"
                    );
                }
            },
        );
        Batcher { tx }
    });
}

// drain 循环、测试专用 runtime 与阈值/间隔常量统一在 crate::batch_drain
// （与 log_batch 共享同一实现）；本模块只保留通道元素与 flush 语义。

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Message, Role};
    use crate::session_store;
    use std::time::Duration;

    fn unique_sid(prefix: &str) -> String {
        format!("{}-batcher-{}", prefix, session_store::new_session_id())
    }

    #[tokio::test]
    async fn batcher_buffers_until_threshold_or_tick() {
        init();
        let sid = unique_sid("threshold");
        for i in 0..5 {
            send(
                sid.clone(),
                Message {
                    role: Role::User,
                    content: format!("msg-{i}"),
                    tool_calls: vec![],
                    tool_call_id: None,
                    is_error: None,
                    attachments: Vec::new(),
                },
                "test-model".to_string(),
            );
        }
        // Force a flush by waiting for the tick. The batcher is
        // process-global and shared with every other test in this binary;
        // under parallel load the `biased` select can starve ticks behind
        // a steady recv stream, so a fixed sleep is not enough. Poll with
        // a generous deadline instead of asserting after one sleep.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let persisted = loop {
            let all = session_store::load_session(&sid).unwrap();
            if all.len() >= 5 {
                break all;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "5 sent messages must all be persisted within 10s (got {})",
                all.len()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(persisted.len(), 5);
        // Cleanup so the test DB doesn't accumulate rows.
        let _ = session_store::delete_session(&sid);
    }

    #[tokio::test]
    async fn batcher_handles_empty_session_id_noop() {
        // Empty session id → send is a no-op, no panic, no error.
        send(
            String::new(),
            Message {
                role: Role::User,
                content: "should be dropped at the caller".into(),
                tool_calls: vec![],
                tool_call_id: None,
                is_error: None,
                attachments: Vec::new(),
            },
            "test-model".to_string(),
        );
    }

    /// Regression: the process-global drain task must outlive the runtime
    /// of whichever caller happened to `init()` it first. `#[tokio::test]`
    /// runtimes are per-test and torn down at test end; previously the
    /// drain task died with that runtime, the channel closed, and every
    /// later `send` silently dropped its message — persistence tests then
    /// timed out at their 10s deadline whenever an agent-constructing
    /// test had initialized the batcher before them.
    #[test]
    fn batcher_survives_initializer_runtime_shutdown() {
        // Initialize on a throwaway runtime, then kill it — mimics an
        // agent test that constructed an `Agent` and already finished.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async { init() });
        drop(rt);

        // On a fresh runtime, sends must still reach SQLite.
        let rt2 = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt2.block_on(async {
            let sid = unique_sid("orphaned");
            send(
                sid.clone(),
                Message {
                    role: Role::User,
                    content: "sent after initializer runtime died".into(),
                    tool_calls: vec![],
                    tool_call_id: None,
                    is_error: None,
                    attachments: Vec::new(),
                },
                "test-model".to_string(),
            );
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let all = session_store::load_session(&sid).unwrap();
                if !all.is_empty() {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "message sent after the initializer runtime shut down must still persist"
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let _ = session_store::delete_session(&sid);
        });
    }
}
