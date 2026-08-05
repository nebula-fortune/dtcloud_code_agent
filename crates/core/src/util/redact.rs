use std::borrow::Cow;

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
