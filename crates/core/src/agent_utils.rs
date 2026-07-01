//! Utility functions for Agent — formatting, truncation, path extraction.

use serde_json;

/// Pretty-print JSON arguments for display (truncated to 200 chars).
#[must_use]
pub fn format_args_pretty(args: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
        let s = serde_json::to_string_pretty(&val).unwrap_or_else(|_| args.to_string());
        if s.len() > 200 {
            format!("{}…", &s[..200])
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
        format!("{}…\n  ({} bytes total)", &content[..max], content.len())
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
        "write_file" | "edit_file" => get_str("path")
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
}
