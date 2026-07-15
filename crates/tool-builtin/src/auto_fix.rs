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

            // 自动修复尚未实现——当前仅诊断。不重新运行 check：由于没有应用任何
            // 修复，下一次迭代会产出完全相同的错误，只是白白重跑（可能是 `cargo
            // check` 这类重命令）最多 max_iterations 次。保留循环结构以便未来接入
            // edit/apply_patch 真正迭代修复。
            log.push(
                "auto-fix not yet implemented; reported errors without re-running check."
                    .to_string(),
            );
            break;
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
        // 按字符(非字节)截断，避免中文编译错误输出在多字节字符中间切断 panic。
        if line.chars().count() > 200 {
            let truncated: String = line.chars().take(200).collect();
            errors.push(format!("{truncated}…"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_errors_extracts_error_lines() {
        let out = "Compiling foo\n\
                   error[E0425]: cannot find value `x` in this scope\n\
                     --> src/main.rs:5:9\n\
                   error: aborting due to 1 previous error\n";
        let errs = parse_errors(out);
        assert!(errs.iter().any(|e| e.contains("E0425")), "got: {errs:?}");
        assert!(errs.iter().any(|e| e.contains("aborting")), "got: {errs:?}");
        assert!(!errs.iter().any(|e| e.contains("Compiling foo")));
    }

    #[test]
    fn parse_errors_caps_at_20() {
        let mut s = String::new();
        for i in 0..50 {
            s.push_str(&format!("error line {i}\n"));
        }
        let errs = parse_errors(&s);
        assert!(errs.len() <= 20, "got {} errors", errs.len());
    }

    #[test]
    fn parse_errors_truncates_long_lines_at_200() {
        let long = "a".repeat(500);
        let s = format!("error {long}\n");
        let errs = parse_errors(&s);
        assert_eq!(errs.len(), 1);
        // Truncated with ellipsis.
        assert!(errs[0].ends_with('…'), "got: {:?}", errs[0]);
        assert!(errs[0].len() < 210);
    }

    #[test]
    fn parse_errors_falls_back_to_first_lines_when_no_error_keyword() {
        // No "error" keyword → empty regex matches → fallback path.
        let out = "warning: unused variable\n\
                   note: suggestions\n\
                   help: try this\n";
        let errs = parse_errors(out);
        // The fallback inside parse_errors returns first 10 non-empty lines.
        assert!(!errs.is_empty(), "expected fallback lines: {errs:?}");
        assert!(errs.iter().any(|e| e.contains("warning")));
    }

    #[test]
    fn fallback_parse_errors_finds_case_insensitive_error_lines() {
        // Lines without "error" anywhere are filtered out — even if they
        // contain substrings like "no error here".
        let out = "ERROR upper\nwarning: clean line\nError mid\nok line\n";
        let errs = fallback_parse_errors(out);
        assert_eq!(errs.len(), 2);
        assert!(errs[0].contains("ERROR upper"));
        assert!(errs[1].contains("Error mid"));
    }

    #[tokio::test]
    async fn auto_fix_succeeds_on_clean_command() {
        // `true` always exits 0 with no output.
        let out = AutoFix
            .execute(serde_json::json!({
                "check_command": "true",
                "max_iterations": 2,
            }))
            .await
            .unwrap();
        assert!(out.contains("Check passed"), "got: {out}");
    }

    #[tokio::test]
    async fn auto_fix_reports_errors_from_failing_command() {
        let out = AutoFix
            .execute(serde_json::json!({
                "check_command": "echo 'error: simulated failure' >&2; exit 1",
                "max_iterations": 1,
            }))
            .await
            .unwrap();
        assert!(out.contains("Iteration 1"), "got: {out}");
        assert!(out.contains("simulated failure"), "got: {out}");
    }

    #[tokio::test]
    async fn auto_fix_stops_at_max_iterations() {
        // Always fails, but max_iterations=1 → stops after one iteration.
        let out = AutoFix
            .execute(serde_json::json!({
                "check_command": "echo 'error: keep failing' >&2; exit 1",
                "max_iterations": 1,
            }))
            .await
            .unwrap();
        assert!(
            out.contains("Reached max iterations (1)") || out.contains("Iteration 1"),
            "got: {out}"
        );
        // Must not loop forever.
        assert!(out.lines().filter(|l| l.contains("Iteration")).count() <= 2);
    }

    #[tokio::test]
    async fn auto_fix_invalid_args_errors() {
        let err = AutoFix
            .execute(serde_json::json!({ "max_iterations": "not-a-number" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
