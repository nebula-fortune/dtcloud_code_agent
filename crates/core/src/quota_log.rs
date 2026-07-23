//! Append-only JSONL usage log at `~/.dtcloud-code/usage.jsonl`.
//!
//! Each LLM call's `Chunk::Usage` is appended as one JSON object. Aggregated
//! at read time per the model's `WindowType`. No SQLite, no lock contention
//! beyond file-level append.

use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc};
use dtcloud_code_config::quota::{ModelQuota, WindowType};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UsageEntry {
    pub ts: DateTime<Utc>,
    pub provider: String,
    pub model: String,
    pub prompt: u32,
    pub completion: u32,
    /// Prompt tokens served from the LLM's prompt cache. Tracked but not
    /// counted toward quota (caller decides).
    #[serde(default)]
    pub cached: u32,
}

#[derive(Debug, Clone)]
pub struct UsageLog {
    pub(crate) path: PathBuf,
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
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Best-effort append. Logs a `warn!` on failure and returns silently. Use
    /// this in the LLM call path so quota logging never blocks the model.
    pub fn append_quiet(&self, entry: &UsageEntry) {
        if let Err(e) = self.append_strict(entry) {
            warn!("quota_log append failed: {e}");
        }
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
        let f = match OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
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
        Ok(())
    }

    /// Read all entries. Skips lines that fail to parse (logged at warn).
    pub fn read_all(&self) -> std::io::Result<Vec<UsageEntry>> {
        if !self.path.exists() {
            return Ok(Vec::new());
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
            if e.model != model {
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
mod tests {
    use super::*;
    use chrono::Weekday;
    use dtcloud_code_config::quota::{ModelQuota, WindowType};
    use tempfile::TempDir;

    fn entry(ts: &str, model: &str, prompt: u32, completion: u32) -> UsageEntry {
        UsageEntry {
            ts: DateTime::parse_from_rfc3339(ts)
                .unwrap()
                .with_timezone(&Utc),
            provider: "test".into(),
            model: model.into(),
            prompt,
            completion,
            cached: 0,
        }
    }

    #[test]
    fn append_and_read_roundtrip() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append_strict(&entry("2026-07-23T10:00:00Z", "m1", 100, 200))
            .unwrap();
        log.append_strict(&entry("2026-07-23T10:05:00Z", "m1", 50, 80))
            .unwrap();
        let all = log.read_all().unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].prompt, 100);
        assert_eq!(all[1].completion, 80);
    }

    #[test]
    fn read_missing_file_returns_empty() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("missing.jsonl"));
        let all = log.read_all().unwrap();
        assert!(all.is_empty());
    }

    #[test]
    fn read_skips_garbled_lines() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("u.jsonl");
        let mut f = File::create(&path).unwrap();
        writeln!(f, "{{not json}}").unwrap();
        writeln!(
            f,
            r#"{{"ts":"2026-07-23T10:00:00Z","provider":"p","model":"m","prompt":10,"completion":20}}"#
        )
        .unwrap();
        writeln!(f).unwrap(); // 空行
        drop(f);
        let log = UsageLog::open(path);
        let all = log.read_all().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].model, "m");
    }

    #[test]
    fn aggregate_rolling_window_includes_recent_only() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        // 8 小时前的不应计入 5h 窗口
        log.append_strict(&entry("2026-07-23T01:00:00Z", "m", 1000, 0))
            .unwrap();
        // 1 小时前的应计入
        log.append_strict(&entry("2026-07-23T09:00:00Z", "m", 2000, 500))
            .unwrap();
        let q = ModelQuota {
            window: WindowType::Rolling,
            window_hours: 5,
            tokens_per_window: 100_000,
            weekly_tokens: Some(500_000),
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, week_used, max_w, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(uw, 2500, "rolling 5h includes 09:00 (2500), excludes 01:00");
        assert_eq!(week_used, 3500, "week includes both");
        assert_eq!(max_w, 100_000);
        assert_eq!(max_week, 500_000);
    }

    #[test]
    fn aggregate_natural_hour_excludes_previous_hour() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append_strict(&entry("2026-07-23T09:30:00Z", "m", 100, 0))
            .unwrap();
        log.append_strict(&entry("2026-07-23T10:15:00Z", "m", 200, 50))
            .unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: None,
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:20:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, week_used, max_w, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(uw, 250, "natural_hour excludes 09:30, includes 10:15");
        assert_eq!(week_used, 350);
        assert_eq!(max_w, 100_000);
        assert_eq!(max_week, 0);
    }

    #[test]
    fn aggregate_only_target_model() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append_strict(&entry("2026-07-23T10:00:00Z", "m1", 100, 100))
            .unwrap();
        log.append_strict(&entry("2026-07-23T10:01:00Z", "m2", 999, 999))
            .unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: None,
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, _, _, _) = log.aggregate("m1", &q, now).unwrap();
        assert_eq!(uw, 200);
    }

    #[test]
    fn week_start_returns_monday() {
        // 2026-07-23 是周四；week_start 应回退到 2026-07-20 (周一)
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let ws = week_start(now);
        assert_eq!(ws.weekday(), Weekday::Mon);
        assert_eq!(ws.to_rfc3339(), "2026-07-20T00:00:00+00:00");
    }

    #[test]
    fn aggregate_natural_week_uses_monday_boundary() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        // 上周日 (07-19) 不应计入
        log.append_strict(&entry("2026-07-19T23:00:00Z", "m", 1000, 0))
            .unwrap();
        // 本周一 (07-20) 起应计入
        log.append_strict(&entry("2026-07-20T00:01:00Z", "m", 2000, 500))
            .unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalWeek,
            window_hours: 0,
            tokens_per_window: 0, // natural_week 用下方 week_total
            weekly_tokens: Some(500_000),
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (_, week_used, _, max_week) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(week_used, 2500);
        assert_eq!(max_week, 500_000);
    }

    #[test]
    fn serialized_json_keys_are_exactly_six_fields() {
        let e = entry("2026-07-23T10:00:00Z", "m", 10, 20);
        let v: serde_json::Value =
            serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        let obj = v.as_object().unwrap();
        let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(
            keys,
            vec!["cached", "completion", "model", "prompt", "provider", "ts"]
        );
    }

    #[test]
    fn cached_does_not_affect_aggregation() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        let mut e = entry("2026-07-23T10:00:00Z", "m", 100, 200);
        e.cached = 9999;
        log.append_strict(&e).unwrap();
        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: None,
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let (uw, _, _, _) = log.aggregate("m", &q, now).unwrap();
        assert_eq!(uw, 300, "cached=9999 must not change 100+200=300");
    }

    #[test]
    fn aggregate_from_matches_aggregate_and_filters_other_models() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        log.append_strict(&entry("2026-07-23T10:00:00Z", "m1", 100, 100))
            .unwrap();
        log.append_strict(&entry("2026-07-23T10:01:00Z", "m2", 999, 999))
            .unwrap();
        log.append_strict(&entry("2026-07-23T10:02:00Z", "m1", 50, 25))
            .unwrap();

        let q = ModelQuota {
            window: WindowType::NaturalHour,
            window_hours: 0,
            tokens_per_window: 100_000,
            weekly_tokens: Some(500_000),
        };
        let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
            .unwrap()
            .with_timezone(&Utc);

        // Snapshot once, aggregate twice — single disk read, two lookups.
        let entries = log.read_all().unwrap();
        let (uw, week, max_w, max_week) = UsageLog::aggregate_from(&entries, "m1", &q, now);
        assert_eq!(uw, 275, "m1 only: 100+100 + 50+25");
        assert_eq!(week, 275);
        assert_eq!(max_w, 100_000);
        assert_eq!(max_week, 500_000);

        // Must match the I/O variant exactly.
        let (uw2, week2, max_w2, max_week2) = log.aggregate("m1", &q, now).unwrap();
        assert_eq!((uw, week, max_w, max_week), (uw2, week2, max_w2, max_week2));

        // Other model returns zeros from the same slice (no extra disk I/O).
        let (uw_m2, _, _, _) = UsageLog::aggregate_from(&entries, "m2", &q, now);
        assert_eq!(uw_m2, 1998);
    }

    #[test]
    fn append_with_bare_filename_skips_create_dir_all() {
        // Bare filename → path.parent() == Some(Path::new("")).
        // The guard must skip create_dir_all("") and still succeed.
        let dir = TempDir::new().unwrap();
        let prev_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let log = UsageLog::open("plainfile.jsonl");
        let result = log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 1));
        std::env::set_current_dir(&prev_cwd).unwrap();
        assert!(result.is_ok(), "bare-filename append should succeed");
        assert!(dir.path().join("plainfile.jsonl").exists());
    }

    #[test]
    #[cfg(unix)]
    fn append_fails_quietly_on_permission_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("ro.jsonl");
        std::fs::write(&path, b"").unwrap();
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o444);
        std::fs::set_permissions(&path, perms).unwrap();
        let log = UsageLog::open(&path);
        let result = log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 1));
        // Restore so TempDir cleanup isn't affected.
        let mut perms = std::fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o644);
        let _ = std::fs::set_permissions(&path, perms);
        assert!(
            result.is_err(),
            "read-only file must cause append to return Err without panicking"
        );
    }

    #[test]
    fn append_quiet_returns_ok_on_success() {
        let dir = TempDir::new().unwrap();
        let log = UsageLog::open(dir.path().join("u.jsonl"));
        let entry = entry("2026-07-23T10:00:00Z", "m", 1, 2);
        log.append_quiet(&entry); // must not panic, no return value
        assert_eq!(log.read_all().unwrap().len(), 1);
    }

    #[test]
    fn append_quiet_returns_silently_on_failure() {
        // Read-only file → open fails → warn! emits → append_quiet returns ()
        let dir = TempDir::new().unwrap();
        let read_only = dir.path().join("ro.jsonl");
        std::fs::write(&read_only, b"").unwrap();
        let mut perms = std::fs::metadata(&read_only).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&read_only, perms).unwrap();

        let log = UsageLog::open(read_only);
        let entry = entry("2026-07-23T10:00:00Z", "m", 1, 2);
        log.append_quiet(&entry); // must not panic
                                  // entry NOT appended (because file is read-only)
        assert!(log.read_all().unwrap().is_empty());
    }
}
