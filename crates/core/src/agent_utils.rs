//! Utility functions for Agent — formatting, truncation, path extraction.

use serde_json;

/// Pretty-print JSON arguments for display (truncated to 200 chars).
pub fn format_args_pretty(args: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
        let s = serde_json::to_string_pretty(&val).unwrap_or_else(|_| args.to_string());
        if s.len() > 200 { format!("{}…", &s[..200]) } else { s }
    } else {
        args.to_string()
    }
}

/// Truncate a result string to `max` chars, appending a byte-total note when truncated.
pub fn truncate_result(content: &str, max: usize) -> String {
    if content.len() > max {
        format!("{}…\n  ({} bytes total)", &content[..max], content.len())
    } else {
        content.to_string()
    }
}

/// Extract file paths from tool arguments for write-tool snapshotting.
pub fn extract_write_paths(tool_name: &str, args: &serde_json::Value) -> Vec<std::path::PathBuf> {
    use std::path::PathBuf;
    let obj = match args.as_object() {
        Some(o) => o,
        None => return Vec::new(),
    };
    let get_str = |key: &str| obj.get(key).and_then(|v| v.as_str()).filter(|s| !s.is_empty());

    match tool_name {
        "write_file" | "edit_file" => {
            get_str("path").map(|p| vec![PathBuf::from(p)]).unwrap_or_default()
        }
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
