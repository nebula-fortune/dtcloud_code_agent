//! ls tool: list directory contents.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct Ls;

#[derive(Deserialize)]
struct Args {
    path: String,
}

#[async_trait]
impl Tool for Ls {
    fn name(&self) -> &str {
        "ls"
    }

    fn description(&self) -> &str {
        "List directory contents. Directories are marked with '/'."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory path to list" }
            },
            "required": ["path"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        let mut entries = tokio::fs::read_dir(&args.path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to list {}: {}",
                args.path, e
            ))
        })?;

        let mut result = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("read_dir error: {}", e))
        })? {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry
                .file_type()
                .await
                .map(|ft| ft.is_dir())
                .unwrap_or(false);
            if is_dir {
                result.push(format!("{}/", name));
            } else {
                result.push(name);
            }
        }

        result.sort();
        Ok(result.join("\n"))
    }
}
