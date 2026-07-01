//! grep tool: search file contents by regex.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;

pub struct Grep;

#[derive(Deserialize)]
struct Args {
    pattern: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "default_context")]
    context: usize,
}

fn default_context() -> usize {
    3
}

#[async_trait]
impl Tool for Grep {
    fn name(&self) -> &'static str {
        "grep"
    }

    fn description(&self) -> &'static str {
        "Search file contents by regular expression under a directory. Returns matching lines with context."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Regex pattern to search" },
                "path": { "type": "string", "description": "Directory or file to search (default: current dir)" },
                "context": { "type": "integer", "description": "Lines of context (default 3)" }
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

        let re = Regex::new(&args.pattern).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid regex: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());
        let base_path = Path::new(&base);

        let mut results = Vec::new();
        search_dir(base_path, &re, args.context, &mut results).await;

        if results.is_empty() {
            Ok("No matches found".to_string())
        } else {
            Ok(results.join("\n"))
        }
    }
}

async fn search_dir(dir: &Path, re: &Regex, context: usize, results: &mut Vec<String>) {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let ft = match entry.file_type().await {
            Ok(ft) => ft,
            Err(_) => continue,
        };

        if ft.is_dir() {
            // Skip hidden and common build dirs.
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || matches!(name.as_str(), "target" | "node_modules" | "__pycache__")
            {
                continue;
            }
            // Box the recursive call to satisfy the compiler.
            Box::pin(search_dir(&path, re, context, results)).await;
        } else if ft.is_file() {
            search_file(&path, re, context, results).await;
        }
    }
}

async fn search_file(path: &Path, re: &Regex, context: usize, results: &mut Vec<String>) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    let lines: Vec<&str> = content.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if re.is_match(line) {
            let start = i.saturating_sub(context);
            let end = (i + context + 1).min(lines.len());
            results.push(format!("{}:{}", path.display(), i + 1));
            for (j, line) in lines[start..end].iter().enumerate() {
                let line_num = start + j;
                let prefix = if line_num == i { ">" } else { " " };
                results.push(format!("  {}{:>4}\t{}", prefix, line_num + 1, line));
            }
        }
    }
}
