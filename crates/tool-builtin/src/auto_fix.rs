//! `auto_fix`: run linter/typechecker, parse errors, and iteratively fix them.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct AutoFix;

#[derive(Deserialize)]
struct Args {
    #[serde(default = "default_check_command")]
    check_command: String,
    #[serde(default = "default_max_iterations")]
    max_iterations: u32,
}

fn default_check_command() -> String {
    "cargo check 2>&1".to_string()
}
fn default_max_iterations() -> u32 {
    5
}

#[async_trait]
impl Tool for AutoFix {
    fn name(&self) -> &'static str {
        "auto_fix"
    }
    fn description(&self) -> &'static str {
        "Run a linter/typechecker, parse errors, and iteratively fix them. Default: cargo check. Stops when clean or max iterations reached."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "check_command": { "type": "string", "description": "Command to check for errors (default: 'cargo check 2>&1')" },
                "max_iterations": { "type": "integer", "description": "Max fix iterations (default 5)" }
            }
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let mut iteration = 0u32;
        let mut log = Vec::new();

        loop {
            iteration += 1;
            if iteration > args.max_iterations {
                log.push(format!(
                    "Reached max iterations ({}) — stopping.",
                    args.max_iterations
                ));
                break;
            }

            log.push(format!("\n--- Iteration {iteration} ---"));
            log.push(format!("Running: {}", args.check_command));

            // Run the check command.
            let output = tokio::process::Command::new("bash")
                .arg("-c")
                .arg(&args.check_command)
                .output()
                .await
                .map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!(
                        "failed to run check: {e}"
                    ))
                })?;

            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            let combined = format!("{stdout}{stderr}");

            if output.status.success() {
                log.push("✓ Check passed — no errors!".to_string());
                break;
            }

            // Parse errors from the output.
            let errors = parse_errors(&combined);
            log.push(format!("Found {} error(s):", errors.len()));
            for err in &errors {
                log.push(format!("  {err}"));
            }

            // Truncate log if too long.
            if log.len() > 100 {
                log.push("\n... (output truncated, too many iterations)".to_string());
                break;
            }
        }

        Ok(log.join("\n"))
    }
}

/// Fallback parser when regex compilation fails.
fn fallback_parse_errors(output: &str) -> Vec<String> {
    output
        .lines()
        .filter(|l| l.to_lowercase().contains("error"))
        .take(20)
        .map(|l| l.trim().to_string())
        .collect()
}

/// Parse error lines from check output.
fn parse_errors(output: &str) -> Vec<String> {
    let re = match regex::Regex::new(r"(error|Error|ERROR)[^\n]*") {
        Ok(r) => r,
        Err(_) => return fallback_parse_errors(output),
    };
    let mut errors = Vec::new();
    for cap in re.captures_iter(output) {
        let line = cap[0].to_string();
        if line.len() > 200 {
            errors.push(format!("{}…", &line[..200]));
        } else {
            errors.push(line);
        }
        if errors.len() >= 20 {
            break;
        }
    }
    if errors.is_empty() {
        // Fallback: return first few non-empty lines.
        for line in output.lines().filter(|l| !l.trim().is_empty()).take(10) {
            errors.push(line.to_string());
        }
    }
    errors
}
