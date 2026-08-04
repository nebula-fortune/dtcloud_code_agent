//! Cross-cutting helpers shared by `core` modules. Currently exposes
//! [`atomic_write`] and [`atomic_write_with_mode`] for persisting config-like
//! files (OAuth tokens, last-session pointer, ...) without ever leaving the
//! file half-written if the process is killed mid-write.
//!
//! Pattern mirrors `crates/config/src/credentials.rs::set_in` (temp file +
//! rename + 0600 chmod) — pulling it into one place avoids drift between
//! auth/session-store/quota-log writers and gives the existing call sites a
//! single, well-tested primitive.

use std::borrow::Cow;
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

/// Resolve the user's home directory across platforms.
///
/// 查找顺序：`$HOME` 优先（Unix 通用，Windows 下 Git Bash/MSYS/WSL 也会设）；
/// `$HOME` 缺失或为空时，Windows 回退到 `%USERPROFILE%`（原生 cmd/PowerShell
/// 环境下 `$HOME` 通常不存在，`USERPROFILE` 才是用户主目录的标准位置）。
///
/// 注意：刻意**不**回退到进程 cwd。把用户数据写进 agent 启动时的任意目录
/// （几乎总是用户正在开发的项目）比报错更糟。`USERPROFILE` 不是 cwd，是
/// Windows 上与 `$HOME` 语义等价的用户主目录，回退到它是正确行为。
///
/// 返回 `None`（并打一条 `tracing::warn!`）当两个变量都没有，由调用方决定
/// 是跳过（如 quota log）还是硬失败（如 session_store 没 sessions.db 跑不起来）。
#[must_use]
pub fn home_dir() -> Option<PathBuf> {
    if let Some(h) = std::env::var_os("HOME") {
        if !h.is_empty() {
            return Some(PathBuf::from(h));
        }
    }
    // Windows 原生环境（cmd/PowerShell）下 $HOME 一般不存在，回退 USERPROFILE。
    if let Some(u) = std::env::var_os("USERPROFILE") {
        if !u.is_empty() {
            return Some(PathBuf::from(u));
        }
    }
    tracing::warn!("neither $HOME nor %USERPROFILE% set; home dir disabled");
    None
}

/// Resolve `<home>/.dtcloud-code` for callers that need a writable data
/// directory (sessions.db, memory.db, usage.jsonl, scaffold state, ...).
///
/// 基于 [`home_dir()`]；当 home 无法解析时返回 `None`（见其文档）。
/// 调用方决定是跳过操作（如 quota log: no-op 即可）还是硬失败（如
/// session_store 没 sessions.db 跑不起来，直接 panic 并给清晰报错）。
#[must_use]
pub fn dtcloud_data_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".dtcloud-code"))
}

/// Strip API keys, Bearer tokens, and `KEY=`/`TOKEN=`/`SECRET=` env-style
/// assignments out of a provider error body before it propagates to the
/// LLM. Anthropic's API echoes the `Authorization` header back in 4xx
/// error bodies on misconfigured auth — without redaction, the literal
/// `sk-ant-...` shows up in the model context and gets echoed to the
/// user.
///
/// Returns `Cow::Borrowed` when no redaction was needed (the common case
/// — most error bodies don't contain a key), and `Cow::Owned` when at
/// least one substitution happened. Used as:
///
/// ```ignore
/// let text = r.text().await.unwrap_or_default();
/// let safe = redact_secrets(&text);
/// return Err(CoreError::ProviderError(format!("API error {status}: {safe}")));
/// ```
///
/// Patterns covered:
/// - `Authorization: Bearer <opaque>` / `Authorization: <opaque>`
/// - `x-api-key: <opaque>`
/// - `sk-...` (OpenAI / generic prefix)
/// - `sk-ant-...` (Anthropic prefix)
/// - `KEY=...`, `TOKEN=...`, `SECRET=...`, `PASSWORD=...` env-style
///   assignments (case-insensitive name match; value runs to whitespace
///   or `&` / end-of-string).
///
/// Implementation deliberately uses simple substring scanning — this is
/// loss-bearing by design (we'd rather over-redact than leak). Anything
/// fancier (full syntax-tree parsing) belongs in a dedicated secrets
/// scanner; pulling the `regex` crate into core for one-off use would be
/// overkill here.
pub fn redact_secrets(input: &str) -> Cow<'_, str> {
    if input.is_empty() {
        return Cow::Borrowed(input);
    }

    // The fast path: only build an owned String if a scan finds a hit.
    if !needs_redaction(input) {
        return Cow::Borrowed(input);
    }

    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    let mut any_change = false;
    while !rest.is_empty() {
        match find_redaction_start(rest) {
            None => {
                out.push_str(rest);
                break;
            }
            Some(RedactHit::Plain {
                start,
                len,
                replacement,
            }) => {
                any_change = true;
                out.push_str(&rest[..start]);
                out.push_str(replacement);
                rest = &rest[start + len..];
            }
            Some(RedactHit::EnvAssignment {
                name_start: _,
                name_end,
                value_end,
            }) => {
                any_change = true;
                // Preserve `NAME=` for readability; replace the value
                // body with `<redacted>`. The replacement literal has no
                // alignment with the original value length — that's
                // intentional (we'd rather not leak the byte count).
                out.push_str(&rest[..name_end]);
                out.push_str("<redacted>");
                rest = &rest[value_end..];
            }
        }
    }

    if any_change {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(input)
    }
}

/// Internal categorization of a redaction site. Used by [`redact_secrets`]
/// to assemble the replacement text — `Plain` covers headers and `sk-`
/// prefix tokens where the entire span is replaced with a static label;
/// `EnvAssignment` preserves the `NAME=` prefix so error bodies still
/// read clearly (`ANTHROPIC_API_KEY=<redacted>`).
#[allow(dead_code)] // name_start is the conceptual offset; the assembly only reads name_end
enum RedactHit {
    Plain {
        start: usize,
        len: usize,
        replacement: &'static str,
    },
    EnvAssignment {
        name_start: usize,
        name_end: usize,
        value_end: usize,
    },
}

/// Quick check: does `s` contain any substring that *might* need
/// redaction? Avoids walking the whole string twice on the common
/// no-secret case.
fn needs_redaction(s: &str) -> bool {
    contains_ignore_ascii_case(s, "authorization")
        || contains_ignore_ascii_case(s, "x-api-key")
        || s.contains("sk-")
        || contains_secret_assignment(s)
}

fn contains_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    if haystack.len() < needle_lower.len() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let n = needle_lower.len();
    let needle_bytes = needle_lower.as_bytes();
    for i in 0..=bytes.len() - n {
        if bytes[i..i + n]
            .iter()
            .zip(needle_bytes.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return true;
        }
    }
    false
}

/// Scan `s` for any `NAME=VALUE` where `NAME` matches
/// `KEY|TOKEN|SECRET|PASSWORD` (case-insensitive, with surrounding `[A-Z0-9_]`
/// underscores). Returns true on the first hit.
fn contains_secret_assignment(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'=' && i > 0 {
            // Walk back to find the start of the identifier.
            let mut j = i;
            while j > 0 {
                let prev = bytes[j - 1];
                if (prev as char).is_ascii_alphanumeric() || prev == b'_' {
                    j -= 1;
                } else {
                    break;
                }
            }
            let name = &s[j..i];
            let upper: String = name.to_ascii_uppercase();
            if matches_secret_name(&upper) {
                return true;
            }
            // Skip the '=' and continue scanning past it.
            i += 1;
        } else {
            i += 1;
        }
    }
    false
}

fn matches_secret_name(upper: &str) -> bool {
    // Match the substring KEY/TOKEN/SECRET/PASSWORD anywhere in the name.
    // Uppercase-only ASCII check keeps allocations cheap.
    upper.contains("KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
}

/// Find the next redaction site in `s`. Returns `Some(RedactHit)` or
/// `None` when no further hits exist.
fn find_redaction_start(s: &str) -> Option<RedactHit> {
    // 1) `Authorization: Bearer <opaque>` and `x-api-key: <opaque>`.
    if let Some((start, len)) = find_header_credential(s) {
        return Some(RedactHit::Plain {
            start,
            len,
            replacement: "<redacted-credential>",
        });
    }
    // 2) Anthropic prefixes must be tried before the generic `sk-` pass
    //    so the placeholder reads as `<redacted-anthropic-key>` not
    //    `<redacted-openai-key>`.
    if let Some((start, len)) = find_prefix_token(s, "sk-ant-") {
        return Some(RedactHit::Plain {
            start,
            len,
            replacement: "<redacted-anthropic-key>",
        });
    }
    if let Some((start, len)) = find_prefix_token(s, "sk-") {
        return Some(RedactHit::Plain {
            start,
            len,
            replacement: "<redacted-openai-key>",
        });
    }
    // 3) Env-style assignments.
    if let Some((name_start, name_end, value_end)) = find_secret_assignment(s) {
        return Some(RedactHit::EnvAssignment {
            name_start,
            name_end,
            value_end,
        });
    }
    None
}

/// Find the next `Authorization[:\s]+(Bearer\s+)?<opaque>` or
/// `x-api-key[:\s]+<opaque>` site (case-insensitive). Opaque is
/// `[A-Za-z0-9._\-+/=]{12,}` — long enough that a single typo or stray
/// `the` doesn't trigger.
fn find_header_credential(s: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        // Try `Authorization` (case-insensitive). After matching, expect
        // `: ` (or whitespace), optionally `Bearer ` (the literal token
        // type), then opaque. `Bearer` itself is only 6 alphanumeric
        // chars so it falls short of the 12-char minimum; we still need
        // to skip past it explicitly because subsequent opaque_value_length
        // would otherwise capture only `Bearer` and leave the real
        // credential behind.
        if match_ci_at(bytes, i, b"Authorization").is_some() {
            let header_end = i + b"Authorization".len();
            let mut j = skip_header_separators(bytes, header_end);
            // Optional `Bearer ` or `bearer ` literal token-type prefix.
            if let Some(after_bearer) = match_ci_at_and_skip(bytes, j, b"Bearer") {
                j = skip_header_separators(bytes, after_bearer);
            }
            if let Some(total_len) = opaque_span_length(bytes, j) {
                return Some((i, total_len));
            }
            i += 1;
            continue;
        }
        // Try `x-api-key` (case-insensitive).
        if match_ci_at(bytes, i, b"x-api-key").is_some() {
            let header_end = i + b"x-api-key".len();
            let j = skip_header_separators(bytes, header_end);
            if let Some(total_len) = opaque_span_length(bytes, j) {
                return Some((i, total_len));
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    None
}

/// Match `needle` against `bytes` starting at `start`, case-insensitive.
/// Returns `Some(())` if `needle` aligns at `start`, `None` otherwise.
fn match_ci_at(bytes: &[u8], start: usize, needle: &[u8]) -> Option<()> {
    if start + needle.len() > bytes.len() {
        return None;
    }
    for (k, b) in needle.iter().enumerate() {
        if !bytes[start + k].eq_ignore_ascii_case(b) {
            return None;
        }
    }
    Some(())
}

/// If `needle` aligns at `start` (case-insensitive), return the offset
/// past the needle; otherwise `None`.
fn match_ci_at_and_skip(bytes: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if start + needle.len() > bytes.len() {
        return None;
    }
    for (k, b) in needle.iter().enumerate() {
        if !bytes[start + k].eq_ignore_ascii_case(b) {
            return None;
        }
    }
    Some(start + needle.len())
}

/// Skip `:`, `-`, and ASCII whitespace (header separators).
fn skip_header_separators(bytes: &[u8], mut j: usize) -> usize {
    let n = bytes.len();
    while j < n {
        let b = bytes[j];
        if b == b':' || b == b'-' || (b as char).is_ascii_whitespace() {
            j += 1;
        } else {
            break;
        }
    }
    j
}

/// From position `j`, measure the opaque value span (>= 12 opaque bytes)
/// and return its length.
fn opaque_span_length(bytes: &[u8], j: usize) -> Option<usize> {
    let n = bytes.len();
    let mut k = j;
    while k < n && is_opaque_byte(bytes[k]) {
        k += 1;
    }
    if k - j >= 12 {
        Some(k - j)
    } else {
        None
    }
}

#[inline]
fn is_opaque_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+' | b'/' | b'=')
}

/// Find the next `sk-...` (or `sk-ant-...`) opaque token. The opaque
/// tail is `[A-Za-z0-9_\-]{>=20}` for `sk-` (typical OpenAI keys are 48+
/// chars), `[A-Za-z0-9_\-]{>=10}` for the `sk-ant-` prefix.
fn find_prefix_token(s: &str, prefix: &str) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let prefix_bytes = prefix.as_bytes();
    let min_tail = if prefix == "sk-ant-" { 10 } else { 20 };
    let mut i = 0;
    while i + prefix_bytes.len() <= bytes.len() {
        if bytes[i..i + prefix_bytes.len()] == *prefix_bytes {
            let mut j = i + prefix_bytes.len();
            while j < bytes.len() && is_key_tail_byte(bytes[j]) {
                j += 1;
            }
            if j - (i + prefix_bytes.len()) >= min_tail {
                return Some((i, j - i));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

#[inline]
fn is_key_tail_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Find the next `NAME=VALUE` env-style assignment where NAME matches
/// `KEY|TOKEN|SECRET|PASSWORD` (after uppercasing). Returns
/// `(name_start, name_end_after_eq, value_end)` so the caller can
/// preserve the `NAME=` prefix while redacting only the value bytes.
///
/// Skips values that already look like a redaction placeholder (e.g.
/// `<redacted-openai-key>`) so this function is idempotent when chained
/// behind another redact pass — bash output cleaning runs an inline
/// token matcher first which leaves `<redacted-...>` placeholders, then
/// pipes the result through `redact_secrets`. Without the placeholder
/// check, the env-style matcher would consume the placeholder as the
/// new value and shrink the more-specific `<redacted-openai-key>` tag
/// down to a generic `<redacted>`.
fn find_secret_assignment(s: &str) -> Option<(usize, usize, usize)> {
    let bytes = s.as_bytes();
    let n = bytes.len();
    let mut i = 0;
    while i < n {
        if bytes[i] == b'=' && i > 0 {
            // Walk back to find the start of the identifier.
            let mut j = i;
            while j > 0 {
                let prev = bytes[j - 1];
                if (prev as char).is_ascii_alphanumeric() || prev == b'_' {
                    j -= 1;
                } else {
                    break;
                }
            }
            let name = &s[j..i];
            let upper: String = name.to_ascii_uppercase();
            if !upper.is_empty() && matches_secret_name(&upper) {
                // Find the value: skip optional quote, then up to
                // whitespace, '&', '"', or end.
                let mut k = i + 1;
                if k < n && (bytes[k] == b'"' || bytes[k] == b'\'') {
                    k += 1;
                }
                while k < n {
                    let b = bytes[k];
                    if (b as char).is_ascii_whitespace() || b == b'&' || b == b'"' || b == b'\'' {
                        break;
                    }
                    k += 1;
                }
                let value = &s[i + 1..k];
                // Skip values that already start with `<redacted` — an
                // upstream pass already scrubbed them, and re-running
                // would shrink the placeholder's tag (e.g.
                // `<redacted-openai-key>` → `<redacted>`).
                if value.starts_with("<redacted") {
                    i += 1;
                    continue;
                }
                let name_end = i + 1; // include the '='
                return Some((j, name_end, k));
            }
            i += 1;
            continue;
        }
        i += 1;
    }
    None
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
    #[serial_test::serial]
    fn dtcloud_data_dir_returns_none_when_home_unset() {
        // Round-2 fixed `quota_log::default_path()` to surface a warning
        // when $HOME is unset instead of silently falling back to `.`,
        // but the same anti-pattern persisted in 4 other call sites
        // (session_store, dtcloud::dtcloud_code_dir, memory::db_path,
        // bash::dirs_like_bg_dir). This helper funnels them all through a
        // single, loudly-warned lookup.
        //
        // `#[serial]` (via `serial_test`) — the `$HOME`/`$USERPROFILE`
        // mutation races with any other test in the workspace that reads
        // them (e.g. `feishu_creds_resolve_from_env` reads
        // `FEISHU_*_FROM_ENV` env vars). Without serial scoping, the
        // crate-level test runner in parallel mode occasionally sees a
        // blanked value between two unrelated tests.
        //
        // 必须**同时**清掉 HOME 和 USERPROFILE：Windows 下 dtcloud_data_dir
        // 会从 USERPROFILE 回退，只清 HOME 测不出"真没有 home"的情况。
        let prev_home = std::env::var_os("HOME");
        let prev_userprofile = std::env::var_os("USERPROFILE");
        // SAFETY: hermetic single-process test isolation. `std::env`
        // mutation is unsafe in 2024+; we save+restore and keep the
        // unsafe block minimal. The `#[serial]` attribute above gives
        // us exclusive access to process-global env state during this
        // test.
        unsafe {
            std::env::remove_var("HOME");
            std::env::remove_var("USERPROFILE");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev_home.as_ref() {
            unsafe {
                std::env::set_var("HOME", p);
            }
        }
        if let Some(p) = prev_userprofile.as_ref() {
            unsafe {
                std::env::set_var("USERPROFILE", p);
            }
        }
        assert!(
            got.is_none(),
            "HOME and USERPROFILE both unset -> dtcloud_data_dir must return None, not fall back to cwd"
        );
    }

    #[test]
    #[serial_test::serial]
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
    #[serial_test::serial]
    fn dtcloud_data_dir_returns_none_when_home_empty() {
        // An empty HOME string is treated as unset — empty is as
        // nonsensical as missing for our purposes (home-dir-shaped paths
        // can't be derived from `""`).此时应回退 USERPROFILE；只有
        // USERPROFILE 也没设时才返回 None。本测试把两者都清空以验证该路径。
        let prev_home = std::env::var_os("HOME");
        let prev_userprofile = std::env::var_os("USERPROFILE");
        unsafe {
            std::env::set_var("HOME", "");
            std::env::remove_var("USERPROFILE");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev_home {
            unsafe {
                std::env::set_var("HOME", p);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }
        if let Some(p) = prev_userprofile {
            unsafe {
                std::env::set_var("USERPROFILE", p);
            }
        }
        assert!(
            got.is_none(),
            "HOME empty and USERPROFILE unset -> dtcloud_data_dir must return None"
        );
    }

    #[test]
    #[serial_test::serial]
    fn dtcloud_data_dir_falls_back_to_userprofile_on_windows() {
        // Windows 原生环境（cmd/PowerShell）下 $HOME 通常不存在，
        // dtcloud_data_dir 应回退到 %USERPROFILE%。HOME 优先级仍最高。
        let prev_home = std::env::var_os("HOME");
        let prev_userprofile = std::env::var_os("USERPROFILE");
        unsafe {
            std::env::remove_var("HOME");
            std::env::set_var("USERPROFILE", "/tmp/fake-userprofile");
        }
        let got = dtcloud_data_dir();
        if let Some(p) = prev_home {
            unsafe {
                std::env::set_var("HOME", p);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }
        if let Some(p) = prev_userprofile {
            unsafe {
                std::env::set_var("USERPROFILE", p);
            }
        } else {
            unsafe {
                std::env::remove_var("USERPROFILE");
            }
        }
        let p = got.expect("HOME unset + USERPROFILE set -> must fall back to USERPROFILE");
        assert_eq!(
            p,
            std::path::PathBuf::from("/tmp/fake-userprofile").join(".dtcloud-code"),
            "HOME unset 时必须回退 USERPROFILE，而不是返回 None"
        );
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
        let body =
            "stack trace: skeleton's skeleton.txt at frame 0xdeadbeef, alpha=beta gamma=delta";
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
}

/// 子进程安全环境子集：仅透传白名单内的环境变量（PATH / HOME / LANG /
/// LC_* / TMPDIR / USER / SHELL / TERM / TZ）。用于：
/// - MCP/插件 stdio 子进程（`crates/plugin/src/transport/stdio.rs`）
/// - Bash 工具的本地子进程（`crates/tool-builtin/src/bash.rs`）
/// - 任何「不被信任」的子进程默认环境
///
/// 设计原则：API key / OAuth token / 其他敏感凭据绝不在白名单内。
/// 共享给插件/Bash 等多个调用点，避免各 crate 重复维护。
pub fn safe_env_subset() -> Vec<(String, String)> {
    const KEEP: &[&str] = &[
        "PATH",
        "HOME",
        "USER",
        "SHELL",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "LC_MESSAGES",
        "LC_NUMERIC",
        "LC_TIME",
        "TMPDIR",
        "TERM",
        "TZ",
    ];
    KEEP.iter()
        .filter_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .map(|v| {
            // SAFETY: KEEP 是 static str，safe 拼接。
            let key = KEEP
                .iter()
                .find(|k| std::env::var(k).ok().as_deref() == Some(v.as_str()))
                .copied()
                .unwrap_or("");
            (key.to_string(), v)
        })
        .collect()
}

#[cfg(test)]
mod safe_env_subset_tests {
    use super::*;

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
    }
}
