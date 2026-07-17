//! `plan_exit` tool: ask the user to approve the plan and switch to build mode.
//!
//! 对标 OpenCode `tool/plan.ts`(`PlanExitTool`)。OpenCode 的 plan agent 在落盘
//! plan 后调 `plan_exit` 工具,工具内调 `question.ask` 问用户"Plan at `path` is
//! complete. Would you like to switch to the build agent and start implementing?",
//! 用户答 "Yes" 则切 build agent,答 "No" 抛 `RejectedError` 留 plan agent。
//!
//! 本档档B 軅量适配(终端 REPL agent 单终端同步):
//! - 复用 ask_user 的 render/resolve stdin 模式(对标 OpenCode `question.ask`),
//!   同步阻塞读 stdin 一行,空行/Ctrl-D = "No"(对标 OpenCode `RejectedError`),
//!   "yes"/"y"/数字索引 0 = "Yes" 切 build。
//! - 工具是只读的(无文件副作用)。execute 在 tokio 异步上下文里阻塞读 stdin,
//!   故用 `tokio::task::spawn_blocking` 包 std `io::stdin()` 阻塞调用,不 stall runtime。
//! - 工具返回切模式决策给 agent:agent 调此工具后,根据返回的 "approved"/"rejected"
//!   决定下一步——approved 则停止本轮(等用户下轮 `/plan exit` 真切 build),rejected
//!   则继续迭代 plan。**真切 build mode 由用户走 `/plan exit` slash 触发**(档A 路径),
//!   因工具无法改 sandbox/gate/network 三轴(那是 chat REPL 的 build_* helpers �事)。
//!   档B 工具化让 agent 主动问切对标 OpenCode,真切仍走 slash 是本仓单终端架构取舍。
//! - schema 对标 OpenCode `plan-exit.txt` 工具描述 + `plan_exit` 工具的 `question.ask`
//!   双选项(Yes/No)。本仓 schema 含 `plan_path`(必填)让 agent 告知用户 plan 落盘位置。

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

/// Parameters for the plan_exit tool. 对标 OpenCode `plan_exit` 工具的 `question.ask`
/// 双选项(Yes/No),本仓加 `plan_path` 必填让 agent 告知用户 plan 落盘位置。
#[derive(Debug, Deserialize)]
struct Args {
    /// Path to the plan file the agent just wrote. 对标 OpenCode `plan` relative
    /// path shown in the question text ("Plan at <plan> is complete...").
    plan_path: String,
}

/// `plan_exit` tool: ask the user to approve the plan and switch to build mode.
/// 对标 OpenCode `tool/plan.ts` `PlanExitTool`.
pub struct PlanExit;

impl PlanExit {
    /// Render the approval question to stderr. 对标 OpenCode `question.ask` 的
    /// `question` + `options` 渲染。复用 ask_user 的 ANSI 形状(header + question +
    /// `[N] label — description` 选项)。
    ///
    /// Kept as a free function so tests can call it without touching stdin.
    fn render(plan_path: &str) -> String {
        let mut out = String::new();
        out.push_str("\x1b[1;36mBuild Agent\x1b[0m\n");
        out.push_str(&format!(
            "\x1b[1mPlan at {} is complete. Would you like to switch to the build agent and start implementing?\x1b[0m\n",
            plan_path
        ));
        out.push_str(
            "  \x1b[1;33m[0]\x1b[0m Yes — Switch to build agent and start implementing the plan\n",
        );
        out.push_str(
            "  \x1b[1;33m[1]\x1b[0m No — Stay with plan agent to continue refining the plan\n",
        );
        out.push_str("\x1b[2m(enter number or label, blank = No)\x1b[0m\n");
        out
    }

    /// Resolve a raw user input line into "approved" or "rejected".
    /// 对标 OpenCode `answers[0]?.[0] === "No"` ? `RejectedError` : 切 build。
    /// - 空行/Ctrl-D → "rejected"(对标 OpenCode `RejectedError`,留 plan agent)
    /// - "yes"/"y"/"0" → "approved"(对标 OpenCode "Yes" 切 build)
    /// - "no"/"n"/"1" → "rejected"
    /// - 其他 → "rejected"(lenient 默认拒,防误切 build)
    fn resolve(input: &str) -> &'static str {
        let trimmed = input.trim().to_lowercase();
        if trimmed.is_empty()
            || trimmed == "n"
            || trimmed == "no"
            || trimmed == "1"
            || trimmed == "reject"
            || trimmed == "rejected"
        {
            "rejected"
        } else if trimmed == "y"
            || trimmed == "yes"
            || trimmed == "0"
            || trimmed == "approve"
            || trimmed == "approved"
        {
            "approved"
        } else {
            // Lenient: unknown input defaults to rejected (防误切 build,对标
            // OpenCode `answers[0]?.[0] === "No"` 严判语义)。
            "rejected"
        }
    }
}

#[async_trait]
impl Tool for PlanExit {
    fn name(&self) -> &'static str {
        "plan_exit"
    }

    fn description(&self) -> &'static str {
        "Ask the user to approve the completed plan and switch to the build agent for implementation. \
         Call this AFTER you have written the final plan to `.dtcloud-code/plans/*.md`. \
         The user is prompted to choose Yes (switch to build) or No (stay with plan to refine). \
         Returns 'approved' or 'rejected'. On 'approved', stop and tell the user to run `/plan exit` \
         to actually switch modes (the tool itself cannot rebuild the sandbox). On 'rejected', \
         continue refining the plan per the user's feedback. \
         Args: 'plan_path' (the path to the plan file you just wrote)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "plan_path": {
                    "type": "string",
                    "description": "Path to the plan file you just wrote (e.g. .dtcloud-code/plans/fix-bug-1700000000.md)"
                }
            },
            "required": ["plan_path"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        if args.plan_path.trim().is_empty() {
            return Err(CoreError::ToolError(
                "plan_exit: 'plan_path' must not be empty".to_string(),
            ));
        }

        // Render question + options to stderr (对标 OpenCode `events.publish`).
        let rendered = Self::render(&args.plan_path);
        eprint!("{rendered}");
        std::io::Write::flush(&mut std::io::stderr())
            .map_err(|e| CoreError::ToolError(format!("flush stderr: {e}")))?;

        // Blocking stdin read in spawn_blocking so we don't stall the tokio
        // runtime (对标 OpenCode `Deferred.await` — synchronous here).
        let input = tokio::task::spawn_blocking(|| -> std::io::Result<String> {
            let mut buf = String::new();
            std::io::stdin().read_line(&mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("read stdin join: {e}")))?
        .map_err(|e| CoreError::ToolError(format!("read stdin: {e}")))?;

        let decision = Self::resolve(&input);

        Ok(match decision {
            "approved" => format!(
                "User approved the plan at {}. Run `/plan exit` to switch to build mode and start implementing.",
                args.plan_path
            ),
            "rejected" => format!(
                "User rejected switching to build mode. Stay with the plan agent and continue refining the plan at {} per the user's feedback.",
                args.plan_path
            ),
            // unreachable: resolve only returns "approved" or "rejected".
            other => format!("Unknown decision: {other}"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_includes_plan_path_and_yes_no_options() {
        let out = PlanExit::render(".dtcloud-code/plans/fix-1.md");
        assert!(out.contains("Build Agent"), "header shown: {out}");
        assert!(
            out.contains("fix-1.md"),
            "plan path shown in question: {out}"
        );
        assert!(
            out.contains("Would you like to switch"),
            "question shown: {out}"
        );
        assert!(out.contains("[0]"), "Yes option indexed 0: {out}");
        assert!(out.contains("Yes"), "Yes label: {out}");
        assert!(out.contains("build agent"), "Yes description: {out}");
        assert!(out.contains("[1]"), "No option indexed 1: {out}");
        assert!(out.contains("No"), "No label: {out}");
        assert!(out.contains("refining"), "No description: {out}");
        assert!(out.contains("blank = No"), "hint defaults to No: {out}");
    }

    #[test]
    fn resolve_empty_is_rejected() {
        assert_eq!(PlanExit::resolve(""), "rejected");
        assert_eq!(PlanExit::resolve("   "), "rejected");
        assert_eq!(PlanExit::resolve("\n"), "rejected");
    }

    #[test]
    fn resolve_yes_variants_approved() {
        assert_eq!(PlanExit::resolve("y"), "approved");
        assert_eq!(PlanExit::resolve("yes"), "approved");
        assert_eq!(PlanExit::resolve("Yes"), "approved");
        assert_eq!(PlanExit::resolve("YES"), "approved");
        assert_eq!(PlanExit::resolve("0"), "approved");
        assert_eq!(PlanExit::resolve("approve"), "approved");
        assert_eq!(PlanExit::resolve("approved"), "approved");
    }

    #[test]
    fn resolve_no_variants_rejected() {
        assert_eq!(PlanExit::resolve("n"), "rejected");
        assert_eq!(PlanExit::resolve("no"), "rejected");
        assert_eq!(PlanExit::resolve("No"), "rejected");
        assert_eq!(PlanExit::resolve("1"), "rejected");
        assert_eq!(PlanExit::resolve("reject"), "rejected");
        assert_eq!(PlanExit::resolve("rejected"), "rejected");
    }

    #[test]
    fn resolve_unknown_defaults_rejected() {
        // Lenient: unknown input defaults to rejected (防误切 build).
        assert_eq!(PlanExit::resolve("maybe"), "rejected");
        assert_eq!(PlanExit::resolve("2"), "rejected"); // out-of-range index
        assert_eq!(PlanExit::resolve("xyz"), "rejected");
        assert_eq!(PlanExit::resolve("确认"), "rejected"); // non-English unknown
    }

    #[tokio::test]
    async fn execute_empty_plan_path_errors() {
        let err = PlanExit
            .execute(serde_json::json!({ "plan_path": "" }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("plan_path"), "error names field: {msg}");
        assert!(msg.contains("empty"), "error says empty: {msg}");
    }

    #[tokio::test]
    async fn execute_missing_plan_path_errors() {
        let err = PlanExit.execute(serde_json::json!({})).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("plan_path") || msg.contains("invalid args"),
            "error names field or args: {msg}"
        );
    }

    #[test]
    fn name_and_read_only() {
        assert_eq!(PlanExit.name(), "plan_exit");
        assert!(PlanExit.read_only(), "plan_exit is read-only");
    }

    #[test]
    fn schema_has_required_plan_path() {
        let s = PlanExit.schema();
        let props = s.get("properties").and_then(|v| v.as_object()).unwrap();
        assert!(props.contains_key("plan_path"), "schema has plan_path: {s}");
        let req = s.get("required").and_then(|v| v.as_array()).unwrap();
        assert!(
            req.iter().any(|v| v.as_str() == Some("plan_path")),
            "required has plan_path: {s}"
        );
    }
}
