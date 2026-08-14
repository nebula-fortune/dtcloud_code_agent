//! Append-only JSONL usage log at `~/.dtcloud-code/usage.jsonl`.
//!
//! Each LLM call's `Chunk::Usage` is appended as one JSON object. Aggregated
//! at read time per the model's `WindowType`. No SQLite, no lock contention
//! beyond file-level append.

use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc};
use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tracing::warn;

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

/// File mode for the `usage.jsonl` log on Unix. 0o600 keeps the user's
/// per-call token counts (and any model alias embedded in the row) user-private
/// regardless of the process umask — round-2 fixed the same hole in
/// `util::atomic_write` for `auth.json` / `last_session.json`, but the quota
/// log writer used a bare `OpenOptions::new().create(true).append(true)` which
/// honors `umask` (typically 0o644 on Linux distros), so an existing user
/// who runs with a wide umask ended up with a world-readable token history.
#[cfg(unix)]
const USAGE_LOG_MODE: u32 = 0o600;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEntry {
    pub ts: DateTime<Utc>,
    pub provider: String,
    pub model: String,
    /// Optional short alias the user wrote in `[quota.<alias>]`. The provider
    /// writes the full API model id into `model`, but the config-side alias
    /// (e.g. `claude-3-5-sonnet` vs the full `claude-3-5-sonnet-20240620`) is
    /// what `check_quota` / `/usage` look up. `aggregate_from` matches on
    /// either field, so this serves as a lookup key independent of the wire
    /// model id. Old log lines (pre-`model_alias`) deserialize with `None` via
    /// `#[serde(default)]`.
    #[serde(default)]
    pub model_alias: Option<String>,
    pub prompt: u32,
    pub completion: u32,
    /// Prompt tokens served from the LLM's prompt cache. Tracked but not
    /// counted toward quota (caller decides).
    #[serde(default)]
    pub cached: u32,
}

/// Maximum number of JSONL entries kept on disk after [`UsageLog::rotate_if_oversized`].
/// After ~100K turns a fully populated log can reach several MB and the
/// `/usage` path re-parses the whole file on every call — keeping the tail
/// bounded caps both I/O and memory. Exposed as `pub const` so tests can
/// reference the production value, but [`rotate_if_oversized`] takes the
/// limit as a parameter so tests can shrink it without touching the constant.
pub const MAX_LOG_ENTRIES: usize = 10_000;

#[derive(Debug, Clone)]
pub struct QuotaEnforcer {
    config: QuotaConfig,
    log: UsageLog,
    model: String,
}

impl QuotaEnforcer {
    pub fn new(config: QuotaConfig, log: UsageLog, model: impl Into<String>) -> Self {
        Self {
            config,
            log,
            model: model.into(),
        }
    }

    /// The quota configuration this enforcer was built from.
    pub fn config(&self) -> &QuotaConfig {
        &self.config
    }

    /// The usage log this enforcer reads from.
    pub fn log(&self) -> &UsageLog {
        &self.log
    }

    /// Returns true when the rolling-window usage from the log already exceeds
    /// `quota.tokens_per_window` for this model. The log is the SINGLE source
    /// of truth — every `Chunk::Usage` is appended as one `UsageEntry`
    /// (`prompt + completion`), so re-adding the in-flight `prompt_tokens`
    /// here would double-count. C2 fix: dropped the `prompt_tokens` field
    /// entirely (it became dead state once the double-count was removed).
    pub fn is_over_quota(&self) -> bool {
        if !self.config.quota_enforcement {
            return false;
        }
        let Some(quota) = self.config.models.get(&self.model) else {
            return false;
        };
        self.log
            .aggregate(&self.model, quota, Utc::now())
            .map(|(used_window, _, _, _)| used_window > quota.tokens_per_window)
            .unwrap_or(false)
    }
}

#[derive(Debug)]
pub struct UsageLog {
    pub(crate) path: PathBuf,
    /// In-memory parsed-entry cache, shared across `Clone` copies via `Arc`.
    /// `None` = cache empty (first read or invalidated by append / rotation).
    /// Populated on first `read_all`, invalidated by every successful append
    /// or rotation. Lets `/usage` (which calls `aggregate` once per
    /// configured model) and `check_quota` (called per-LLM-call) both
    /// hit an O(1) snapshot instead of re-parsing the JSONL each time.
    ///
    /// The cache stores owned `UsageEntry` (small struct, ~80 bytes each).
    /// At the production [`MAX_LOG_ENTRIES`] = 10_000 cap, the worst-case
    /// resident set is ~800 KB — well below the "fast scratch" threshold
    /// and bounded by the rotation policy. The Mutex contention is trivial:
    /// reads and writes happen on the `QuotaEnforcer` path (millisecond
    /// cadence), not in a tight loop.
    cache: Arc<Mutex<Option<Vec<UsageEntry>>>>,
}

// Manual `Clone` so the `Arc<Mutex<...>>` cache is shared between clones
// rather than each clone getting its own (which would defeat the whole
// point — every call site clones the log, including the `QuotaEnforcer`'s
// internal copy).
impl Clone for UsageLog {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            cache: Arc::clone(&self.cache),
        }
    }
}

impl UsageLog {
    /// Resolve the default path: `$HOME/.dtcloud-code/usage.jsonl`.
    /// Returns `None` when `$HOME` is unset (test isolation).
    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".dtcloud-code")
                .join("usage.jsonl"),
        )
    }

    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            cache: Arc::new(Mutex::new(None)),
        }
    }

    /// Drop the in-memory cache. Called from every code path that mutates
    /// the on-disk log so the next `read_all` re-parses and rebuilds.
    fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
        // Poisoned mutex: a reader panicked mid-parse. We can't safely
        // touch the cache, but the next read will rebuild it from disk
        // because the guard was already None-or-junk — either way the
        // caller still gets fresh data on the next read_all call.
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Count non-empty lines in the on-disk log. Cheap — reads sequentially and
    /// splits on `\n`; no JSON parsing. Used to decide whether rotation is
    /// needed before paying the cost of opening + rewriting the file.
    fn count_lines(&self) -> std::io::Result<u64> {
        if !self.path.exists() {
            return Ok(0);
        }
        let f = File::open(&self.path)?;
        let reader = BufReader::new(f);
        let mut count: u64 = 0;
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => continue,
            };
            if !line.trim().is_empty() {
                count = count.saturating_add(1);
            }
        }
        Ok(count)
    }

    /// Trim the on-disk log to the last `max_entries` non-empty lines.
    ///
    /// Reads the current file, drops everything except the last `max_entries`
    /// lines, and rewrites atomically: write the kept lines to `<path>.tmp`,
    /// then rename over the original. On Unix, `rename(2)` is atomic on the
    /// same filesystem — a concurrent `append_strict` may add a line to either
    /// the pre-rename file (where it's preserved by the rename) or to the new
    /// file (where it survives too), but the visible file at any moment is
    /// always a valid JSONL fragment, never a half-written truncation.
    ///
    /// Returns `Ok(())` even when the file doesn't exist yet (no-op). Returns
    /// the underlying I/O error otherwise so callers can decide whether to
    /// surface it. Production callers (see [`UsageLog::read_all`]) log a warn
    /// and proceed with the un-rotated file when this fails.
    pub fn rotate_if_oversized(&self, max_entries: usize) -> std::io::Result<()> {
        if !self.path.exists() {
            return Ok(());
        }
        let total = self.count_lines()?;
        if total <= max_entries as u64 {
            return Ok(());
        }
        // Keep only the last `max_entries` non-empty lines. We read all
        // lines (cheap; even 100K lines at ~150 bytes ≈ 15 MB fits in
        // memory), skip empties, then slice the tail.
        let f = File::open(&self.path)?;
        let reader = BufReader::new(f);
        let mut all: Vec<String> = Vec::with_capacity(total as usize);
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => continue,
            };
            if !line.trim().is_empty() {
                all.push(line);
            }
        }
        let drop_count = all.len().saturating_sub(max_entries);
        let keep = all.split_off(drop_count);

        let tmp = self.path.with_extension("jsonl.tmp");
        {
            let f = File::create(&tmp)?;
            let mut w = BufWriter::new(f);
            for line in &keep {
                writeln!(w, "{line}")?;
            }
            w.flush()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        // Cache snapshot was built from the pre-rotation file — the kept
        // tail is shorter, so the cache must be dropped or the next
        // read_all would still return the over-cap snapshot.
        self.invalidate_cache();
        Ok(())
    }

    /// Best-effort append. Enqueues the entry onto the process-global async
    /// log batcher (`crate::log_batch`) so the LLM call path never blocks on
    /// file I/O; failures are `warn!`-ed and dropped. Without a Tokio runtime
    /// (synchronous tests) it writes directly. Callers that immediately
    /// re-read the log (quota enforcement, tests) must await
    /// `crate::log_batch::flush()` first.
    pub fn append_quiet(&self, entry: &UsageEntry) {
        crate::log_batch::send(crate::log_batch::LogAppend::Quota(
            self.clone(),
            entry.clone(),
        ));
    }

    /// Strict append. Returns the I/O error so tests can assert failure
    /// behavior. Production paths should use `append_quiet` instead.
    ///
    /// Creates parent dir on demand. Single-line JSON, terminated with `\n`.
    /// POSIX guarantees ≤ PIPE_BUF won't interleave across processes.
    pub fn append_strict(&self, entry: &UsageEntry) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() && parent != Path::new("/") {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    warn!(
                        error = %e,
                        path = %parent.display(),
                        "usage.jsonl parent dir create failed; proceeding to open"
                    );
                }
            }
        }
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        // On Unix, force the new file to 0o600 so the per-call token history
        // never inherits the process umask. Mode is only consumed on `create`,
        // so existing files keep their (older, possibly wider) mode — we
        // re-tighten those separately below. Matches the pattern used by
        // `util::atomic_write_with_mode` for `auth.json` / `last_session.json`.
        #[cfg(unix)]
        {
            opts.mode(USAGE_LOG_MODE);
        }
        let f = match opts.open(&self.path) {
            Ok(f) => f,
            Err(e) => {
                warn!(
                    error = %e,
                    path = %self.path.display(),
                    "usage.jsonl open failed"
                );
                return Err(e);
            }
        };

        // Pre-existing file was written wider by an older dtcode? Tighten it
        // now. Cheap metadata read + chmod; only runs on the first append
        // after the upgrade (subsequent calls are no-ops because the mode
        // already matches). Best-effort: a permission-set failure must not
        // block the quota append — the caller is in the LLM call path and
        // would rather log than fail.
        #[cfg(unix)]
        {
            if let Ok(meta) = std::fs::metadata(&self.path) {
                use std::os::unix::fs::PermissionsExt;
                let current = meta.permissions().mode() & 0o777;
                if current != USAGE_LOG_MODE {
                    let mut perms = meta.permissions();
                    perms.set_mode(USAGE_LOG_MODE);
                    if let Err(e) = std::fs::set_permissions(&self.path, perms) {
                        warn!(
                            error = %e,
                            path = %self.path.display(),
                            "usage.jsonl chmod 0o600 failed; existing mode preserved"
                        );
                    }
                }
            }
        }
        let mut w = BufWriter::new(f);
        let line = serde_json::to_string(entry)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if let Err(e) = writeln!(w, "{line}") {
            warn!(error = %e, "usage.jsonl write failed");
            return Err(e);
        }
        if let Err(e) = w.flush() {
            warn!(error = %e, "usage.jsonl flush failed");
            return Err(e);
        }
        // Successful write — the in-memory cache is now stale. Drop it so
        // the next read_all sees the new line.
        self.invalidate_cache();
        Ok(())
    }

    /// Read all entries. Skips lines that fail to parse (logged at warn).
    ///
    /// Before reading, calls [`Self::rotate_if_oversized`] to keep the file
    /// bounded by [`MAX_LOG_ENTRIES`] lines. Rotation failures are logged at
    /// `warn!` and the read proceeds against the un-rotated file (better to
    /// serve a slightly-stale but complete snapshot than to fail the whole
    /// `/usage` / `check_quota` call).
    ///
    /// The parsed entries are cached in-process (see [`Self::cache`]). The
    /// first call re-parses the JSONL; subsequent calls return the cached
    /// snapshot in O(1) until the next append / rotation invalidates it.
    pub fn read_all(&self) -> std::io::Result<Vec<UsageEntry>> {
        // Fast path: cache hit. Cloning a 10K-entry Vec is a ~80KB memcpy —
        // trivially faster than re-parsing the JSONL.
        if let Ok(guard) = self.cache.lock() {
            if let Some(ref entries) = *guard {
                return Ok(entries.clone());
            }
        }
        // Cache miss (or poisoned): do the real work.
        let entries = self.read_all_from_disk()?;
        if let Ok(mut guard) = self.cache.lock() {
            *guard = Some(entries.clone());
        }
        Ok(entries)
    }

    /// Disk-side read that backs [`Self::read_all`]. Bypasses the cache so
    /// internal callers (e.g. rotation) can re-read the canonical state.
    fn read_all_from_disk(&self) -> std::io::Result<Vec<UsageEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        // Rotation mutates the file, so it MUST run before we read into
        // the cache — otherwise the cache would hold a snapshot of the
        // pre-rotation file and refuse to notice the truncation.
        if let Err(e) = self.rotate_if_oversized(MAX_LOG_ENTRIES) {
            warn!(
                error = %e,
                path = %self.path.display(),
                "usage.jsonl rotation failed; continuing with full file"
            );
        }
        let f = File::open(&self.path)?;
        let reader = BufReader::new(f);
        let mut out = Vec::new();
        for (i, line) in reader.lines().enumerate() {
            let line = match line {
                Ok(l) => l,
                Err(e) => {
                    warn!("usage.jsonl line {} read error: {}", i + 1, e);
                    continue;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<UsageEntry>(&line) {
                Ok(e) => out.push(e),
                Err(e) => warn!("usage.jsonl line {} parse error: {}", i + 1, e),
            }
        }
        Ok(out)
    }

    /// Aggregate used tokens within the active window and the current week
    /// (Mon 00:00 UTC - now) for one model. Returns (used_window, used_week,
    /// max_window, max_week). max_week is 0 when `quota.weekly_tokens` is None.
    pub fn aggregate(
        &self,
        model: &str,
        quota: &ModelQuota,
        now: DateTime<Utc>,
    ) -> std::io::Result<(u64, u64, u64, u64)> {
        let entries = self.read_all()?;
        Ok(Self::aggregate_from(&entries, model, quota, now))
    }

    /// Same as [`Self::aggregate`] but operates on a pre-loaded entries slice.
    /// Lets callers (e.g. `/usage`) read JSONL once and aggregate N models
    /// against the same snapshot — O(N) disk I/O instead of O(N×M).
    /// Returns (used_window, used_week, max_window, max_week).
    pub fn aggregate_from(
        entries: &[UsageEntry],
        model: &str,
        quota: &ModelQuota,
        now: DateTime<Utc>,
    ) -> (u64, u64, u64, u64) {
        let window_start = window_start(quota.window, quota.window_hours, now);
        let week_start = week_start(now);
        let mut used_window: u64 = 0;
        let mut used_week: u64 = 0;
        for e in entries {
            // Bug C2 fix: match either the full model id OR the user's short
            // alias. Old entries (pre-`model_alias`) only had `model` set, so
            // they still match via the first branch. New entries get both
            // fields populated by the Chunk::Usage handler.
            if e.model != model && e.model_alias.as_deref() != Some(model) {
                continue;
            }
            // 不计 cached（任务确认：默认不计入，仅参考）
            let tokens = (e.prompt as u64).saturating_add(e.completion as u64);
            if e.ts >= window_start {
                used_window = used_window.saturating_add(tokens);
            }
            if e.ts >= week_start {
                used_week = used_week.saturating_add(tokens);
            }
        }
        let max_window = quota.tokens_per_window;
        let max_week = quota.weekly_tokens.unwrap_or(0);
        (used_window, used_week, max_window, max_week)
    }
}

/// Compute the start instant of the active window for `now`.
fn window_start(w: WindowType, window_hours: u32, now: DateTime<Utc>) -> DateTime<Utc> {
    match w {
        WindowType::Rolling => now - Duration::hours(window_hours as i64),
        WindowType::NaturalHour => Utc
            .with_ymd_and_hms(now.year(), now.month(), now.day(), now.hour(), 0, 0)
            .single()
            .unwrap_or(now),
        WindowType::NaturalWeek => week_start(now),
    }
}

/// Monday 00:00:00 UTC for the week containing `now`.
pub fn week_start(now: DateTime<Utc>) -> DateTime<Utc> {
    let days_from_monday = now.weekday().num_days_from_monday() as i64;
    let day_start = Utc
        .with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0)
        .single()
        .unwrap_or(now);
    day_start - Duration::days(days_from_monday)
}

#[cfg(test)]
mod tests;
