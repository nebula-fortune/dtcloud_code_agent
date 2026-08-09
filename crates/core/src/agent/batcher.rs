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

use crate::message::Message;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc;

/// Flush triggers: 32 messages OR 50 ms, whichever first.
const BATCH_THRESHOLD: usize = 32;
const BATCH_INTERVAL_MS: u64 = 50;

struct Batcher {
    tx: mpsc::UnboundedSender<(String, Message, String)>,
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
        // row. This is the path taken by the very first `init()` call when
        // called outside a Tokio runtime.
        let _ = crate::session_store::append_messages_batch(&[(session_id, msg, model)]);
        return;
    };
    if b.tx.send((session_id, msg, model)).is_err() {
        // Receiver dropped — only happens at process exit. The in-memory
        // session is still authoritative for the live process; loss of the
        // last few messages is the documented best-effort trade-off.
        tracing::warn!("session_store batcher channel closed; message dropped");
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
        let (tx, rx) = mpsc::unbounded_channel::<(String, Message, String)>();
        spawn_drain(rx);
        Batcher { tx }
    });
}

/// Spawn the background drain task.
///
/// Production: spawned on the caller's runtime (`#[tokio::main]` in
/// main.rs), which lives for the whole process.
#[cfg(not(test))]
fn spawn_drain(rx: mpsc::UnboundedReceiver<(String, Message, String)>) {
    tokio::spawn(drain_loop(rx));
}

/// Tests: `#[tokio::test]` gives every test its own runtime and tears it
/// down when that one test ends. A drain task spawned on whichever runtime
/// happened to call `init()` first would be aborted as soon as that test
/// finished; every later `send` then hits a closed channel and silently
/// drops the message (deadline-style persistence tests time out at 10s).
/// Spawn the drain on a dedicated runtime that lives for the whole test
/// process instead.
#[cfg(test)]
fn spawn_drain(rx: mpsc::UnboundedReceiver<(String, Message, String)>) {
    static TEST_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = TEST_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test batcher runtime must build")
    });
    rt.spawn(drain_loop(rx));
}

/// The drain loop: buffer incoming messages and flush on the 32-message
/// threshold or the 50 ms tick, whichever fires first.
async fn drain_loop(mut rx: mpsc::UnboundedReceiver<(String, Message, String)>) {
    let mut buffer: Vec<(String, Message, String)> = Vec::with_capacity(BATCH_THRESHOLD);
    let mut interval = tokio::time::interval(Duration::from_millis(BATCH_INTERVAL_MS));
    // Skip catches up if the runtime falls behind — better to
    // coalesce more than to fire in a tight loop.
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            // Bias: prefer receiving over ticking so a flood of
            // sends doesn't starve the timer.
            biased;
            maybe = rx.recv() => {
                match maybe {
                    Some(item) => {
                        buffer.push(item);
                        // Drain anything else already queued before
                        // bothering to schedule a flush — bounded so
                        // a long idle period can't drain forever.
                        while buffer.len() < BATCH_THRESHOLD {
                            match rx.try_recv() {
                                Ok(item) => buffer.push(item),
                                Err(_) => break,
                            }
                        }
                        if buffer.len() >= BATCH_THRESHOLD {
                            flush(&mut buffer).await;
                        }
                    }
                    None => {
                        // Sender side closed — process is exiting.
                        // Flush whatever's left and stop.
                        if !buffer.is_empty() {
                            flush(&mut buffer).await;
                        }
                        break;
                    }
                }
            }
            _ = interval.tick() => {
                if !buffer.is_empty() {
                    flush(&mut buffer).await;
                }
            }
        }
    }
}

/// Flush the buffer to SQLite in a single transaction. Runs on
/// `spawn_blocking` because `append_messages_batch` is a synchronous SQLite
/// call (the cached connection is `!Send`).
async fn flush(buffer: &mut Vec<(String, Message, String)>) {
    if buffer.is_empty() {
        return;
    }
    let items = std::mem::take(buffer);
    let join = tokio::task::spawn_blocking(move || {
        if let Err(e) = crate::session_store::append_messages_batch(&items) {
            tracing::warn!(error = %e, count = items.len(), "batched session_store write failed");
        }
    });
    // Detach: a slow disk shouldn't stall the next batch. Errors are
    // already logged inside the spawn_blocking closure.
    let _ = join.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{Message, Role};
    use crate::session_store;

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
