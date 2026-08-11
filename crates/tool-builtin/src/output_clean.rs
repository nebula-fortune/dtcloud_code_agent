//! Bash output cleaning pipeline (token efficiency).
//!
//! Ported from MiMo-Code `tool/bash_token_efficient.ts`. Cleans bash stdout
//! before it is sent to the LLM, to:
//! - strip ANSI/OSC/DCS escape sequences, backspace overstrike, control bytes
//! - fold `\r`-overwritten progress lines to their last frame
//! - **redact secrets** (Bearer / JWT / AWS / GitHub / OpenAI / Anthropic /
//!   Slack tokens, PEM blocks, generic `KEY=VALUE`) so they don't leak into
//!   conversation history
//! - elide lines longer than 500 chars to their head + an elision marker
//!
//! Crucially, a **never-worse gate** rolls the output back to the original if
//! cleaning didn't actually shrink it, so the cleaner can never make things
//! worse.
//!
//! Per the ROADMAP spec: **only the inline output sent to the LLM is cleaned**.
//! Disk/TUI keep raw bytes — this function is the only cleaning point.

use dtcloud_code_core::util::redact_secrets;
use regex::Regex;
use std::sync::LazyLock;

// ----- L0: ANSI / control-byte stripping -----

/// CSI sequences: `ESC[ ... <final byte>`.
static ANSI_CSI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-?]*[ -/]*[@-~]").expect("invalid ANSI_CSI regex"));
/// OSC sequences: `ESC] ... BEL` or `ESC] ... ESC\`.
static ANSI_OSC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)").expect("invalid ANSI_OSC regex")
});
/// DCS/SOS/PM/APC sequences (span newlines).
static ANSI_DCS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b[PX^_][\s\S]*?\x1b\\").expect("invalid ANSI_DCS regex"));
/// Backspace overstrike: `c\x08` deletes the preceding char. Applied in a loop
/// until no match remains (e.g. `a\x08b` → `b`).
static BACKSPACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\n]\x08").expect("invalid BACKSPACE regex"));
/// Other control bytes (NUL..BS, VT, FF, SO..US, DEL). Preserves \t \n \r.
static CTRL_BYTES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]").expect("invalid CTRL_BYTES regex")
});

/// PEM block (multi-line). Replaced wholesale with a placeholder.
static PEM_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----BEGIN [A-Z ]+-----[\s\S]*?-----END [A-Z ]+-----")
        .expect("invalid PEM_BLOCK regex")
});

// ----- L3: secret redaction (8 inline patterns) -----
//
// Each tuple is (regex, replacement). Captures are referenced with `$1`/`$2`.

static REDACT_RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    vec![
        // Bearer / Token <opaque>
        (
            Regex::new(r"(?i)\b(Bearer|Token)\s+[A-Za-z0-9._\-+/=]{16,}")
                .expect("invalid Bearer/Token regex"),
            "$1 <redacted>",
        ),
        // JWT: three base64url segments, each >=10 chars
        (
            Regex::new(r"\beyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}")
                .expect("invalid JWT regex"),
            "<redacted-jwt>",
        ),
        // AWS access key: AKIA / ASIA + 16 uppercase alnum
        (
            Regex::new(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b").expect("invalid AWS key regex"),
            "<redacted-aws-key>",
        ),
        // GitHub fine-grained / classic: gh[pousr]_ + >=20 chars
        (
            Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{20,}\b").expect("invalid GitHub token regex"),
            "<redacted-gh-token>",
        ),
        // Anthropic: sk-ant- + >=20 chars. MUST run before the OpenAI rule,
        // otherwise `sk-ant-...` is greedily swallowed by `\bsk-...` (longest
        // / most-specific prefix first, same principle as the arity table).
        (
            Regex::new(r"\bsk-ant-[A-Za-z0-9_\-]{20,}\b").expect("invalid Anthropic key regex"),
            "<redacted-anthropic-key>",
        ),
        // OpenAI: sk- + >=20 chars
        (
            Regex::new(r"\bsk-[A-Za-z0-9_\-]{20,}\b").expect("invalid OpenAI key regex"),
            "<redacted-openai-key>",
        ),
        // Slack: xox[abprs]- + >=10 chars
        (
            Regex::new(r"\bxox[abprs]-[A-Za-z0-9\-]{10,}\b").expect("invalid Slack token regex"),
            "<redacted-slack-token>",
        ),
        // Generic KEY=VALUE / "key": "value" with >=12 char value.
        // Note: captures (1)=key name, (2)=separator. Uses r#"..."# so the
        // regex can contain both " and ' in the character class.
        (
            Regex::new(r#"(?i)\b((?:api|access|refresh|secret|client|auth)[_-]?(?:key|token|secret|password))(\s*[:=]\s*)["']?[A-Za-z0-9._\-+/=]{12,}["']?"#).expect("invalid generic KEY=VALUE regex"),
            "$1$2<redacted>",
        ),
    ]
});

// ----- L4: long-line elision -----

const MAX_LINE_CHARS: usize = 500;
const LINE_HEAD_KEEP: usize = 160;

/// If the cleaned output is within this many bytes of the original, treat it as
/// "no improvement" and return the original. Mirrors MiMo's never-worse margin.
const NEVER_WORSE_MARGIN: usize = 8;

/// Clean bash stdout/stderr before sending to the LLM.
///
/// The pipeline is split into two layers with different policies:
///
/// **Mandatory sanitize layer** (always runs, never rolled back): secret
/// redaction, ANSI/OSC/DCS stripping, backspace overstrike folding, control-
/// byte removal. These are *correctness/security*, not token optimization — a
/// redacted secret must NEVER be returned even if the placeholder is longer
/// than the original, and stray control bytes are pure noise to the LLM. This
/// layer can only shrink or keep the text, never inflate it meaningfully.
///
/// **Optional compress layer** (subject to the never-worse gate): `\r` progress
/// folding and long-line elision. These are *lossy compression*; if they don't
/// actually shrink the output (within a small margin), the pre-compression text
/// is returned so compression can never make things worse.
///
/// Returns `(text, was_cleaned)` where `was_cleaned` is true if the final
/// result differs from the input.
#[must_use]
pub fn clean_bash_output(text: &str) -> (String, bool) {
    if text.is_empty() {
        return (String::new(), false);
    }

    // ---- Mandatory sanitize layer (security + correctness) ----
    // Order matters: ANSI regexes must run before CTRL_BYTES, because the ESC
    // byte (0x1B) that prefixes every ANSI sequence is itself a control byte —
    // stripping it first would leave `[32m` residue the ANSI regexes can't
    // match. Backspace folds before CTRL_BYTES for the same reason (0x08).
    let after_redact = redact(text);
    // M5 fix: `redact` above catches the well-known prefixed tokens (Bearer,
    // JWT, AWS, GitHub, OpenAI, Anthropic, Slack, PEM, generic KEY=VALUE) but
    // misses lower-frequency shapes — `Authorization: <opaque>` headers
    // without `Bearer`, `x-api-key:` headers, env-style assignments
    // (`MY_TOKEN=shhh`), and the `sk-`/`sk-ant-` prefix classes that the
    // inline rules also catch. Run the core util's `redact_secrets` for
    // broader coverage. It's a no-op on the common case (no header / no
    // `sk-` substring) — `Cow::Borrowed` avoids the string allocation.
    let after_core_redact = redact_secrets(&after_redact).into_owned();
    let after_ansi = strip_ansi(&after_core_redact);

    // ---- Optional compress layer (lossy, never-worse gated) ----
    // Gate against the *sanitized* text, not the raw input: the sanitize layer
    // is mandatory, so the worst case we return is the sanitized text, never
    // the raw input (which might contain secrets).
    let bytes_in = after_ansi.len();
    let compressed = fold_progress(&after_ansi);
    let compressed = elide_long_lines(&compressed);

    let bytes_out = compressed.len();
    if bytes_out + NEVER_WORSE_MARGIN >= bytes_in {
        // Compression didn't help — return the sanitized text.
        let changed = after_ansi != text;
        (after_ansi, changed)
    } else {
        (compressed, true)
    }
}

/// L1: per-line `\r` folding. For each line, if it contains `\r`, keep only the
/// text after the last `\r`. A trailing `\r` (with no following content) is
/// dropped.
fn fold_progress(text: &str) -> String {
    // Fast path: the common case is "no progress bar" — pure program output
    // with no `\r` carriage returns. The original implementation always
    // allocated a `Vec<String>` via `.lines().map(...).collect().join("\n")`
    // even when nothing needed folding; on a 50 KB test output that's a
    // ~50 KB throwaway allocation per bash invocation. Probing with
    // `memchr` (SIMD-accelerated) for any `\r` byte first lets us return the
    // original `&str` as an owned `String` clone only when work is actually
    // needed. The clone is unavoidable (signature returns `String`) but we
    // skip the split/collect entirely on the hot path.
    if memchr::memchr(b'\r', text.as_bytes()).is_none() {
        return text.to_string();
    }
    text.split('\n')
        .map(|line| {
            // Drop a trailing lone \r that was mid-line.
            let stripped = line.strip_suffix('\r').unwrap_or(line);
            match stripped.rfind('\r') {
                None => stripped.to_string(),
                Some(idx) => stripped[idx + 1..].to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// L0: strip ANSI/OSC/DCS, fold backspace overstrike, drop control bytes.
fn strip_ansi(text: &str) -> String {
    let mut s = ANSI_DCS.replace_all(text, "").into_owned();
    s = ANSI_OSC.replace_all(&s, "").into_owned();
    s = ANSI_CSI.replace_all(&s, "").into_owned();
    // Backspace overstrike: loop until stable, since one substitution can
    // expose a new `c\x08` pair (e.g. `ab\x08\x08` → `a\x08` → ``).
    // Cap iterations to avoid pathological loops.
    for _ in 0..32 {
        let next = BACKSPACE.replace_all(&s, "").into_owned();
        if next == s {
            break;
        }
        s = next;
    }
    CTRL_BYTES.replace_all(&s, "").into_owned()
}

/// L3: redact PEM blocks then inline secret patterns.
fn redact(text: &str) -> String {
    let mut s = PEM_BLOCK
        .replace_all(text, "<redacted-pem-block>")
        .into_owned();
    for (re, repl) in REDACT_RULES.iter() {
        s = re.replace_all(&s, *repl).into_owned();
    }
    s
}

/// L4: elide lines longer than `MAX_LINE_CHARS` to head + marker.
fn elide_long_lines(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            if line.chars().count() <= MAX_LINE_CHARS {
                return line.to_string();
            }
            // Measure in chars (UTF-8 safe), slice on char boundaries.
            let head: String = line.chars().take(LINE_HEAD_KEEP).collect();
            let rest = line.chars().count() - LINE_HEAD_KEEP;
            format!("{head}…<elided {rest} chars>")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_csi_stripped() {
        let dirty = "\x1b[32mOK\x1b[0m";
        let (out, cleaned) = clean_bash_output(dirty);
        assert!(cleaned);
        assert_eq!(out, "OK");
    }

    #[test]
    fn ansi_osc_stripped() {
        // OSC 8 hyperlink
        let dirty = "\x1b]8;;https://x.example\x07click\x1b]8;;\x07";
        let (out, _) = clean_bash_output(dirty);
        assert_eq!(out, "click");
    }

    #[test]
    fn progress_bar_folded() {
        // Three frames overwritten by \r, last frame wins.
        let dirty = "loading 1%\rloading 50%\rloading 100%\ndone\n";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("loading 100%"));
        assert!(!out.contains("loading 1%\r"));
        assert!(out.contains("done"));
    }

    /// `fold_progress` must take the fast path when the input has no `\r`
    /// at all — the common case for normal program output (compiler errors,
    /// test results, file listings, etc.). The fast path skips the
    /// `split('\n').map(...).collect().join("\n")` round-trip and just clones
    /// the input. On a 50 KB output the saved allocation is the size of the
    /// output itself.
    #[test]
    fn fold_progress_fast_path_no_carriage_return() {
        let plain = "compile error: expected `;`\n  --> src/main.rs:42:5\n";
        let out = fold_progress(plain);
        assert_eq!(out, plain, "no \\r → return input verbatim (only a clone)");
    }

    /// Fast path must NOT collapse legitimate `\r` content — the slow path
    /// still fires when a `\r` byte is present, even mid-line.
    #[test]
    fn fold_progress_slow_path_when_carriage_return_present() {
        let dirty = "loading 1%\rloading 100%";
        let out = fold_progress(dirty);
        // Mid-line `\r` folds everything before to the last frame.
        assert_eq!(out, "loading 100%");
    }

    #[test]
    fn backspace_overstrike() {
        // a b backspace backspace → first sub: "a\x08" removed? order matters.
        // "ab\x08\x08": BACKSPACE matches `[^\n]\x08` → matches "b\x08" → "a\x08"
        // → next iter matches "a\x08" → "".
        let dirty = "ab\x08\x08X";
        let (out, _) = clean_bash_output(dirty);
        assert_eq!(out, "X");
    }

    #[test]
    fn bearer_redacted() {
        let dirty = "Authorization: Bearer abcdefghijklmnop1234567890";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted>"));
        assert!(!out.contains("abcdefghijklmnop1234567890"));
        assert!(out.contains("Bearer"));
    }

    #[test]
    fn jwt_redacted() {
        let jwt = "eyJaaaaaaaaaaaa.eyJbbbbbbbbbb.cccccccccccc";
        let dirty = format!("token: {jwt}");
        let (out, _) = clean_bash_output(&dirty);
        assert!(out.contains("<redacted-jwt>"));
        assert!(!out.contains(jwt));
    }

    #[test]
    fn aws_key_redacted() {
        let dirty = "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-aws-key>"));
    }

    #[test]
    fn github_token_redacted() {
        let dirty = "GITHUB_TOKEN=ghp_01234567890123456789";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-gh-token>"));
    }

    #[test]
    fn openai_key_redacted() {
        let dirty = "OPENAI_API_KEY=sk-01234567890123456789012abc";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-openai-key>"));
    }

    #[test]
    fn anthropic_key_redacted() {
        let dirty = "ANTHROPIC_API_KEY=sk-ant-01234567890123456789012abc";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-anthropic-key>"));
    }

    #[test]
    fn slack_token_redacted() {
        let dirty = "SLACK_TOKEN=xoxb-01234567890123";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-slack-token>"));
    }

    #[test]
    fn pem_block_redacted() {
        let dirty =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA...\n-----END RSA PRIVATE KEY-----";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("<redacted-pem-block>"));
        assert!(!out.contains("MIIEowIBAAKCAQEA"));
    }

    #[test]
    fn generic_kv_redacted() {
        let dirty = "api_key=abcdefghijklmn12";
        let (out, _) = clean_bash_output(dirty);
        assert!(out.contains("api_key=<redacted>"));
    }

    #[test]
    fn long_line_elided() {
        let long = "x".repeat(600);
        let dirty = format!("header\n{long}\nfooter");
        let (out, cleaned) = clean_bash_output(&dirty);
        assert!(cleaned);
        assert!(out.contains("header"));
        assert!(out.contains("footer"));
        assert!(out.contains("<elided"));
        // The 600-char line must not survive verbatim.
        assert!(!out.contains(&"x".repeat(600)));
    }

    #[test]
    fn never_worse_keeps_original() {
        // Plain text with no noise: cleaning won't shrink it, so the original
        // is returned verbatim and `cleaned` is false.
        let plain = "all quiet on the western front\nsecond line";
        let (out, cleaned) = clean_bash_output(plain);
        assert!(!cleaned);
        assert_eq!(out, plain);
    }

    #[test]
    fn empty_input() {
        let (out, cleaned) = clean_bash_output("");
        assert_eq!(out, "");
        assert!(!cleaned);
    }

    #[test]
    fn preserves_newlines() {
        let dirty = "\x1b[31mred\x1b[0m\n\x1b[32mgreen\x1b[0m\n";
        let (out, _) = clean_bash_output(dirty);
        assert_eq!(out, "red\ngreen\n");
    }

    #[test]
    fn control_bytes_stripped_preserves_tab() {
        // \x01 (SOH) stripped, \t preserved.
        let dirty = "\x01col1\tcol2";
        let (out, _) = clean_bash_output(dirty);
        assert_eq!(out, "col1\tcol2");
    }

    /// M5 regression: a user running `cat .env` shouldn't have AWS-shaped
    /// keys reach the model verbatim. The inline `redact()` pass already
    /// catches `AKIA...`, but this test locks in the public contract: the
    /// model-facing cleaned output never contains an AWS key, even when
    /// the original stdout printed it as a `KEY=VALUE` assignment inside
    /// a `docker inspect` env-var dump.
    #[test]
    fn clean_bash_output_redacts_secrets_in_stdout() {
        // Simulate what `cat .env` would produce: a KEY=VALUE line with an
        // AWS-shaped key. The key string would otherwise survive verbatim
        // into the LLM context if the cleaning pipeline skipped secret
        // redaction.
        let dirty = "AWS_ACCESS_KEY_ID=AKIAIOSFODNN7EXAMPLE";
        let (out, _) = clean_bash_output(dirty);
        assert!(
            out.contains("<redacted-aws-key>"),
            "AWS-prefixed key must be redacted before reaching the LLM; got: {out:?}"
        );
        assert!(
            !out.contains("AKIAIOSFODNN7EXAMPLE"),
            "AWS key body must NOT appear in the cleaned output; got: {out:?}"
        );
    }

    /// M5 deeper check: the inline `redact()` pass does NOT match an
    /// `Authorization: <opaque>` header without the `Bearer ` prefix —
    /// only the core util's `redact_secrets` catches that shape. Verifies
    /// the new wiring isn't dead code. Without `redact_secrets` in the
    /// pipeline, a `curl -H "Authorization: ..."` error body would leak
    /// the key to the model.
    #[test]
    fn clean_bash_output_runs_core_redact_secrets_for_authorization_header() {
        // 28 char opaque — long enough to satisfy the 12-char minimum in
        // `redact_secrets::find_header_credential` but no `Bearer ` prefix
        // (which the inline `(?i)\b(Bearer|Token)\s+...` regex catches).
        let dirty = "Authorization: abcdefghijklmnop1234567890";
        let (out, _) = clean_bash_output(dirty);
        assert!(
            out.contains("<redacted-credential>"),
            "Authorization header (no Bearer) must be redacted by core::util::redact_secrets; got: {out:?}"
        );
        assert!(
            !out.contains("abcdefghijklmnop1234567890"),
            "Authorization value must NOT appear in the cleaned output; got: {out:?}"
        );
    }
}
