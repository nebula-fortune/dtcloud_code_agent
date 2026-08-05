use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static ATOMIC_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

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
/// 注：`mode` 仅在 Unix（`#[cfg(unix)]`）分支用于设置文件权限；Windows 下
/// 无文件权限概念，该参数不参与逻辑。`#[allow(unused_variables)]` 抑制
/// Windows 编译时的 "unused variable" 警告。
#[allow(unused_variables)]
pub fn atomic_write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_else(|| {
        // `Path::new("name")` has no parent — fall back to the current
        // directory so the file create succeeds in tests using bare names.
        PathBuf::from(".")
    });
    if !parent.as_os_str().is_empty() && parent != Path::new("/") {
        std::fs::create_dir_all(&parent)?;
    }

    let counter = ATOMIC_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(match path.extension() {
        Some(ext) => format!(
            "{}.tmp.{}.{}",
            ext.to_string_lossy(),
            std::process::id(),
            counter
        ),
        None => format!("tmp.{}.{}", std::process::id(), counter),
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
