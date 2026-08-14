//! Process-global async appender for the quota/capability JSONL logs.
//!
//! The agent's streaming hot path (`drain_stream`, turn epilogue) appends one
//! JSON line per LLM round to `usage.jsonl` / `capability_log.jsonl`. Those
//! appends are synchronous file I/O; doing them inline blocks the async
//! worker. This module moves them onto a background drain task: producers
//! enqueue into an unbounded channel and return immediately, the drain task
//! batches the writes and performs them via `spawn_blocking` (mirrors
//! `agent::batcher`, which does the same for session-store SQLite writes).
//!
//! **Turn-boundary determinism**: `QuotaEnforcer` treats `usage.jsonl` as
//! the single source of truth and reads it right after a stream drains, so
//! the just-enqueued entries must be on disk by then. [`flush`] gives that
//! guarantee: it round-trips a marker through the channel and resolves only
//! after every previously enqueued item has been written. The agent calls it
//! before the quota check and before `run` returns, which also keeps the
//! existing test suite (read the log right after `run`) deterministic.
//!
//! **Failure mode**: logging is best-effort. A write failure is `warn!`-ed
//! and dropped; a closed channel (process exit) drops the tail. When no
//! Tokio runtime is active (synchronous unit tests), [`send`] falls back to
//! a direct synchronous write so the old behavior is preserved.

use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// Flush triggers: 32 items OR 50 ms, whichever first.
const BATCH_THRESHOLD: usize = 32;
const BATCH_INTERVAL_MS: u64 = 50;

/// One queued log append. Carries the log handle (path + cache) so the
/// blocking writer goes through the same `append_strict` path (file mode,
/// cache invalidation) as a direct call.
pub(crate) enum LogAppend {
    Quota(crate::quota_log::UsageLog, crate::quota_log::UsageEntry),
    Capability(
        crate::capability_log::CapabilityLog,
        crate::capability_log::CapabilitySample,
    ),
}

impl LogAppend {
    /// Perform the append synchronously. Best-effort: warn on failure.
    fn write(self) {
        match self {
            LogAppend::Quota(log, entry) => {
                if let Err(e) = log.append_strict(&entry) {
                    tracing::warn!("quota_log append failed: {e}");
                }
            }
            LogAppend::Capability(log, sample) => {
                if let Err(e) = log.append_strict(&sample) {
                    tracing::warn!(error = %e, "capability_log append failed");
                }
            }
        }
    }
}

enum Cmd {
    Append(LogAppend),
    /// Round-trip marker: the drain task flushes everything queued before it
    /// and then signals the sender.
    Flush(oneshot::Sender<()>),
}

struct Batcher {
    tx: mpsc::UnboundedSender<Cmd>,
}

static BATCHER: OnceLock<Batcher> = OnceLock::new();

/// Enqueue an append. Non-blocking and infallible from the caller's point of
/// view. Without a Tokio runtime (synchronous tests), writes directly so the
/// entry is immediately visible.
pub(crate) fn send(item: LogAppend) {
    if tokio::runtime::Handle::try_current().is_err() {
        item.write();
        return;
    }
    let b = BATCHER.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel::<Cmd>();
        spawn_drain(rx);
        Batcher { tx }
    });
    if b.tx.send(Cmd::Append(item)).is_err() {
        // Receiver dropped — only at process exit.
        tracing::warn!("log batcher channel closed; entry dropped");
    }
}

/// Flush every append queued so far and wait until it has hit disk.
/// No-op when the batcher was never initialised (nothing was ever sent from
/// a runtime context).
pub(crate) async fn flush() {
    let Some(b) = BATCHER.get() else {
        return;
    };
    let (tx, rx) = oneshot::channel();
    if b.tx.send(Cmd::Flush(tx)).is_err() {
        return;
    }
    let _ = rx.await;
}

/// Spawn the background drain task.
///
/// Production: spawned on the caller's runtime (`#[tokio::main]` in
/// main.rs), which lives for the whole process.
#[cfg(not(test))]
fn spawn_drain(rx: mpsc::UnboundedReceiver<Cmd>) {
    tokio::spawn(drain_loop(rx));
}

/// Tests: `#[tokio::test]` gives every test its own runtime and tears it
/// down at test end. A drain task spawned on the first sender's runtime
/// would die with it, silently closing the channel for every later test.
/// Spawn on a dedicated runtime that lives for the whole test process
/// instead (same trap as `agent::batcher`).
#[cfg(test)]
fn spawn_drain(rx: mpsc::UnboundedReceiver<Cmd>) {
    static TEST_RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    let rt = TEST_RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("test log-batcher runtime must build")
    });
    rt.spawn(drain_loop(rx));
}

/// The drain loop: buffer incoming appends and flush on the threshold or the
/// tick, whichever fires first. A `Flush` command forces an immediate flush
/// and acknowledges once the writes are done.
async fn drain_loop(mut rx: mpsc::UnboundedReceiver<Cmd>) {
    let mut buffer: Vec<LogAppend> = Vec::with_capacity(BATCH_THRESHOLD);
    let mut interval = tokio::time::interval(Duration::from_millis(BATCH_INTERVAL_MS));
    // Skip catches up if the runtime falls behind — better to coalesce than
    // to fire in a tight loop.
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            // Bias: prefer receiving over ticking so a flood of appends
            // doesn't starve the timer.
            biased;
            maybe = rx.recv() => {
                match maybe {
                    Some(Cmd::Append(item)) => {
                        buffer.push(item);
                        // Drain anything else already queued before
                        // scheduling a flush — bounded so a long idle period
                        // can't drain forever. A queued Flush is honoured
                        // inline so its ack stays ordered after the items
                        // that preceded it.
                        while buffer.len() < BATCH_THRESHOLD {
                            match rx.try_recv() {
                                Ok(Cmd::Append(item)) => buffer.push(item),
                                Ok(Cmd::Flush(ack)) => {
                                    flush_buffer(&mut buffer).await;
                                    let _ = ack.send(());
                                }
                                Err(_) => break,
                            }
                        }
                        if buffer.len() >= BATCH_THRESHOLD {
                            flush_buffer(&mut buffer).await;
                        }
                    }
                    Some(Cmd::Flush(ack)) => {
                        flush_buffer(&mut buffer).await;
                        let _ = ack.send(());
                    }
                    None => {
                        // Sender side closed — process is exiting. Flush
                        // whatever's left and stop.
                        flush_buffer(&mut buffer).await;
                        break;
                    }
                }
            }
            _ = interval.tick() => {
                flush_buffer(&mut buffer).await;
            }
        }
    }
}

/// Flush the buffer via `spawn_blocking` — the underlying `append_strict`
/// calls are synchronous file I/O.
async fn flush_buffer(buffer: &mut Vec<LogAppend>) {
    if buffer.is_empty() {
        return;
    }
    let items = std::mem::take(buffer);
    let join = tokio::task::spawn_blocking(move || {
        for item in items {
            item.write();
        }
    });
    let _ = join.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capability_log::{CapabilityLog, CapabilitySample};
    use crate::quota_log::{UsageEntry, UsageLog};

    fn usage_entry() -> UsageEntry {
        UsageEntry {
            ts: chrono::Utc::now(),
            provider: "p".into(),
            model: "m".into(),
            model_alias: None,
            prompt: 1,
            completion: 2,
            cached: 0,
        }
    }

    fn capability_sample() -> CapabilitySample {
        CapabilitySample {
            ts: chrono::Utc::now(),
            model: "m".into(),
            requirements: crate::capability_log::TaskRequirementsSnapshot {
                vision_required: false,
                tool_use_required: false,
                reasoning_required: false,
                audio_required: false,
                long_context_required: false,
                difficulty: crate::capabilities::DifficultyTier::Standard,
                min_context: 0,
                desired_strengths: Vec::new(),
            },
            outcome: crate::capability_log::CapabilityOutcome {
                success: true,
                capability_error: None,
                transient_error: None,
                rounds: 1,
                total_tokens: 3,
                user_overrode_model: false,
                failed_over: false,
                user_followup: None,
            },
        }
    }

    /// Without a runtime, `send` falls back to a direct synchronous write.
    #[test]
    fn send_without_runtime_writes_directly() {
        let dir = tempfile::TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        send(LogAppend::Quota(log.clone(), usage_entry()));
        assert_eq!(log.read_all().unwrap().len(), 1);
    }

    /// Inside a runtime, entries are queued; `flush` guarantees they are on
    /// disk before it resolves.
    #[tokio::test]
    async fn queued_entries_visible_after_flush() {
        let dir = tempfile::TempDir::new().unwrap();
        let usage = UsageLog::open(dir.path().join("u.jsonl"));
        let cap = CapabilityLog::open(dir.path().join("c.jsonl"));

        send(LogAppend::Quota(usage.clone(), usage_entry()));
        send(LogAppend::Capability(cap.clone(), capability_sample()));
        flush().await;

        assert_eq!(usage.read_all().unwrap().len(), 1);
        assert_eq!(cap.read_all().unwrap().len(), 1);
    }

    /// Even without an explicit flush, the drain tick persists queued
    /// entries (production cadence).
    #[tokio::test]
    async fn drain_tick_persists_without_explicit_flush() {
        let dir = tempfile::TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        send(LogAppend::Quota(log.clone(), usage_entry()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if !log.read_all().unwrap().is_empty() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "drain tick must persist the entry within 10s"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}
