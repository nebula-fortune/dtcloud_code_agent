//! `apply_patch`: apply a unified diff patch to a file.
//!
//! Supports standard unified diff format with hunk headers like:
//! ```diff
//! --- a/file.rs
//! +++ b/file.rs
//! @@ -1,5 +1,7 @@
//! ```
//! Falls back to fuzzy matching when exact context lines don't match.

use async_trait::async_trait;
use dtcloud_code_core::agent_utils::extract_apply_patch_body_paths;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::{Component, Path};

/// Internal helper result type (plain String errors, not `CoreError`).
type IResult<T> = std::result::Result<T, String>;

pub struct ApplyPatch;

#[derive(Deserialize)]
struct Args {
    /// Path to the file to patch.
    path: String,
    /// The unified diff patch text (including ---/+++ headers and @@ hunks).
    patch: String,
    /// If true, strip leading "a/" and "b/" prefixes from paths in hunk headers (default: true).
    #[serde(default = "default_strip")]
    strip: bool,
    /// Allow fuzzy matching when exact context lines don't match (default: true).
    #[serde(default = "default_fuzzy")]
    fuzzy: bool,
}

fn default_strip() -> bool {
    true
}
fn default_fuzzy() -> bool {
    true
}

/// Reject any `+++ b/<path>` line in the patch that points at an absolute
/// path or escapes the working tree via `..`. The Agent's primary sandbox
/// check only inspects `args.path`, so a malicious patch body could otherwise
/// smuggle a write to `/etc/passwd` (or anywhere outside the workspace) past
/// the gate while still appearing to touch an innocent file via the
/// top-level `path` arg.
///
/// This is an in-tool static policy — it doesn't need the live `FileSandbox`
/// instance, so direct test invocations of `apply_patch::execute` exercise
/// it identically to the dispatch path. Mirrors the sandbox intent ("writes
/// must stay inside the working tree") without depending on the concrete
/// sandbox type.
fn check_patch_body_paths(patch: &str, primary_path: &str) -> IResult<()> {
    for p in extract_apply_patch_body_paths(patch) {
        // has_root() 而非 is_absolute()：Windows 上 '/etc/passwd' 因无盘符
        // 不算 is_absolute，会逃过检查（补丁走私的真实漏洞，非测试问题）。
        // has_root() 对盘符绝对路径和 '/' 开头的 rooted 路径都为 true。
        if p.has_root() {
            return Err(format!(
                "sandbox violation: apply_patch body path '{}' is absolute; only paths inside the working tree are allowed (primary path: '{}')",
                p.display(),
                primary_path
            ));
        }
        if p.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(format!(
                "sandbox violation: apply_patch body path '{}' contains a '..' escape; only paths inside the working tree are allowed (primary path: '{}')",
                p.display(),
                primary_path
            ));
        }
    }
    Ok(())
}

#[async_trait]
impl Tool for ApplyPatch {
    fn name(&self) -> &'static str {
        "apply_patch"
    }

    fn description(&self) -> &'static str {
        "Apply a unified diff patch to a file. Parses standard diff format (---/+++ headers, @@ hunks). Supports fuzzy matching when exact context fails. Returns summary of applied hunks."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to patch" },
                "patch": { "type": "string", "description": "Unified diff patch content" },
                "strip": { "type": "boolean", "description": "Strip leading a/b prefixes (default: true)" },
                "fuzzy": { "type": "boolean", "description": "Enable fuzzy matching when exact context fails (default: true)" }
            },
            "required": ["path", "patch"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Refuse any `+++ b/<path>` in the patch body that points outside the
        // working tree before we touch the filesystem. The Agent's sandbox
        // check only sees `args.path`; the patch body would otherwise be a
        // free write to anything the model pleases to smuggle in. See
        // `check_patch_body_paths` for the policy.
        if let Err(e) = check_patch_body_paths(&args.patch, &args.path) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(e));
        }

        let file_path = Path::new(&args.path);
        if !tokio::fs::try_exists(file_path).await.unwrap_or(false) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "File not found: {}",
                args.path
            )));
        }

        let content = tokio::fs::read_to_string(file_path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "Cannot read {}: {}",
                args.path, e
            ))
        })?;

        let had_trailing_nl = content.ends_with('\n');
        let lines: Vec<&str> = content.lines().collect();
        let patch_lines: Vec<&str> = args.patch.lines().collect();

        // Strip "a/" and "b/" prefixes from diff header lines when requested.
        let patch_lines: Vec<&str> = if args.strip {
            patch_lines
                .iter()
                .map(|&line| {
                    if (line.starts_with("--- a/") || line.starts_with("+++ b/")) && line.len() > 6
                    {
                        &line[..4] // keep "--- " or "+++ "
                    } else {
                        line
                    }
                })
                .collect()
        } else {
            patch_lines
        };

        match apply_patch_internal(&lines, &patch_lines, args.fuzzy) {
            Ok(new_lines) => {
                let mut modified = new_lines.join("\n");
                if had_trailing_nl {
                    modified.push('\n');
                }
                if modified != content {
                    crate::fs_atomic::atomic_write(file_path, modified.as_bytes())
                        .await
                        .map_err(|e| {
                            dtcloud_code_core::error::CoreError::ToolError(format!(
                                "Cannot write {}: {}",
                                args.path, e
                            ))
                        })?;
                }
                let out = format!(
                    "✅ Patch applied to {}. {} lines → {} lines.",
                    args.path,
                    lines.len(),
                    new_lines.len(),
                );
                // LSP-in-write：patch 成功后拉诊断。
                Ok(crate::diag_feedback::attach_diagnostics(&args.path, out).await)
            }
            Err(e) => Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "Patch failed: {e} No files were modified. Recovery: fix the issue above and re-apply the full patch (patches are atomic, never partially applied)."
            ))),
        }
    }
}

/// Internal patch application logic, operating on Vec<&str> slices.
fn apply_patch_internal(content: &[&str], patch: &[&str], fuzzy: bool) -> IResult<Vec<String>> {
    // Find all hunk headers (lines starting with @@).
    let mut hunks: Vec<(usize, &[&str])> = Vec::new();
    let mut i = 0;
    while i < patch.len() {
        if patch[i].starts_with("@@") {
            let start = i;
            i += 1;
            while i < patch.len() && !patch[i].starts_with("@@") && !patch[i].starts_with("---") {
                i += 1;
            }
            hunks.push((start, &patch[start..i]));
        } else {
            i += 1;
        }
    }

    if hunks.is_empty() {
        return Err("No valid hunk headers (@@) found in patch".to_string());
    }

    let mut current_lines: Vec<String> = content.iter().map(|&s| s.to_string()).collect();
    let mut total_applied = 0usize;

    for (idx, (_hunk_start, hunk_lines)) in hunks.iter().enumerate() {
        match apply_hunk(&current_lines, hunk_lines, fuzzy) {
            Ok(new_lines) => {
                current_lines = new_lines;
                total_applied += 1;
            }
            Err(e) => {
                return Err(format!("Hunk #{} failed: {}", idx + 1, e));
            }
        }
    }

    if total_applied == 0 {
        return Err("No hunks were applied".to_string());
    }

    Ok(current_lines)
}

/// Apply a single hunk (the @@ header + context/lines) to the buffer.
/// Returns the new buffer after applying the hunk.
fn apply_hunk(lines: &[String], hunk_lines: &[&str], fuzzy: bool) -> IResult<Vec<String>> {
    // Parse hunk header: @@ -line[,count] +line[,count] @@
    let header = hunk_lines[0];
    let (old_line, _old_count, _new_line, _new_count) = parse_hunk_header(header)?;

    // Parse hunk body into tagged entries, preserving order.
    struct Entry {
        kind: char,
        text: String,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for line in &hunk_lines[1..] {
        if line.is_empty() {
            continue;
        }
        // `line` is non-empty here, so this never yields None; handle it
        // gracefully anyway instead of panicking.
        let Some(c) = line.chars().next() else {
            continue;
        };
        if c == ' ' || c == '-' || c == '+' {
            let rest = line
                .char_indices()
                .nth(1)
                .map(|(i, _)| &line[i..])
                .unwrap_or("");
            entries.push(Entry {
                kind: c,
                text: rest.to_string(),
            });
        }
    }

    // orig lines (context + removed) for position matching — same order as patch.
    let orig_lines: Vec<String> = entries
        .iter()
        .filter(|e| e.kind != '+')
        .map(|e| e.text.clone())
        .collect();

    // Find position where orig_lines match the file.
    let pos = find_hunk_position(
        lines,
        &orig_lines
            .iter()
            .map(std::string::String::as_str)
            .collect::<Vec<&str>>(),
        old_line,
        fuzzy,
    )?;

    // Build the new lines: keep context (' '), add added ('+'), skip removed ('-').
    let mut result: Vec<String> =
        Vec::with_capacity(lines.len() + entries.len() - orig_lines.len());
    result.extend_from_slice(&lines[..pos]);
    for e in &entries {
        if e.kind != '-' {
            result.push(e.text.clone());
        }
    }
    result.extend_from_slice(&lines[pos + orig_lines.len()..]);

    Ok(result)
}

/// Find the position in `lines` where the original hunk lines match.
fn find_hunk_position(
    lines: &[String],
    orig: &[&str],
    hint_line: usize,
    fuzzy: bool,
) -> IResult<usize> {
    // Try exact match first at the hinted position (0-indexed).
    let hint = hint_line.saturating_sub(1);
    if hint + orig.len() <= lines.len() {
        let slice: Vec<&str> = lines[hint..hint + orig.len()]
            .iter()
            .map(std::string::String::as_str)
            .collect();
        if slice == orig {
            return Ok(hint);
        }
    }

    // Scan forward from hint.
    for start in hint..lines.len().saturating_sub(orig.len()) {
        let slice: Vec<&str> = lines[start..start + orig.len()]
            .iter()
            .map(std::string::String::as_str)
            .collect();
        if slice == orig {
            return Ok(start);
        }
    }

    // Fuzzy match: find position with most matching lines.
    if fuzzy {
        let mut best_pos = usize::MAX;
        let mut best_score = 0usize;
        for start in 0..lines.len().saturating_sub(1) {
            let end = (start + orig.len()).min(lines.len());
            let count = end - start;
            let mut score = 0usize;
            for (i, orig_line) in orig.iter().enumerate() {
                if start + i < lines.len() && lines[start + i] == *orig_line {
                    score += 1;
                }
            }
            // Bonus for being close to hint.
            let dist: usize = hint_line.saturating_sub(start).saturating_sub(1);
            let bonus = if dist < 20 {
                20usize.saturating_sub(dist)
            } else {
                0
            };
            let total = score + bonus;
            if total > best_score {
                best_score = total;
                best_pos = start;
            }
            if score == count {
                // Exact match found.
                return Ok(start);
            }
        }
        if best_pos != usize::MAX && best_score > 0 {
            return Ok(best_pos);
        }
    }

    Err(format!(
        "Cannot find matching context near line {hint_line}. Hunk context: {} lines. Recovery: the file's current content diverges from your patch's context lines — re-read the file (read_file), regenerate the hunk with an @@ header matching current line numbers, and copy context lines byte-exact. fuzzy=true allows approximate matching; use it only for whitespace drift.",
        orig.len(),
    ))
}

/// Parse "@@ -line,count +line,count @@" → (`old_line`, `old_count`, `new_line`, `new_count`).
fn parse_hunk_header(header: &str) -> IResult<(usize, usize, usize, usize)> {
    // Strip @@ markers.
    let inner = header
        .trim()
        .trim_start_matches("@@ ")
        .trim_end_matches(" @@");
    let parts: Vec<&str> = inner.split(' ').collect();
    if parts.len() < 2 {
        return Err(format!(
            "Invalid hunk header: {header:?}. Expected format: @@ -oldStart,oldCount +newStart,newCount @@. Recovery: fix the header line and re-apply."
        ));
    }

    let parse_chunk = |s: &str| -> IResult<(usize, usize)> {
        let s = s.trim_start_matches('-').trim_start_matches('+');
        if let Some((line_str, count_str)) = s.split_once(',') {
            let line = line_str
                .parse::<usize>()
                .map_err(|e| format!("Invalid line number '{line_str}': {e}"))?;
            let count = count_str
                .parse::<usize>()
                .map_err(|e| format!("Invalid count '{count_str}': {e}"))?;
            Ok((line, count))
        } else {
            let line = s
                .parse::<usize>()
                .map_err(|e| format!("Invalid line number '{s}': {e}"))?;
            Ok((line, 1))
        }
    };

    let (old_line, old_count) = parse_chunk(parts[0])?;
    let (new_line, new_count) = parse_chunk(parts[1])?;

    Ok((old_line, old_count, new_line, new_count))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_simple_patch() {
        let content = vec!["fn hello() {", "    println!(\"old\");", "}"];
        let patch = vec![
            "@@ -1,3 +1,3 @@",
            " fn hello() {",
            "-    println!(\"old\");",
            "+    println!(\"new\");",
            " }",
        ];
        let result = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(result[1], "    println!(\"new\");");
    }

    #[test]
    fn test_fuzzy_match() {
        let content = vec![
            "// some comment",
            "fn hello() {",
            "    println!(\"old\");",
            "}",
            "// trailing",
        ];
        let patch = vec![
            "@@ -2,3 +2,3 @@",
            " fn hello() {",
            "-    println!(\"old\");",
            "+    println!(\"new\");",
            " }",
        ];
        let result = apply_patch_internal(&content, &patch, true).unwrap();
        assert_eq!(result[2], "    println!(\"new\");");
    }

    #[test]
    fn test_fuzzy_fallback() {
        // Hunk hints at line 5 but content has only 4 lines before the match.
        let content = vec!["line1", "line2", "fn old_func() {", "    return 1;", "}"];
        let patch = vec![
            "@@ -3,3 +3,3 @@",
            " fn old_func() {",
            "-    return 1;",
            "+    return 42;",
            " }",
        ];
        let result = apply_patch_internal(&content, &patch, true).unwrap();
        assert_eq!(result[3], "    return 42;");
    }

    #[test]
    fn test_add_lines() {
        let content = vec!["fn main() {", "    let x = 1;", "}"];
        let patch = vec![
            "@@ -1,3 +1,5 @@",
            " fn main() {",
            "+    println!(\"start\");",
            "     let x = 1;",
            "+    println!(\"end\");",
            " }",
        ];
        let result = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(result.len(), 5);
        assert_eq!(result[1], "    println!(\"start\");");
        assert_eq!(result[3], "    println!(\"end\");");
    }

    #[test]
    fn test_remove_lines() {
        let content = vec![
            "fn main() {",
            "    println!(\"hello\");",
            "    println!(\"world\");",
            "}",
        ];
        let patch = vec![
            "@@ -1,4 +1,2 @@",
            " fn main() {",
            "-    println!(\"hello\");",
            "-    println!(\"world\");",
            " }",
        ];
        let result = apply_patch_internal(&content, &patch, false).unwrap();
        assert_eq!(result.len(), 2);
    }

    // ── patch body path safety (sandbox bypass defense) ──

    #[test]
    fn check_patch_body_paths_allows_relative_inside_tree() {
        let patch = "--- a/src/foo.rs\n+++ b/src/foo.rs\n@@ -1 +1 @@\n-old\n+new\n";
        assert!(check_patch_body_paths(patch, "src/foo.rs").is_ok());
    }

    #[test]
    fn check_patch_body_paths_rejects_absolute_etc_passwd() {
        // `+++ b//etc/passwd` parses to path `/etc/passwd` after the `b/`
        // convention prefix is stripped — the leading `/` survives and the
        // path is absolute. This is the canonical smuggling form: a patch
        // whose `+++ b/` header carries an absolute target past the top-level
        // `args.path` sandbox check.
        let patch = "--- a/src/foo.rs\n+++ b//etc/passwd\n@@ -1 +1 @@\n-old\n+new\n";
        let err = check_patch_body_paths(patch, "src/foo.rs").unwrap_err();
        assert!(err.contains("sandbox violation"), "got: {err}");
        assert!(err.contains("/etc/passwd"), "got: {err}");
    }

    #[test]
    fn check_patch_body_paths_rejects_dotdot_escape() {
        // `+++ b../../etc/passwd` is relative but escapes the working tree
        // via `..`. The `b/` prefix strips to `../../etc/passwd` — relative
        // but Component::ParentDir shows up.
        let patch = "--- a/x\n+++ b../../etc/passwd\n@@ -1 +1 @@\n-a\n+b\n";
        let err = check_patch_body_paths(patch, "x").unwrap_err();
        assert!(err.contains("sandbox violation"), "got: {err}");
        assert!(err.contains("'..' escape"), "got: {err}");
    }

    #[tokio::test]
    async fn apply_patch_rejects_sandbox_violation_in_body() {
        // End-to-end at the `Tool::execute` boundary: a patch whose `+++ b/`
        // header smuggles `/etc/passwd` while the top-level `args.path` looks
        // innocent. The tool must refuse with a sandbox-violation message
        // before reading or writing anything.
        let dir = tempdir().unwrap();
        let innocent = dir.path().join("foo.rs");
        std::fs::write(&innocent, "line1\nline2\nline3\n").unwrap();
        let malicious_patch =
            "--- a/foo.rs\n+++ b//etc/passwd\n@@ -1,2 +1,2 @@\n line1\n-line2\n+EVIL\n line3\n"
                .to_string();
        let args = serde_json::json!({
            "path": innocent.to_string_lossy(),
            "patch": malicious_patch,
        });
        let err = ApplyPatch.execute(args).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("sandbox violation"),
            "tool must surface sandbox violation, got: {msg}"
        );
        assert!(
            msg.contains("/etc/passwd"),
            "error must name the smuggled path, got: {msg}"
        );

        // Side-effect check: the innocent file must NOT have been touched.
        let after = std::fs::read_to_string(&innocent).unwrap();
        assert_eq!(after, "line1\nline2\nline3\n");
    }
}
