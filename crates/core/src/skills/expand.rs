//! Skill template expansion.
//!
//! Handles the 6-stage expansion protocol used by `use_skill`:
//! 1. `$ARGUMENTS[N]` → positional argument by 0-based index
//! 2. `$N`            → shorthand for `$ARGUMENTS[N]` (digit boundary-aware)
//! 3. `$ARGUMENTS`    → all arguments (appended as `ARGUMENTS: …` if template has no placeholder)
//! 4. `${CLAUDE_SESSION_ID}` → `DTCLOUD_CODE_SESSION_ID` env var (agent exports it on run)
//! 5. `${CLAUDE_SKILL_DIR}`  → absolute path of the skill's directory
//! 6. `` !`command` ``       → preprocess: run shell command, insert trimmed stdout
//!
//! Lives in its own file (extracted from `mod.rs` in the round-2 split) so
//! the regex / shell-injection logic is testable in isolation, separate
//! from the registry's disk-IO concerns.

use std::process::Command;

/// Get the current session id: prefer the task-local set by `Agent::run`,
/// fall back to the env var for non-run callers (e.g. `/skill` outside
/// the agent loop).
pub(crate) fn current_session_id() -> String {
    crate::SESSION_ID
        .try_get()
        .unwrap_or_else(|_| std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_default())
}

/// Replace `$N` (where N matches `n`) only when the character immediately
/// after is not a digit — so `$1` does not accidentally match inside `$10`.
pub(crate) fn replace_positional_short(s: &str, n: usize, replacement: &str) -> String {
    let pattern = format!("${}", n);
    let pat = pattern.as_bytes();
    let src = s.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;

    while i < src.len() {
        if src[i..].starts_with(pat) {
            let after = i + pat.len();
            let next_is_digit = src.get(after).map(|b| b.is_ascii_digit()).unwrap_or(false);
            if !next_is_digit {
                out.extend_from_slice(replacement.as_bytes());
                i += pat.len();
                continue;
            }
        }
        out.push(src[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Find all `` !`…` `` occurrences, execute them via `sh -c`, and substitute
/// their trimmed stdout in-place. Stops on unclosed backtick (leaves as-is).
pub(crate) fn expand_shell_injections(template: &str) -> String {
    let mut result = template.to_string();

    while let Some(start) = result.find("!`") {
        let search_from = start + 2;
        let Some(rel_end) = result[search_from..].find('`') else {
            break; // unclosed — leave as-is
        };
        let end = search_from + rel_end;
        let cmd = result[search_from..end].to_string();
        let output = run_shell_command(&cmd);
        result = format!("{}{}{}", &result[..start], output, &result[end + 1..]);
    }

    result
}

fn run_shell_command(cmd: &str) -> String {
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd);
    match command.output() {
        Ok(out) => {
            let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stderr.trim().is_empty() {
                    s.push('\n');
                    s.push_str(stderr.trim());
                }
            }
            // Trim trailing whitespace so inline substitution looks clean
            s.trim_end().to_string()
        }
        Err(e) => format!("[error: {}]", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_positional_short_replaces_only_exact_index() {
        // $1 should match but $10 should not (10 has another digit after).
        let out = replace_positional_short("first=$1 and tenth=$10", 1, "ONE");
        assert_eq!(out, "first=ONE and tenth=$10");
    }

    #[test]
    fn replace_positional_short_handles_missing() {
        // No `$5` in input → output equals input verbatim.
        let out = replace_positional_short("hello $1 world", 5, "FIVE");
        assert_eq!(out, "hello $1 world");
    }

    #[test]
    fn expand_shell_injections_replaces_subshell_output() {
        // `!`echo hi`` should be replaced with "hi" (echo's stdout trimmed).
        let out = expand_shell_injections("before !`echo hi` after");
        assert_eq!(out, "before hi after");
    }

    #[test]
    fn expand_shell_injections_leaves_unclosed_unchanged() {
        // Unclosed backtick — must not infinite-loop, must leave as-is.
        let out = expand_shell_injections("hello !`unclosed");
        assert_eq!(out, "hello !`unclosed");
    }

    #[test]
    fn expand_shell_injections_handles_multiple() {
        let out = expand_shell_injections("!`echo a` and !`echo b`");
        assert_eq!(out, "a and b");
    }

    #[test]
    fn current_session_id_falls_back_to_env() {
        // No task-local in test scope → falls back to env or empty.
        // Just assert the call doesn't panic and returns a String.
        let _: String = current_session_id();
    }
}
