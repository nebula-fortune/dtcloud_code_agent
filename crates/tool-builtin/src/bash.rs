//! bash tool: run a shell command.

use async_trait::async_trait;
use reasonix_core::error::Result;
use reasonix_core::tool::Tool;
use serde::Deserialize;

pub struct Bash;

#[derive(Deserialize)]
struct Args {
    command: String,
    #[serde(default = "default_timeout")]
    timeout_seconds: u64,
}

fn default_timeout() -> u64 {
    120
}

#[async_trait]
impl Tool for Bash {
    fn name(&self) -> &str {
        "Bash"
    }

    fn description(&self) -> &str {
        "Run a shell command and return its stdout and stderr. Use timeout_seconds to limit execution time (default 120s)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command to run" },
                "timeout_seconds": { "type": "integer", "description": "Timeout in seconds (default 120)" }
            },
            "required": ["command"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| reasonix_core::error::CoreError::ToolError(format!("invalid args: {}", e)))?;

        let output = tokio::time::timeout(
            std::time::Duration::from_secs(args.timeout_seconds),
            tokio::process::Command::new("bash")
                .arg("-c")
                .arg(&args.command)
                .output(),
        )
        .await
        .map_err(|_| reasonix_core::error::CoreError::ToolError("command timed out".to_string()))?
        .map_err(|e| reasonix_core::error::CoreError::ToolError(
            format!("failed to run command: {}", e)
        ))?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        let mut result = String::new();
        if !stdout.is_empty() {
            result.push_str(&stdout);
        }
        if !stderr.is_empty() {
            if !result.is_empty() {
                result.push('\n');
            }
            result.push_str("[stderr] ");
            result.push_str(&stderr);
        }

        if !output.status.success() {
            result.push_str(&format!("\n[exit code: {}]", output.status.code().unwrap_or(-1)));
        }

        Ok(result)
    }
}
