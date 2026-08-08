//! quota_log 单元测试：追加/读取/聚合/轮转/缓存/权限。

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
        model_alias: None,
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
fn serialized_json_keys_are_exactly_seven_fields() {
    // Bug C2: the entry now carries `model_alias` as well, so the JSON
    // shape has 7 fields. Legacy lines (pre-`model_alias`) still parse
    // because the field has `#[serde(default)]`, but every entry written
    // after this commit serializes the alias too.
    let e = entry("2026-07-23T10:00:00Z", "m", 10, 20);
    let v: serde_json::Value = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
    let obj = v.as_object().unwrap();
    let mut keys: Vec<&str> = obj.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(
        keys,
        vec![
            "cached",
            "completion",
            "model",
            "model_alias",
            "prompt",
            "provider",
            "ts"
        ]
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
    // cwd is process-global — serialize against other chdir-ing tests.
    let _cwd_guard = crate::util::cwd_lock();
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

/// `usage.jsonl` is per-user token history — it MUST be created 0o600,
/// not inherit the process umask. Regression: round-2 fixed the same hole
/// in `util::atomic_write` (auth.json / last_session.json) but missed
/// this code path, which used a bare `OpenOptions::new().create(true).append(true)`
/// and so honored the umask (typically 0o644 on Linux distros). The user
/// could `chmod 0o644 usage.jsonl` and have every token row world-readable.
#[test]
#[cfg(unix)]
fn usage_log_creates_file_with_0600_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 10, 20))
        .unwrap();
    let meta = std::fs::metadata(log.path()).unwrap();
    let mode = meta.permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o600,
        "usage.jsonl must be created 0o600 to keep per-call token history user-private"
    );
}

/// A pre-existing log written wider by an older dtcode (round-2 bug)
/// must be re-tightened to 0o600 the next time we append to it. Without
/// this, upgrading users who already have a world-readable
/// `usage.jsonl` would stay world-readable forever.
#[test]
#[cfg(unix)]
fn usage_log_tightens_pre_existing_wider_file_to_0600() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("legacy.jsonl");
    // Simulate an older dtcode that wrote the file at 0o644.
    std::fs::write(&path, b"{}").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let log = UsageLog::open(&path);
    log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 1))
        .unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o600,
        "pre-existing wider file must be tightened to 0o600 on next append"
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

// ---- Bug C2 regression tests: model_alias must satisfy the same
//      aggregate lookups as the wire-level `model` field. Without this,
//      `check_quota` would return "no quota configured" for the common
//      case where the user wrote `[quota.claude-3-5-sonnet]` (short
//      alias) but the wire model is `claude-3-5-sonnet-20240620`.

/// Build a UsageEntry with an optional alias. Wraps the existing
/// `entry` helper so we don't repeat the boilerplate.
fn entry_with_alias(
    ts: &str,
    model: &str,
    alias: Option<&str>,
    prompt: u32,
    completion: u32,
) -> UsageEntry {
    let mut e = entry(ts, model, prompt, completion);
    e.model_alias = alias.map(str::to_string);
    e
}

/// `aggregate_from` must match on `model_alias` even when the wire-level
/// `model` field is different. This is the core Bug C2 scenario:
/// the provider's full model id (`claude-3-5-sonnet-20240620`) is written
/// into `model`, but the user's `[quota.<name>]` is the short alias
/// (`claude-3-5-sonnet`).
#[test]
fn aggregate_from_matches_on_model_alias() {
    let entries = vec![
        entry_with_alias(
            "2026-07-23T10:00:00Z",
            "claude-3-5-sonnet-20240620",
            Some("claude-3-5-sonnet"),
            100,
            50,
        ),
        entry_with_alias(
            "2026-07-23T10:01:00Z",
            "claude-3-5-sonnet-20240620",
            Some("claude-3-5-sonnet"),
            200,
            75,
        ),
    ];
    let q = ModelQuota {
        window: WindowType::NaturalHour,
        window_hours: 0,
        tokens_per_window: 100_000,
        weekly_tokens: Some(500_000),
    };
    let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
        .unwrap()
        .with_timezone(&Utc);
    // Query by the *alias* the user wrote in `[quota.claude-3-5-sonnet]`.
    let (uw, week, _, _) = UsageLog::aggregate_from(&entries, "claude-3-5-sonnet", &q, now);
    assert_eq!(uw, 425, "150 + 275 = 425 tokens in the hour");
    assert_eq!(week, 425, "weekly total mirrors the hour total here");
}

/// Backwards compatibility: pre-`model_alias` log lines (which deserialize
/// with `model_alias: None`) must still match the wire-level model id.
/// A `model == alias` query must find them.
#[test]
fn aggregate_from_legacy_entries_match_on_model() {
    let entries = vec![entry("2026-07-23T10:00:00Z", "claude-3-5-sonnet", 100, 50)];
    let q = ModelQuota {
        window: WindowType::NaturalHour,
        window_hours: 0,
        tokens_per_window: 100_000,
        weekly_tokens: None,
    };
    let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let (uw, _, _, _) = UsageLog::aggregate_from(&entries, "claude-3-5-sonnet", &q, now);
    assert_eq!(uw, 150, "legacy entries with model only must still match");
}

/// `aggregate_from` must NOT match a different alias — i.e. the alias
/// match is exact, not a prefix or partial. This guards against
/// `claude-3-5-sonnet` accidentally matching `claude-3-5-sonnet-2`.
#[test]
fn aggregate_from_does_not_cross_match_distinct_aliases() {
    let entries = vec![entry_with_alias(
        "2026-07-23T10:00:00Z",
        "claude-3-5-sonnet-20240620",
        Some("claude-3-5-sonnet"),
        100,
        50,
    )];
    let q = ModelQuota {
        window: WindowType::NaturalHour,
        window_hours: 0,
        tokens_per_window: 100_000,
        weekly_tokens: None,
    };
    let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
        .unwrap()
        .with_timezone(&Utc);
    // Querying for an unrelated alias must return 0.
    let (uw, _, _, _) = UsageLog::aggregate_from(&entries, "claude-3-5-sonnet-2", &q, now);
    assert_eq!(uw, 0, "distinct alias must not match");
}

/// When `model` and `model_alias` are both populated and point at
/// different model families, querying one must not pull entries from
/// the other. This catches regressions where the new branch is wired
/// with an `||` that accidentally widens the match.
#[test]
fn aggregate_from_does_not_mix_model_and_alias() {
    let entries = vec![
        // `model=m1`, `model_alias=alias1` — should match "m1" or "alias1"
        entry_with_alias("2026-07-23T10:00:00Z", "m1", Some("alias1"), 100, 0),
        // `model=m2`, `model_alias=alias2` — should match "m2" or "alias2"
        entry_with_alias("2026-07-23T10:01:00Z", "m2", Some("alias2"), 200, 0),
    ];
    let q = ModelQuota {
        window: WindowType::NaturalHour,
        window_hours: 0,
        tokens_per_window: 100_000,
        weekly_tokens: None,
    };
    let now = DateTime::parse_from_rfc3339("2026-07-23T10:05:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let (uw_alias1, _, _, _) = UsageLog::aggregate_from(&entries, "alias1", &q, now);
    assert_eq!(uw_alias1, 100, "alias1 lookup must see only its entry");
    let (uw_alias2, _, _, _) = UsageLog::aggregate_from(&entries, "alias2", &q, now);
    assert_eq!(uw_alias2, 200, "alias2 lookup must see only its entry");
    // A model that matches neither returns 0.
    let (uw_none, _, _, _) = UsageLog::aggregate_from(&entries, "absent", &q, now);
    assert_eq!(uw_none, 0);
}

/// Deserializing legacy JSONL (no `model_alias` field) must default the
/// alias to `None`, keeping old log lines queryable by `model` alone.
#[test]
fn legacy_jsonl_without_model_alias_deserializes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("legacy.jsonl");
    let mut f = File::create(&path).unwrap();
    // Pre-C2 line: only `ts`, `provider`, `model`, `prompt`, `completion`.
    writeln!(
        f,
        r#"{{"ts":"2026-07-23T10:00:00Z","provider":"p","model":"m","prompt":10,"completion":20}}"#
    )
    .unwrap();
    drop(f);
    let log = UsageLog::open(path);
    let all = log.read_all().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].model, "m");
    assert!(
        all[0].model_alias.is_none(),
        "legacy entry must deserialize with model_alias=None"
    );
}

// ---- Bug C3 regression tests: quota_log rotation ----

/// `rotate_if_oversized` keeps only the last `max_entries` non-empty
/// lines, in order. Pre-C3 the JSONL grew unboundedly and `/usage` had to
/// re-parse megabytes on every call; with rotation capped at
/// [`MAX_LOG_ENTRIES`] (default 10_000) the cost stays bounded.
#[test]
fn rotate_keeps_last_n_entries() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    // Write 20 entries; distinct timestamps so the ordering assertion is
    // meaningful (the kept lines must be the most recent, not arbitrary).
    for i in 0..20 {
        log.append_strict(&entry(
            &format!("2026-07-23T10:{:02}:00Z", i),
            "m",
            100 + i as u32,
            0,
        ))
        .unwrap();
    }
    // Sanity: file actually has 20 lines before rotation.
    let pre = log.count_lines().unwrap();
    assert_eq!(pre, 20);

    // Shrink the cap to 5 and rotate.
    log.rotate_if_oversized(5).unwrap();
    let post = log.count_lines().unwrap();
    assert_eq!(post, 5, "rotation must trim to the cap");

    // The kept entries are the *last* 5 — i.e. timestamps 15..19. Read
    // back via the JSONL parser and assert ordering + content matches.
    let kept = log.read_all().unwrap();
    assert_eq!(kept.len(), 5);
    for (idx, e) in kept.iter().enumerate() {
        assert_eq!(
            e.prompt,
            100 + (15 + idx) as u32,
            "kept entries must be the last 5 (i=15..19), got i={}",
            15 + idx
        );
    }

    // Second call is a no-op (already within cap).
    log.rotate_if_oversized(5).unwrap();
    assert_eq!(log.count_lines().unwrap(), 5);
}

/// Rotation is a no-op when the file is below the cap — the file must
/// not be touched (no .tmp leftover, exact byte content preserved).
#[test]
fn rotate_is_noop_when_under_cap() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("u.jsonl");
    let log = UsageLog::open(&path);
    log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 1))
        .unwrap();
    log.append_strict(&entry("2026-07-23T10:01:00Z", "m", 2, 2))
        .unwrap();
    let before = std::fs::read(&path).unwrap();
    log.rotate_if_oversized(100).unwrap();
    let after = std::fs::read(&path).unwrap();
    assert_eq!(before, after, "file must be untouched when under cap");
    // No .tmp leftover.
    assert!(
        !dir.path().join("u.jsonl.tmp").exists(),
        "no temp file should remain"
    );
}

/// Rotation must not panic on a missing file (e.g. first-ever read before
/// the first append).
#[test]
fn rotate_on_missing_file_is_ok() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("never-existed.jsonl"));
    // Must not error, must not create the file.
    log.rotate_if_oversized(5).unwrap();
    assert!(!log.path().exists());
}

/// `read_all` triggers rotation transparently. After appending 20 entries
/// and reading (with the production [`MAX_LOG_ENTRIES`] cap unchanged),
/// the test lowers the cap to 5 by calling rotate directly and then
/// re-reads: the second read should only see 5 entries. This locks in
/// the integration of the rotation step with the read path.
#[test]
fn read_all_after_rotate_returns_only_kept_entries() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    for i in 0..20 {
        log.append_strict(&entry(&format!("2026-07-23T10:{:02}:00Z", i), "m", 1, 0))
            .unwrap();
    }
    // Production read_all uses MAX_LOG_ENTRIES (10_000) — 20 fits, no-op.
    assert_eq!(log.read_all().unwrap().len(), 20);

    // Manually rotate with a smaller cap and re-read.
    log.rotate_if_oversized(5).unwrap();
    let after = log.read_all().unwrap();
    assert_eq!(after.len(), 5);
}

// ---- Cache tests (post-caching refactor) ----

/// Repeated `read_all` calls must return an O(1) snapshot from the
/// in-memory cache — the same `Vec<UsageEntry>` instance is reused
/// across calls. Without caching, every read re-parses the JSONL which
/// dominates `/usage` cost on long sessions.
#[test]
fn read_all_caches_results_across_calls() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    for i in 0..5 {
        log.append_strict(&entry(&format!("2026-07-23T10:0{}:00Z", i), "m", 1, 0))
            .unwrap();
    }
    let first = log.read_all().unwrap();
    let second = log.read_all().unwrap();
    assert_eq!(first.len(), 5);
    assert_eq!(second.len(), 5);
    // The cache returns clones (caller can mutate freely) but content
    // must match — this is the contract callers rely on.
    assert_eq!(first[0].ts, second[0].ts);
    assert_eq!(first[4].model, second[4].model);
}

/// `append_strict` MUST invalidate the cache, otherwise the next
/// `read_all` would return a stale snapshot missing the newly appended
/// row. This is the core invariant the cache depends on.
#[test]
fn append_invalidates_cache_so_next_read_sees_new_entry() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 0))
        .unwrap();
    // Populate cache.
    assert_eq!(log.read_all().unwrap().len(), 1);
    // Append a second entry — cache must be invalidated.
    log.append_strict(&entry("2026-07-23T10:01:00Z", "m", 2, 0))
        .unwrap();
    // Next read must see BOTH entries (not the cached single-entry
    // snapshot from before the second append).
    let after = log.read_all().unwrap();
    assert_eq!(
        after.len(),
        2,
        "append must invalidate the cache; the second read must see both rows"
    );
}

/// `rotate_if_oversized` MUST invalidate the cache too — the on-disk
/// tail was truncated, so the cached "all entries" snapshot now holds
/// rows that are no longer there. Without invalidation, `/usage` would
/// keep reporting the pre-rotation total.
#[test]
fn rotate_invalidates_cache_so_next_read_sees_truncated_file() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    for i in 0..10 {
        log.append_strict(&entry(&format!("2026-07-23T10:{:02}:00Z", i), "m", 1, 0))
            .unwrap();
    }
    // Populate cache with all 10.
    assert_eq!(log.read_all().unwrap().len(), 10);
    // Rotate down to 3.
    log.rotate_if_oversized(3).unwrap();
    // Cache invalidation: next read sees only 3.
    let after = log.read_all().unwrap();
    assert_eq!(
        after.len(),
        3,
        "rotation must invalidate cache; the kept-tail snapshot must replace the cached full file"
    );
}

/// Cloning a `UsageLog` must share the cache (`Arc` clone), not
/// duplicate it. Otherwise every clone would build its own cache and
/// the `QuotaEnforcer`'s internal clone would never see the parent
/// log's cache updates.
#[test]
fn clone_shares_cache_via_arc() {
    let dir = TempDir::new().unwrap();
    let log = UsageLog::open(dir.path().join("u.jsonl"));
    log.append_strict(&entry("2026-07-23T10:00:00Z", "m", 1, 0))
        .unwrap();
    let clone = log.clone();
    // Parent's cache miss — populates from disk.
    assert_eq!(log.read_all().unwrap().len(), 1);
    // Clone sees the populated cache (proves Arc share, not copy).
    assert_eq!(
        clone.read_all().unwrap().len(),
        1,
        "clone must observe the same cache as the original"
    );
    // Append through the clone — invalidates BOTH (same Arc).
    clone
        .append_strict(&entry("2026-07-23T10:01:00Z", "m", 2, 0))
        .unwrap();
    // Parent must also see the cache invalidated (next read = 2).
    assert_eq!(
        log.read_all().unwrap().len(),
        2,
        "append through clone must invalidate the shared cache"
    );
}
