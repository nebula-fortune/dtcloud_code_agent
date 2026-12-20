use super::paths::home_dir_from;
use super::{atomic_write, dtcloud_data_dir, redact_secrets, safe_env_subset};
use std::borrow::Cow;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn atomic_write_creates_file() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("a.txt");
    atomic_write(&p, b"hello").unwrap();
    let got = std::fs::read(&p).unwrap();
    assert_eq!(got, b"hello");
    // No .tmp leftover.
    assert!(!dir.path().join("a.tmp").exists());
    // No .bak when there was nothing to back up.
    assert!(!dir.path().join("a.txt.bak").exists());
}

#[test]
fn atomic_write_overwrites_existing() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("auth.json");
    std::fs::write(&p, br#"{"v":1}"#).unwrap();
    atomic_write(&p, br#"{"v":2}"#).unwrap();
    let got = std::fs::read(&p).unwrap();
    assert_eq!(got, br#"{"v":2}"#, "must overwrite previous contents");
}

#[test]
fn atomic_write_keeps_backup_of_old_content() {
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("auth.json");
    std::fs::write(&p, br#"{"old":true}"#).unwrap();
    atomic_write(&p, br#"{"new":true}"#).unwrap();
    let got = std::fs::read(&p).unwrap();
    assert_eq!(got, br#"{"new":true}"#);
    let bak_path = dir.path().join("auth.json.bak");
    let bak = std::fs::read(&bak_path).unwrap();
    assert_eq!(
        bak, br#"{"old":true}"#,
        "previous content must be preserved at .bak"
    );
}

#[test]
fn atomic_write_writes_arbitrary_bytes() {
    // Includes a NUL, a newline, and high-bit bytes — must round-trip
    // exactly (auth.json is JSON today but the helper is generic).
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("blob.bin");
    let payload: Vec<u8> = (0..=255u8).collect();
    atomic_write(&p, &payload).unwrap();
    let got = std::fs::read(&p).unwrap();
    assert_eq!(got, payload);
}

#[test]
fn atomic_write_handles_bare_filename() {
    // `Path::new("plain.txt")` has no parent directory component — the
    // helper must not panic on `create_dir_all("")` and must write to
    // the cwd. We use a TempDir cwd so the test is hermetic. The cwd is
    // process-global, so serialize against every other chdir-ing test.
    let _cwd_guard = super::cwd_lock();
    let dir = TempDir::new().unwrap();
    let prev_cwd = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let res = atomic_write(Path::new("plain.txt"), b"hello bare");
    std::env::set_current_dir(&prev_cwd).unwrap();
    res.unwrap();
    let got = std::fs::read(dir.path().join("plain.txt")).unwrap();
    assert_eq!(got, b"hello bare");
}

#[test]
fn atomic_write_replaces_extension_correctly_for_tmp() {
    // `with_extension` semantics matter for the temp file path. For
    // `auth.json` the temp must be `auth.json.tmp` (NOT `auth.tmp`,
    // which would collide with anything else writing `auth.tmp` in
    // the same dir).
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("auth.json");
    atomic_write(&p, b"x").unwrap();
    // The temp file should have been renamed into place; no leftover.
    assert!(!dir.path().join("auth.json.tmp").exists());
    assert!(!dir.path().join("auth.tmp").exists());
}

#[cfg(unix)]
#[test]
fn atomic_write_creates_file_with_0600_mode() {
    // Regression: round-2's atomicity fix used `File::create`, which
    // honors the process umask (typically 0o644 on Linux distros).
    // That meant the OAuth bearer sat world-readable for the lifetime
    // of the temp file before the rename. The fix: create the temp
    // file via `OpenOptionsExt::mode(0o600)` so the permissions are
    // never world-readable, regardless of umask.
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("auth.json");
    atomic_write(&p, b"sensitive").unwrap();
    let meta = std::fs::metadata(&p).unwrap();
    let mode = meta.permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "atomic_write must default to 0o600 mode");
}

#[cfg(unix)]
#[test]
fn atomic_write_backup_also_gets_0600() {
    // Re-apply the requested mode to the .bak file even when the
    // source file inherited a wider mode from an older dtcode that
    // didn't enforce 0o600.
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let p = dir.path().join("auth.json");
    std::fs::write(&p, b"old").unwrap();
    // Pre-existing file with a wider mode (simulates legacy file).
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
    atomic_write(&p, b"new").unwrap();
    let bak = dir.path().join("auth.json.bak");
    let mode = std::fs::metadata(&bak).unwrap().permissions().mode() & 0o777;
    assert_eq!(
        mode, 0o600,
        ".bak file must also be 0o600, not inherit umask"
    );
}

// ---- home_dir / dtcloud_data_dir resolution matrix ----
//
// These used to mutate the process-global `$HOME` / `%USERPROFILE%` under
// `#[serial]`, but `serial_test` only serializes against *other* `#[serial]`
// tests — the remaining ~750 parallel tests (session_store, distill, batcher,
// anything resolving a path through `home_dir`) kept racing the mutation
// window, which was a recurring source of random CI failures. The lookup
// logic now lives in the pure `home_dir_from` helper (paths.rs) and these
// tests feed it explicit values — zero env mutation, zero cross-test
// coupling. `dtcloud_data_dir` itself is a thin `.join(".dtcloud-code")`
// over `home_dir`, so asserting the composed path keeps the same coverage.

#[test]
fn home_dir_returns_none_when_home_and_userprofile_unset() {
    // Round-2 fixed `quota_log::default_path()` to surface a warning
    // when $HOME is unset instead of silently falling back to `.`,
    // but the same anti-pattern persisted in 4 other call sites
    // (session_store, dtcloud::dtcloud_code_dir, memory::db_path,
    // bash::dirs_like_bg_dir). This helper funnels them all through a
    // single, loudly-warned lookup.
    //
    // 必须**同时**覆盖 HOME 和 USERPROFILE 都缺失的情况：Windows 下
    // dtcloud_data_dir 会从 USERPROFILE 回退，只缺 HOME 测不出"真没有
    // home"的情况。
    assert!(
        home_dir_from(None, None).is_none(),
        "HOME and USERPROFILE both unset -> must return None, not fall back to cwd"
    );
}

#[test]
fn home_dir_returns_path_when_home_set() {
    let h = std::ffi::OsStr::new("/tmp/fake-home-for-dtcloud-data-dir-test");
    let got = home_dir_from(Some(h), None).expect("HOME set -> must return Some");
    assert_eq!(got, std::path::PathBuf::from(h));
    // dtcloud_data_dir composes `.dtcloud-code` onto whatever home_dir
    // resolves — pin the composition too.
    assert_eq!(
        got.join(".dtcloud-code"),
        std::path::PathBuf::from("/tmp/fake-home-for-dtcloud-data-dir-test").join(".dtcloud-code")
    );
}

#[test]
fn home_dir_returns_none_when_home_empty_and_no_userprofile() {
    // An empty HOME string is treated as unset — empty is as
    // nonsensical as missing for our purposes (home-dir-shaped paths
    // can't be derived from `""`)。此时应回退 USERPROFILE；只有
    // USERPROFILE 也没设时才返回 None。
    let empty = std::ffi::OsStr::new("");
    assert!(
        home_dir_from(Some(empty), None).is_none(),
        "HOME empty and USERPROFILE unset -> must return None"
    );
    // ...but an empty HOME must not shadow a valid USERPROFILE.
    let up = std::ffi::OsStr::new("/tmp/fake-userprofile");
    assert_eq!(
        home_dir_from(Some(empty), Some(up)),
        Some(std::path::PathBuf::from(up)),
        "empty HOME must fall through to USERPROFILE"
    );
}

#[test]
fn home_dir_falls_back_to_userprofile_when_home_unset() {
    // Windows 原生环境（cmd/PowerShell）下 $HOME 通常不存在，
    // 应回退到 %USERPROFILE%。HOME 优先级仍最高。
    let up = std::ffi::OsStr::new("/tmp/fake-userprofile");
    assert_eq!(
        home_dir_from(None, Some(up)),
        Some(std::path::PathBuf::from(up)),
        "HOME unset 时必须回退 USERPROFILE，而不是返回 None"
    );
    let home = std::ffi::OsStr::new("/tmp/real-home-wins");
    assert_eq!(
        home_dir_from(Some(home), Some(up)),
        Some(std::path::PathBuf::from(home)),
        "HOME set 时 HOME 优先，USERPROFILE 不参与"
    );
}

/// Smoke test on the real env-reading wrapper: with the ambient `$HOME`
/// set (always true in dev/CI shells), `dtcloud_data_dir` must resolve to
/// `$HOME/.dtcloud-code`. Doesn't mutate anything — reads only.
#[test]
fn dtcloud_data_dir_matches_ambient_home() {
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            let got = dtcloud_data_dir().expect("ambient HOME set -> Some");
            assert_eq!(got, std::path::PathBuf::from(home).join(".dtcloud-code"));
        }
    }
}

#[test]
fn redact_secrets_strips_bearer_header() {
    let body = "401 Unauthorized: missing or invalid Authorization: Bearer abcdefghijklmnop1234567890 token";
    let out = redact_secrets(body);
    assert!(out.contains("<redacted-credential>"));
    assert!(
        !out.contains("abcdefghijklmnop1234567890"),
        "the literal bearer value must NOT appear in the redacted output"
    );
}

#[test]
fn redact_secrets_strips_x_api_key_header() {
    let body = "x-api-key: sk-ant-abcdefghijklmnop1234567890 in error body";
    let out = redact_secrets(body);
    assert!(
        !out.contains("sk-ant-abcdefghijklmnop1234567890"),
        "x-api-key value must be stripped"
    );
}

#[test]
fn redact_secrets_strips_openai_key() {
    let body = "err: invalid api key sk-proj1234567890abcdefghijklmnopqrstuvwxyz used";
    let out = redact_secrets(body);
    assert!(out.contains("<redacted-openai-key>"));
    assert!(
        !out.contains("sk-proj1234567890abcdefghijklmnopqrstuvwxyz"),
        "OpenAI key tail must NOT appear"
    );
}

#[test]
fn redact_secrets_strips_anthropic_key() {
    let body = "x-api-key: sk-ant-api03-1234567890abcdefghijklmnop detected";
    let out = redact_secrets(body);
    // The body has both an x-api-key header AND a sk-ant- prefix.
    // The header matcher wins first (longest contiguous span) —
    // either way the literal key must be gone and a placeholder
    // must replace it.
    assert!(
        out.contains("<redacted-credential>") || out.contains("<redacted-anthropic-key>"),
        "Anthropic key must be replaced with a placeholder"
    );
    assert!(
        !out.contains("sk-ant-api03-1234567890abcdefghijklmnop"),
        "Anthropic key tail must NOT appear"
    );
}

#[test]
fn redact_secrets_strips_anthropic_key_when_only_prefix_present() {
    // Body without `x-api-key` header text — only the prefix form
    // is visible. The `sk-ant-` matcher should still catch it.
    let body = "err: invalid bearer sk-ant-api03-1234567890abcdefghijklmnop";
    let out = redact_secrets(body);
    assert!(
        out.contains("<redacted-anthropic-key>"),
        "Anthropic prefix-only body should redact with anthropic placeholder; got: {out:?}"
    );
    assert!(
        !out.contains("sk-ant-api03-1234567890abcdefghijklmnop"),
        "Anthropic key tail must NOT appear"
    );
}

#[test]
fn redact_secrets_strips_env_style_assignments() {
    let body = "env: ANTHROPIC_API_KEY=sk-test-1234abcd and MY_TOKEN=shhh";
    let out = redact_secrets(body);
    // The name is preserved (`ANTHROPIC_API_KEY=`) and only the
    // value bytes are scrubbed — by design, error bodies should
    // still read clearly.
    assert!(out.contains("ANTHROPIC_API_KEY=<redacted>"));
    assert!(out.contains("MY_TOKEN=<redacted>"));
    assert!(
        !out.contains("sk-test-1234abcd"),
        "env-style value must be stripped"
    );
    assert!(!out.contains("shhh"), "env-style value must be stripped");
}

#[test]
fn redact_secrets_no_secret_returns_borrowed() {
    // Common case: error body without any credentials.
    let body = "404 Not Found: model gpt-99 does not exist";
    let out = redact_secrets(body);
    assert!(
        matches!(out, Cow::Borrowed(_)),
        "no secret -> Cow::Borrowed"
    );
    assert_eq!(out.as_ref(), body);
}

#[test]
fn redact_secrets_does_not_strip_benign_text() {
    // `skeleton` in prose, no headers, no env-style assignments:
    // the redaction pass must find nothing to scrub.
    //
    // Note: `key=value` (lowercase, no underscore prefix) WOULD
    // trigger our env-assignment matcher because `KEY` is in the
    // match set case-insensitively — that's by design (the brief
    // explicitly says "any env var whose name contains KEY").
    let body = "stack trace: skeleton's skeleton.txt at frame 0xdeadbeef, alpha=beta gamma=delta";
    let out = redact_secrets(body);
    assert!(
        matches!(out, Cow::Borrowed(_)),
        "benign error body with no credential shape must be borrowed; got {out:?}"
    );
}

/// M5: `redact_secrets` is non-idempotent w.r.t. env-style assignments
/// unless it skips already-redacted placeholders. The bash output cleaner
/// runs an inline token matcher first (which leaves `<redacted-openai-key>`
/// tags), then pipes the result through `redact_secrets`. Without this
/// guard, the env-style matcher would consume `<redacted-openai-key>` as
/// the new value and shrink the more-specific tag down to a generic
/// `<redacted>`. Locking the witness in: callers can chain us behind
/// any other redact pass without losing the more-specific tag.
#[test]
fn redact_secrets_skips_already_redacted_env_values() {
    // Imagine the inline bash cleaner replaced `sk-abc...` with
    // `<redacted-openai-key>`. The env-style matcher would naively
    // re-match `OPENAI_API_KEY=<redacted-openai-key>` and rewrite the
    // placeholder; the placeholder-skip keeps the tag intact.
    let body = "OPENAI_API_KEY=<redacted-openai-key>";
    let out = redact_secrets(body);
    assert!(
        out.contains("OPENAI_API_KEY=<redacted-openai-key>"),
        "already-redacted env-style value must be preserved verbatim; got: {out:?}"
    );
}

#[cfg(test)]
mod safe_env_subset_tests {
    use super::*;
    use crate::util::is_safe_env_var_name;

    #[test]
    fn safe_env_subset_only_includes_whitelisted_keys() {
        let subset = safe_env_subset();
        for (k, _) in &subset {
            let upper = k.to_uppercase();
            assert!(
                !upper.contains("KEY")
                    && !upper.contains("TOKEN")
                    && !upper.contains("SECRET")
                    && !upper.contains("PASSWORD"),
                "safe_env_subset 不应包含敏感键: {k}"
            );
        }
        // 返回的每条 (k,v) 都非空
        for (k, v) in &subset {
            assert!(!k.is_empty());
            assert!(!v.is_empty());
        }
        // 每个键至多出现一次，且都在白名单内。
        let mut keys: Vec<&str> = subset.iter().map(|(k, _)| k.as_str()).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(before, keys.len(), "白名单里两个变量同值时不应丢掉其中一个");
        for k in keys {
            assert!(is_safe_env_var_name(k), "{k} 应在白名单内");
        }
    }

    #[test]
    fn safe_env_var_name_is_the_whitelist() {
        for name in ["PATH", "HOME", "LANG", "TZ", "TMPDIR"] {
            assert!(is_safe_env_var_name(name), "{name} 应在白名单内");
        }
        for name in [
            "OPENAI_API_KEY",
            "DATABASE_URL",
            "GITHUB_TOKEN",
            "",
            "PATH_EXTRA",
        ] {
            assert!(!is_safe_env_var_name(name), "{name} 不应在白名单内");
        }
        // Unix 上变量名区分大小写；Windows 上 `${Path}` 就是 PATH。
        assert_eq!(is_safe_env_var_name("Path"), cfg!(windows));
        // Windows 系统变量在 Windows 上属于白名单（node / PowerShell 没有它们
        // 起不来），Unix 上不存在这些变量、也不属于。
        assert_eq!(is_safe_env_var_name("SystemRoot"), cfg!(windows));
        assert_eq!(
            is_safe_env_var_name("SystemRoot".to_uppercase().as_str()),
            cfg!(windows)
        );
        assert_eq!(is_safe_env_var_name("PATHEXT"), cfg!(windows));
        assert_eq!(is_safe_env_var_name("APPDATA"), cfg!(windows));
        assert_eq!(is_safe_env_var_name("USERPROFILE"), cfg!(windows));
    }
}

/// Windows canonicalize() 返回 verbatim 路径（`\\?\` 前缀），展示层必须去掉。
/// 纯字符串逻辑，跨平台可测。
#[cfg(test)]
mod normalize_display_path_tests {
    use super::super::normalize_display_path;
    use super::super::paths::strip_verbatim_prefix;
    use std::path::Path;

    #[test]
    fn strips_drive_verbatim_prefix() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\D:\码云专用同步文件夹\dtcloud_code").as_deref(),
            Some(r"D:\码云专用同步文件夹\dtcloud_code")
        );
    }

    #[test]
    fn strips_unc_verbatim_prefix_to_unc() {
        assert_eq!(
            strip_verbatim_prefix(r"\\?\UNC\svr\share\dir").as_deref(),
            Some(r"\\svr\share\dir")
        );
    }

    #[test]
    fn leaves_plain_paths_untouched() {
        assert_eq!(strip_verbatim_prefix(r"D:\plain\path"), None);
        assert_eq!(strip_verbatim_prefix("/home/user/proj"), None);
        assert_eq!(strip_verbatim_prefix(r"\\svr\share"), None);
        // 前缀必须是完整 `\\?\`，`\\?` 单独出现不算。
        assert_eq!(strip_verbatim_prefix(r"D:\?weird"), None);
    }

    #[test]
    fn normalize_display_path_round_trips_through_path() {
        let verbatim = Path::new(r"\\?\D:\码云专用同步文件夹\dtcloud_code");
        assert_eq!(
            normalize_display_path(verbatim),
            r"D:\码云专用同步文件夹\dtcloud_code"
        );
        assert_eq!(
            normalize_display_path(Path::new("/home/user/proj")),
            "/home/user/proj"
        );
    }
}
