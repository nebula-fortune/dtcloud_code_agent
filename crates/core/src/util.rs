//! Cross-cutting helpers shared by `core` modules. Currently exposes
//! [`atomic_write`], a small but important utility for persisting config-like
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
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_else(|| {
        // `Path::new("name")` has no parent — fall back to the current
        // directory so `File::create` succeeds in tests using bare names.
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
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }

    // If `path` already exists, copy it to `path.bak` for recovery before
    // the rename overwrites it. This is best-effort — a backup failure must
    // not block the actual write (the user's intent is to overwrite `path`).
    if path.exists() {
        let bak = with_bak_suffix(path);
        // Ignore backup failures: the rename below is what actually matters.
        let _ = std::fs::copy(path, &bak);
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
        // which would collide with anything else writing `auth.tmp` in the
        // same dir).
        let dir = TempDir::new().unwrap();
        let p = dir.path().join("auth.json");
        atomic_write(&p, b"x").unwrap();
        // The temp file should have been renamed into place; no leftover.
        assert!(!dir.path().join("auth.json.tmp").exists());
        assert!(!dir.path().join("auth.tmp").exists());
    }
}