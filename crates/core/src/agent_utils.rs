//! Utility functions for Agent — formatting, truncation, path extraction.

use serde_json;

/// Return the largest byte index `<= max` that is a valid UTF-8 char boundary.
/// Used to make `&s[..N]`-style truncation UTF-8 safe for multibyte content
/// (中文/emoji). `str::floor_char_boundary` does exactly this but only since
/// Rust 1.80; our MSRV is 1.75, so we reimplement it.
fn floor_boundary(s: &str, max: usize) -> usize {
    if max >= s.len() {
        return s.len();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Pretty-print JSON arguments for display (truncated to 200 chars).
#[must_use]
pub fn format_args_pretty(args: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
        let s = serde_json::to_string_pretty(&val).unwrap_or_else(|_| args.to_string());
        if s.len() > 200 {
            let cut = floor_boundary(&s, 200);
            format!("{}…", &s[..cut])
        } else {
            s
        }
    } else {
        args.to_string()
    }
}

/// Truncate a result string to `max` chars, appending a byte-total note when truncated.
#[must_use]
pub fn truncate_result(content: &str, max: usize) -> String {
    if content.len() > max {
        let cut = floor_boundary(content, max);
        format!("{}…\n  ({} bytes total)", &content[..cut], content.len())
    } else {
        content.to_string()
    }
}

/// Extract file paths from tool arguments for write-tool snapshotting.
#[must_use]
pub fn extract_write_paths(tool_name: &str, args: &serde_json::Value) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let obj = match args.as_object() {
        Some(o) => o,
        None => return Vec::new(),
    };
    let get_str = |key: &str| {
        obj.get(key)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
    };

    match tool_name {
        "write_file" | "edit_file" | "apply_patch" => get_str("path")
            .map(|p| vec![PathBuf::from(p)])
            .unwrap_or_default(),
        "move_file" => {
            let mut paths = Vec::new();
            if let Some(s) = get_str("source") {
                paths.push(PathBuf::from(s));
            }
            if let Some(d) = get_str("destination") {
                paths.push(PathBuf::from(d));
            }
            paths
        }
        // search_replace operates on directories/globs — skip for simplicity.
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_format_args_pretty_valid_json() {
        let result = format_args_pretty(r#"{"key": "value"}"#);
        assert!(result.contains("key"));
        assert!(result.contains("value"));
    }

    #[test]
    fn test_format_args_pretty_invalid() {
        let result = format_args_pretty("not json");
        assert_eq!(result, "not json");
    }

    #[test]
    fn test_format_args_pretty_truncated() {
        let long = serde_json::json!({"data": "x".repeat(300)});
        let result = format_args_pretty(&long.to_string());
        assert!(result.len() <= 210); // 200 chars + ellipsis
    }

    #[test]
    fn test_truncate_result_short() {
        let result = truncate_result("hello", 100);
        assert_eq!(result, "hello");
    }

    #[test]
    fn test_truncate_result_long() {
        let result = truncate_result("hello world", 5);
        assert!(result.starts_with("hello"));
        assert!(result.contains("bytes total"));
    }

    #[test]
    fn test_extract_write_paths_write_file() {
        let args = json!({"path": "src/main.rs"});
        let paths = extract_write_paths("write_file", &args);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].to_str().unwrap(), "src/main.rs");
    }

    #[test]
    fn test_extract_write_paths_move_file() {
        let args = json!({"source": "a.rs", "destination": "b.rs"});
        let paths = extract_write_paths("move_file", &args);
        assert_eq!(paths.len(), 2);
    }

    #[test]
    fn test_extract_write_paths_no_path() {
        let args = json!({"other": "val"});
        let paths = extract_write_paths("edit_file", &args);
        assert!(paths.is_empty());
    }

    #[test]
    fn test_extract_write_paths_not_object() {
        let paths = extract_write_paths("write_file", &json!("string"));
        assert!(paths.is_empty());
    }

    #[test]
    fn test_extract_write_paths_unknown_tool() {
        let args = json!({"path": "file.txt"});
        let paths = extract_write_paths("unknown_tool", &args);
        assert!(paths.is_empty());
    }

    #[test]
    fn test_extract_write_paths_includes_apply_patch() {
        // Regression: `apply_patch` edits a single file via a `path`
        // arg (same shape as `edit_file`). Previously the match arm
        // silently dropped it, so the auto-commit snapshot logic in
        // `commit_auto` never saw the touched path and the user's
        // working tree drifted from the conversation's recorded edits.
        let args = json!({
            "path": "src/lib/foo.rs",
            "patch": "--- a/src/lib/foo.rs\n+++ b/src/lib/foo.rs\n@@ -1 +1 @@\n-old\n+new\n"
        });
        let paths = extract_write_paths("apply_patch", &args);
        assert_eq!(paths.len(), 1, "apply_patch must surface exactly one path");
        assert_eq!(paths[0].to_str().unwrap(), "src/lib/foo.rs");
    }

    #[test]
    fn test_extract_write_paths_apply_patch_missing_path() {
        // `path` missing or non-string yields an empty path list — same
        // behavior as the other write tools. Defensive guard against
        // an upstream schema change silently dropping.
        let args = json!({"patch": "--- a/x\n+++ b/x\n@@ -1 +1 @@\n"});
        let paths = extract_write_paths("apply_patch", &args);
        assert!(paths.is_empty());
    }

    // --- UTF-8 truncation safety (regression: was panic on multibyte) ---

    #[test]
    fn truncate_result_keeps_full_multibyte_char() {
        // "缓存" × 100 = 200 chars = 600 bytes. max=500 bytes must roll back
        // to byte 498 (a char boundary) = 166 chars = 83 "缓存" pairs, and
        // append the ellipsis + note. Must NOT panic.
        let content: String = "缓存".repeat(100);
        let out = truncate_result(&content, 500);
        assert!(out.ends_with("bytes total)"));
        assert!(out.contains('…'));
        assert_eq!(out.matches("缓存").count(), 83);
    }

    #[test]
    fn truncate_result_rolls_back_to_char_boundary() {
        // 167 * 缓 (3 bytes each) = 501 bytes. Byte 500 lands inside the
        // 167th 缓 (499..502). Must roll back to byte 498 (end of char 166),
        // not panic.
        let content: String = "缓".repeat(167); // 501 bytes
        let out = truncate_result(&content, 500);
        assert!(out.contains('…'));
        // 166 chars kept (498 bytes), not 167.
        assert_eq!(out.matches('缓').count(), 166);
    }

    #[test]
    fn truncate_result_short_string_unchanged() {
        let out = truncate_result("hello", 100);
        assert_eq!(out, "hello");
    }

    #[test]
    fn format_args_pretty_multibyte_no_panic() {
        // JSON value with CJK content longer than 200 bytes — previously
        // panicked when byte 200 fell inside a multibyte char.
        let long: String = "测试".repeat(120); // 720 bytes
        let args = format!("{{\"q\":\"{long}\"}}");
        let out = format_args_pretty(&args);
        assert!(out.contains('…'));
        assert!(out.contains("\"q\""));
    }
}
