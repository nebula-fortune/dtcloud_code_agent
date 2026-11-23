//! `dtframe_validate` 工具：对 dt_frame 工作区跑 cargo 校验。
//!
//! agent 用 Bash 也能跑 cargo；这里多做三件事：按 action 拼好参数、限时并回收子进程、
//! 不让校验撞上联调服务的独立构建目录（`target-ui` 运行时锁着构建产物，两边共用会互相报
//! “拒绝访问”）。Actions：
//! - `check`：`cargo check -p <package>`
//! - `clippy`：`cargo clippy -p <package> --all-targets`
//! - `test`：`cargo test -p <package> [filter]`
//! - `fmt`：`cargo fmt -p <package> -- --check`（只检查，不改文件）

use crate::dtframe_common::{require_workspace, tail_chars};
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::ffi::OsStr;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::process::Command;

/// dt_frame 工作区 cargo 校验工具。
pub struct DtframeValidate;

impl DtframeValidate {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtframeValidate {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 校验动作：check / clippy / test / fmt
    action: String,
    /// crate 名，默认 dtadmin（业务代码所在的 crate）。
    #[serde(default)]
    package: Option<String>,
    /// test 动作的用例名过滤。
    #[serde(default)]
    filter: Option<String>,
    /// 超时秒数；缺省 test 900、其余 300。
    #[serde(default)]
    timeout_secs: Option<u64>,
}

const DEFAULT_PACKAGE: &str = "dtadmin";
/// dt_frame 全量测试约 5 分钟，首次编译更久，留足余量。
const TEST_TIMEOUT_SECS: u64 = 900;
const DEFAULT_TIMEOUT_SECS: u64 = 300;

#[async_trait::async_trait]
impl Tool for DtframeValidate {
    fn name(&self) -> &str {
        "dtframe_validate"
    }

    fn description(&self) -> &str {
        "Run cargo against a dt_frame workspace without fighting the dev server's build dir. \
         Actions: `check` — cargo check -p <package>; `clippy` — cargo clippy -p <package> \
         --all-targets; `test` — cargo test -p <package> [filter]; \
         `fmt` — cargo fmt -p <package> -- --check (report only). \
         `package` defaults to dtadmin. Runs with a timeout and never uses the dev server's \
         target-ui dir. Use after applying dtframe_scaffold snippets or editing Rust code; \
         run `test` twice before committing (dt_frame convention)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["check", "clippy", "test", "fmt"],
                    "description": "Validation action"
                },
                "package": {
                    "type": "string",
                    "description": "Crate name (default: dtadmin)"
                },
                "filter": {
                    "type": "string",
                    "description": "Test name filter (action=test only)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Timeout in seconds (default: 900 for test, 300 otherwise)"
                }
            },
            "required": ["action"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        let workspace = require_workspace()?;
        let cargo_args = cargo_args(
            &args.action,
            args.package.as_deref(),
            args.filter.as_deref(),
        )?;
        let timeout = Duration::from_secs(match (args.timeout_secs, args.action.as_str()) {
            (Some(secs), _) if secs > 0 => secs,
            (None, "test") => TEST_TIMEOUT_SECS,
            _ => DEFAULT_TIMEOUT_SECS,
        });

        let mut cmd = Command::new("cargo");
        cmd.args(&cargo_args)
            .current_dir(&workspace.root)
            .env("CARGO_TERM_COLOR", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // 超时后 future 被 drop：连带杀掉 cargo 及其子进程，不留僵死的编译。
            .kill_on_drop(true);
        let used_dev_dir = is_dev_target_dir(std::env::var_os("CARGO_TARGET_DIR").as_deref());
        if used_dev_dir {
            cmd.env_remove("CARGO_TARGET_DIR");
        }

        let started = Instant::now();
        let output = tokio::time::timeout(timeout, cmd.output()).await;
        let output = match output {
            Err(_) => {
                return Err(CoreError::ToolError(format!(
                    "`cargo {}` 超过 {timeout_secs} 秒未结束，已终止。\
                     首次编译可能较慢：用 timeout_secs 调大后重试。",
                    args.action,
                    timeout_secs = timeout.as_secs()
                )))
            }
            Ok(Err(e)) => {
                return Err(CoreError::ToolError(format!(
                    "无法启动 cargo（{e}）。确认 Rust 工具链已安装并在 PATH 里"
                )))
            }
            Ok(Ok(output)) => output,
        };
        let combined = [output.stdout, output.stderr].concat();
        let combined = String::from_utf8_lossy(&combined);
        Ok(summarize(
            &args.action,
            output.status.success(),
            &combined,
            started.elapsed().as_secs(),
            used_dev_dir,
        ))
    }
}

/// 按 action 拼出 cargo 子命令与参数。
///
/// `package` 与 `filter` 会原样进入命令行：只接受 crate 名字符（首字符必须是字母或数字，
/// 否则 `--release` 这类选项能冒充 crate 名），过滤词不许以 `-` 开头。
fn cargo_args(action: &str, package: Option<&str>, filter: Option<&str>) -> Result<Vec<String>> {
    let package = package
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .unwrap_or(DEFAULT_PACKAGE);
    if !package.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(CoreError::ToolError(format!(
            "package '{package}' 不合法：只能填 crate 名（字母或数字开头，可含 -、_）"
        )));
    }
    let owned = |items: &[&str]| items.iter().map(ToString::to_string).collect::<Vec<_>>();
    match action {
        "check" => Ok(owned(&["check", "-p", package])),
        "clippy" => Ok(owned(&["clippy", "-p", package, "--all-targets"])),
        "fmt" => Ok(owned(&["fmt", "-p", package, "--", "--check"])),
        "test" => {
            let mut args = owned(&["test", "-p", package]);
            if let Some(filter) = filter.map(str::trim).filter(|f| !f.is_empty()) {
                if filter.starts_with('-') {
                    return Err(CoreError::ToolError(
                        "filter 只能是测试名过滤词，不能以 - 开头".into(),
                    ));
                }
                args.push(filter.to_string());
            }
            Ok(args)
        }
        other => Err(CoreError::ToolError(format!(
            "unknown action '{other}'. Use: check, clippy, test, fmt"
        ))),
    }
}

/// 环境里的 `CARGO_TARGET_DIR` 是否指向联调服务的构建目录。
fn is_dev_target_dir(value: Option<&OsStr>) -> bool {
    value.is_some_and(|v| {
        let normalized = v.to_string_lossy().replace('\\', "/");
        normalized.trim_end_matches('/').ends_with("target-ui")
    })
}

fn summarize(
    action: &str,
    success: bool,
    combined: &str,
    elapsed_secs: u64,
    used_dev_dir: bool,
) -> String {
    let mut out = format!(
        "{} `cargo {action}` {}（{elapsed_secs} 秒）\n",
        if success { "✅" } else { "❌" },
        if success { "通过" } else { "未通过" }
    );
    if action == "test" {
        for line in combined
            .lines()
            .filter(|l| l.trim_start().starts_with("test result:"))
        {
            out.push_str(&format!("  {}\n", line.trim()));
        }
    }
    let warnings = combined.lines().filter(|l| l.contains("warning:")).count();
    if warnings > 0 {
        out.push_str(&format!("（输出里有 {warnings} 处 warning）\n"));
    }
    if used_dev_dir {
        out.push_str(
            "（已忽略指向 target-ui 的 CARGO_TARGET_DIR：联调服务的构建目录与校验不共用）\n",
        );
    }
    out.push('\n');
    out.push_str(&tail_chars(combined, 4000));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_args_follow_the_action_table() {
        assert_eq!(
            cargo_args("check", None, None).unwrap(),
            ["check", "-p", "dtadmin"]
        );
        assert_eq!(
            cargo_args("clippy", Some("dtdb"), None).unwrap(),
            ["clippy", "-p", "dtdb", "--all-targets"]
        );
        assert_eq!(
            cargo_args("fmt", None, None).unwrap(),
            ["fmt", "-p", "dtadmin", "--", "--check"]
        );
        assert_eq!(
            cargo_args("test", None, None).unwrap(),
            ["test", "-p", "dtadmin"]
        );
        assert_eq!(
            cargo_args("test", Some(" dtadmin "), Some("business::")).unwrap(),
            ["test", "-p", "dtadmin", "business::"]
        );
        // 空串回落默认值。
        assert_eq!(
            cargo_args("test", Some(""), Some("  ")).unwrap(),
            ["test", "-p", "dtadmin"]
        );
    }

    #[test]
    fn cargo_args_reject_injection_and_unknown_actions() {
        let err = cargo_args("check", Some("--release"), None).unwrap_err();
        assert!(err.to_string().contains("不合法"));
        assert!(cargo_args("test", None, Some("--help")).is_err());
        assert!(cargo_args("build", None, None).is_err());
    }

    #[test]
    fn dev_target_dir_is_detected_regardless_of_separators() {
        assert!(is_dev_target_dir(Some(OsStr::new("D:\\ws\\target-ui"))));
        assert!(is_dev_target_dir(Some(OsStr::new("/ws/target-ui/"))));
        assert!(!is_dev_target_dir(Some(OsStr::new("/ws/target"))));
        assert!(!is_dev_target_dir(None));
    }

    #[test]
    fn summarize_highlights_results_and_tail() {
        let ok = summarize(
            "test",
            true,
            "running 3 tests\ntest result: ok. 3 passed; 0 failed; 0 ignored\n",
            12,
            false,
        );
        assert!(ok.starts_with("✅ `cargo test` 通过（12 秒）"));
        assert!(ok.contains("test result: ok. 3 passed"));
        assert!(!ok.contains("warning"));

        let failed = summarize(
            "check",
            false,
            "error[E0425]: cannot find value\nwarning: unused variable",
            3,
            true,
        );
        assert!(failed.starts_with("❌ `cargo check` 未通过"));
        assert!(failed.contains("1 处 warning"));
        assert!(failed.contains("已忽略指向 target-ui"));
        assert!(failed.contains("error[E0425]"));
    }

    #[tokio::test]
    async fn gate_reports_when_outside_a_workspace() {
        // 测试进程不在 dt_frame 工作区：不启动 cargo。
        let err = DtframeValidate::new()
            .execute(serde_json::json!({"action": "check"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("不是 dt_frame 工作区"), "{err}");
    }

    #[test]
    fn schema_is_well_formed() {
        let t = DtframeValidate::new();
        assert!(!t.read_only());
        let s = t.schema();
        let enums = s["properties"]["action"]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("action enum"));
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(names, ["check", "clippy", "test", "fmt"]);
    }
}
