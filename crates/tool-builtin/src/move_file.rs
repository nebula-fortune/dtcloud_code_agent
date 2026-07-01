//! move_file tool: rename or move a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct MoveFile;

#[derive(Deserialize)]
struct Args {
    source: String,
    destination: String,
}

#[async_trait]
impl Tool for MoveFile {
    fn name(&self) -> &str {
        "move_file"
    }

    fn description(&self) -> &str {
        "Move or rename a file from source to destination. Creates destination parent directories if needed."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "source": { "type": "string", "description": "Source path" },
                "destination": { "type": "string", "description": "Destination path" }
            },
            "required": ["source", "destination"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        // Create destination parent dirs.
        if let Some(parent) = std::path::Path::new(&args.destination).parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to create dirs: {}",
                    e
                ))
            })?;
        }

        tokio::fs::rename(&args.source, &args.destination)
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to move {} to {}: {}",
                    args.source, args.destination, e
                ))
            })?;

        Ok(format!("Moved {} to {}", args.source, args.destination))
    }
}
