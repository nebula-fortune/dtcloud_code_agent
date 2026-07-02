//! glob tool: find files by glob pattern.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct Glob;

#[derive(Deserialize)]
struct Args {
    pattern: String,
    #[serde(default)]
    path: Option<String>,
}

#[async_trait]
impl Tool for Glob {
    fn name(&self) -> &'static str {
        "glob"
    }

    fn description(&self) -> &'static str {
        "Find files by glob pattern (e.g. '**/*.rs', 'src/**/*.ts'). ** crosses directories, * does not."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern" },
                "path": { "type": "string", "description": "Base directory (default: current dir)" }
            },
            "required": ["pattern"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let _base = args.path.unwrap_or_else(|| ".".to_string());
        let pattern = args.pattern;

        let paths: Vec<_> = glob::glob_with(
            &pattern,
            glob::MatchOptions {
                case_sensitive: true,
                require_literal_separator: false,
                require_literal_leading_dot: false,
            },
        )
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid glob pattern: {e}"))
        })?
        .filter_map(std::result::Result::ok)
        .map(|p| p.display().to_string())
        .collect();

        if paths.is_empty() {
            Ok("No files found".to_string())
        } else {
            Ok(paths.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-glob-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[tokio::test]
    async fn glob_matches_extension_under_base() {
        let dir = unique_tmp_dir("ext");
        std::fs::write(dir.join("a.rs"), "").unwrap();
        std::fs::write(dir.join("b.rs"), "").unwrap();
        std::fs::write(dir.join("c.txt"), "").unwrap();
        let pattern = format!("{}/*.rs", dir.to_str().unwrap());
        let out = Glob
            .execute(serde_json::json!({ "pattern": pattern }))
            .await
            .unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "got: {out}");
        assert!(out.contains("a.rs"));
        assert!(out.contains("b.rs"));
        assert!(!out.contains("c.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn glob_no_match_returns_no_files() {
        let out = Glob
            .execute(serde_json::json!({
                "pattern": "/tmp/dtcloud-glob-definitely-no-match-zzzz/*.xyz"
            }))
            .await
            .unwrap();
        assert_eq!(out, "No files found");
    }

    #[tokio::test]
    async fn glob_invalid_args_errors() {
        let err = Glob
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
