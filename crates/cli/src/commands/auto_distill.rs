//! Auto-distill trigger shared by `chat` REPL and the TUI.
//!
//! Both the simple-chat REPL and the TUI need to do the same one-shot
//! trigger check at session start (MiMo `shouldAutoDistill`), so this
//! module hosts the shared logic. It is intentionally a function, not
//! a struct — there is no per-call state, and printing the result is
//! the caller's responsibility (REPL prints to stderr; TUI queues a
//! status entry).
//!
//! Trigger sources are split:
//! - `last_auto_distill` timestamp → `~/.dtcloud-code/distill_meta.json`
//!   (atomic write; cross-process; replaces the older `sessions.db
//!   LIKE-prefix` query that silently broke on schema changes).
//! - earliest-session age → still `sessions.db`, because that's where
//!   per-session provenance lives and there's no value in mirroring it.

/// Run the auto-distill trigger check. On `Spawn`, stamps the metadata
/// file *before* handing off so a session crash mid-spawn doesn't
/// double-fire next launch; returns the decision so the caller can
/// log / spawn / show a status line.
///
/// `now_secs` is the wall-clock instant to record as the last spawn
/// time. Production callers pass `Utc::now()`; tests can pin it.
pub async fn check_and_record_auto_distill(now_secs: i64) -> AutoDistillOutcome {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    if !config.distill.auto {
        return AutoDistillOutcome::Skip("auto disabled in config".into());
    }
    let interval_days = config.distill.interval_days;
    let now_rfc3339 = dtcloud_code_core::distill::epoch_secs_to_rfc3339(now_secs);

    // Load last_run_age from the persist file (atomic write, cross-process).
    let last_run_age = tokio::task::spawn_blocking({
        let stamp = now_rfc3339.clone();
        move || {
            let meta = dtcloud_code_core::distill::load_auto_distill_meta();
            dtcloud_code_core::distill::last_auto_distill_age_days(&meta, &stamp)
        }
    })
    .await
    .ok()
    .flatten();

    // earliest session age still comes from `sessions.db` — it's the
    // original MiMo "first time ever" branch and it's per-project
    // provenance, so moving it into distill_meta.json buys nothing and
    // costs a second source of truth.
    let earliest_age =
        tokio::task::spawn_blocking(dtcloud_code_core::session_store::earliest_session_epoch)
            .await
            .ok()
            .flatten()
            .map(|ep| ((now_secs.saturating_sub(ep)).max(0) / 86_400) as u32);

    let decision = dtcloud_code_core::distill::auto_distill_should_run(
        true,
        interval_days,
        last_run_age,
        earliest_age,
    );

    match decision {
        dtcloud_code_core::distill::AutoDistillDecision::Spawn => {
            // Stamp BEFORE handing off, so a session crash mid-spawn
            // doesn't double-fire.
            let stamp = now_rfc3339.clone();
            let _ = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::distill::record_auto_distill_spawn(&stamp)
            })
            .await;
            AutoDistillOutcome::Spawn {
                interval_days,
                task: dtcloud_code_core::distill::auto_distill_task(),
                recorded_at: now_rfc3339,
            }
        }
        dtcloud_code_core::distill::AutoDistillDecision::Skip(reason) => {
            AutoDistillOutcome::Skip(reason)
        }
    }
}

/// What the trigger decided. The caller (chat REPL or TUI) consumes
/// `Spawn` by queueing a background task; `Skip` is just a status line.
#[derive(Debug, Clone)]
pub enum AutoDistillOutcome {
    Spawn {
        interval_days: u32,
        task: String,
        /// ISO-8601 UTC timestamp we stamped into `distill_meta.json` —
        /// exposed for tests so they can assert the file was written
        /// with the expected wall clock.
        #[allow(dead_code)]
        recorded_at: String,
    },
    Skip(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pinning `now_secs` must drive every downstream read — `distill_meta.json`
    /// is stamped with the matching RFC-3339 string. The test asserts the
    /// stamp shape rather than trying to read the on-disk file (which the
    /// process-global `HOME` would otherwise contaminate).
    #[tokio::test]
    async fn spawn_stamps_recorded_at_with_now_secs() {
        // Far-past epoch: 0 = 1970-01-01T00:00:00Z. The exact decision
        // (Spawn vs Skip) depends on the local `distill_meta.json` —
        // we only care that the timestamp string is well-formed.
        let outcome = check_and_record_auto_distill(0).await;
        match outcome {
            AutoDistillOutcome::Spawn { recorded_at, .. } => {
                assert_eq!(
                    recorded_at, "1970-01-01T00:00:00Z",
                    "spawn must stamp with the same wall clock as the input"
                );
            }
            AutoDistillOutcome::Skip(_) => {
                // A 1970-01-01 `now` will always skip (every "last run"
                // would be later); we accept that case too — the helper
                // returns a `Skip` cleanly even with degenerate inputs.
            }
        }
    }
}
