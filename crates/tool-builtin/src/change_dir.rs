//! change_dir: switch the agent's working directory.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct ChangeDir;

#[derive(Deserialize)]
struct Args {
    path: String,
}

#[async_trait]
impl Tool for ChangeDir {
    fn name(&self) -> &str {
        "change_dir"
    }
    fn description(&self) -> &str {
        "Change the working directory for subsequent tool calls. Updates the agent's workspace root."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory path to switch to" }
            },
            "required": ["path"]
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        let path = std::path::Path::new(&args.path);
        if !path.exists() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "directory '{}' does not exist",
                args.path
            )));
        }
        if !path.is_dir() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "'{}' is not a directory",
                args.path
            )));
        }

        std::env::set_current_dir(path).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to change directory: {}",
                e
            ))
        })?;

        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        Ok(format!("Working directory changed to: {}", cwd))
    }
}
