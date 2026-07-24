//! Cross-cutting helpers shared by `core` modules. Currently exposes
//! [`atomic_write`] and [`atomic_write_with_mode`] for persisting config-like
//! files (OAuth tokens, last-session pointer, ...) without ever leaving the
//! file half-written if the process is killed mid-write.
//!
//! Pattern mirrors `crates/config/src/credentials.rs::set_in` (temp file +
//! rename + 0600 chmod) — pulling it into one place avoids drift between
//! auth/session-store/quota-log writers and gives the existing call sites a
//! single, well-tested primitive.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Atomic write: stage `bytes` at `path.tmp`, then `rename(2)` over `path`.
///
/// On Unix, `rename(2)` is atomic on the same filesystem — a reader
/// (`auth::load_store`, `session_store::load_last_session`) sees either the
/// old contents or the new contents, never a half-written truncation. This
/// matters because the files we write hold OAuth bearer tokens
/// (`auth.json`) and the session-resume pointer (`last_session.json`):
/// truncating either silently loses the user's session.
///
/// On Unix the temp file (and, when applicable, the `.bak` backup) are
/// created with mode `0o600` so the bearer token is never world-readable,
/// even for the brief window between the temp file appearing on disk and
/// the final rename. The previous behavior used `File::create` which
/// honors the process umask (typically `0o644` on Linux distros), so the
/// OAuth bearer sat world-readable for the lifetime of the temp file — a
/// regression after the round-2 atomicity fix.
///
/// If `path` already exists at the moment of the rename, the previous
/// content is backed up at `path.bak` first so an unwary user can recover
/// the prior state from `path.bak` if a botched write was the only thing
/// preserved.
///
/// `sync_all` is called before the rename so the bytes hit disk (not just
/// the page cache) before the rename makes them visible. Without that,
/// a power loss between `rename` and the kernel's async flush could still
/// surface zeros.
///
/// Returns the underlying I/O error verbatim so callers can decide whether
/// to surface it (production callers log + swallow; tests assert). The
/// `path.bak` write is best-effort: if the backup itself fails we still
/// proceed with the rename, since the user's intent is to overwrite `path`.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_with_mode(path, bytes, 0o600)
}

/// Atomic write with an explicit Unix file mode. On non-Unix platforms
/// `mode` is ignored and the file is created with default permissions.
///
/// Use [`atomic_write`] for the common case (OAuth-style secrets, session
/// pointers — anything user-private). This variant exists for tool-call
/// output files (edit_file, apply_patch, write_file) that need a wider
/// mode so collaborators can read them, or for future callers that want
/// `0o644` deliberately.
pub fn atomic_write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_else(|| {
        // `Path::new("name")` has no parent — fall back to the current
        // directory so the file create succeeds in tests using bare names.
        PathBuf::from(".")
    });
    if !parent.as_os_str().is_empty() && parent != Path::new("/") {
        std::fs::create_dir_all(&parent)?;
    }

    let tmp = path.with_extension(match path.extension() {
        Some(ext) => format!("{}.tmp", ext.to_string_lossy()),
        None => "tmp".to_string(),
    });

    // Write + fsync the temp file first so the bytes are durable before the
    // rename makes them visible to readers.
    #[cfg(unix)]
    let mut f = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(mode)
            .open(&tmp)?
    };
    #[cfg(not(unix))]
    let mut f = std::fs::File::create(&tmp)?;

    f.write_all(bytes)?;
    f.sync_all()?;

    // If `path` already exists, copy it to `path.bak` for recovery before
    // the rename overwrites it. This is best-effort — a backup failure must
    // not block the actual write (the user's intent is to overwrite `path`).
    if path.exists() {
        let bak = with_bak_suffix(path);
        // `std::fs::copy` copies the source's mode, which may NOT be 0o600
        // (the previous version of `auth.json` could have been written
        // world-readable by an older dtcode). Re-apply the requested mode
        // explicitly so the backup also stays user-private.
        if std::fs::copy(path, &bak).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&bak) {
                    let mut perms = meta.permissions();
                    perms.set_mode(mode);
                    let _ = std::fs::set_permissions(&bak, perms);
                }
            }
        }
    }

    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Build `<path>.bak` by appending `.bak`. We don't go through
/// `with_extension` because it would *replace* the existing extension
/// (e.g. `auth.json` → `auth.bak` instead of `auth.json.bak`, which loses
/// the file-type hint).
fn with_bak_suffix(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

/// Resolve `$HOME/.dtcloud-code` for callers that need a writable data
/// directory (sessions.db, memory.db, usage.jsonl, scaffold state, ...).
///
/// Returns `Some(path)` when `$HOME` is set and non-empty. Returns `None`
/// and emits a single `tracing::warn!` when `$HOME` is unset or empty —
/// callers then decide whether to skip the operation (e.g. quota log:
/// no-op is fine) or to hard-fail (e.g. session_store: agent can't run
/// without sessions.db so it panics with a clear message).
///
/// We deliberately do NOT silently fall back to `.` (the process's cwd).
/// Doing so drops the user's data into whatever directory the agent was
/// launched from, which is almost always the project they're working on —
/// that leakage is worse than a noisy failure. Centralizing the lookup
/// here keeps all four call sites in lock-step.
#[must_use]
pub fn dtcloud_data_dir() -> Option<PathBuf> {
    match std::env::var_os("HOME") {
        Some(h) if !h.is_empty() => Some(PathBuf::from(h).join(".dtcloud-code")),
        _ => {
            tracing::warn!("$HOME unset; dtcloud data dir disabled");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        // the cwd. We use a TempDir cwd so the test is hermetic.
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

    #[test]
    fn dtcloud_data_dir_returns_none_when_home_unset() {
        // Round-2 fixed `quota_log::default_path()` to surface a warning
        // when $HOME is unset instead of silently falling back to `.`,
        // but the same anti-pattern persisted in 4 other call sites
        // (session_store, dtcloud::dtcloud_code_dir, memory::db_path,
        // bash::dirs_like_bg_dir). This helper funnels them all through a
        // single, loudly-warned lookup.
        let prev = std::env::var_os("HOME");
        // SAFETY: hermetic single-process test isolation. `std::env`
        // mutation is unsafe in 2024+; we save+restore and keep the
        // unsafe block minimal.
        unsafe {
            std::env::remove_var("HOME");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev.as_ref() {
            unsafe {
                std::env::set_var("HOME", p);
            }
        }
        assert!(
            got.is_none(),
            "HOME unset -> dtcloud_data_dir must return None, not fall back to cwd"
        );
    }

    #[test]
    fn dtcloud_data_dir_returns_path_when_home_set() {
        let prev = std::env::var_os("HOME");
        unsafe {
            std::env::set_var("HOME", "/tmp/fake-home-for-dtcloud-data-dir-test");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev {
            unsafe {
                std::env::set_var("HOME", p);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }
        let p = got.expect("HOME set -> dtcloud_data_dir must return Some");
        assert_eq!(
            p,
            std::path::PathBuf::from("/tmp/fake-home-for-dtcloud-data-dir-test")
                .join(".dtcloud-code")
        );
    }

    #[test]
    fn dtcloud_data_dir_returns_none_when_home_empty() {
        // An empty HOME string is treated as unset — empty is as
        // nonsensical as missing for our purposes (home-dir-shaped paths
        // can't be derived from `""`).
        let prev = std::env::var_os("HOME");
        unsafe {
            std::env::set_var("HOME", "");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev {
            unsafe {
                std::env::set_var("HOME", p);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }
        assert!(
            got.is_none(),
            "HOME empty -> dtcloud_data_dir must return None"
        );
    }
}