//! Hook executor: orchestrates running `HookConfig` rules against tool calls
//! and user prompts.
//!
//! Extracted from `hook.rs` (the round-3 split) so the data types
//! (`HookEvent`, `HookConfig`, `HooksConfig`, `HookContext`, the result
//! enums) stay grouped in one file, while the runtime that *uses* them
//! lives here. Both files belong to the same `hook` module tree, so
//! `pub(crate)` items cross over freely without visibility tweaks.

use super::{
    matching_hooks, HookConfig, HookContext, HookEvent, PreHookResult, UserPromptHookResult,
};
use serde::Deserialize;
use std::time::Duration;

/// `built_in.rs` 565 行内置 hook 库。那些是重型后续档。
pub struct HookExecutor {
    hooks: Vec<HookConfig>,
}
impl HookExecutor {
    /// Create an executor with the given hook configurations.
    #[must_use]
    pub fn new(hooks: Vec<HookConfig>) -> Self {
        Self { hooks }
    }

    /// Create an executor with no hooks (a no-op executor).
    #[must_use]
    pub fn empty() -> Self {
        Self { hooks: vec![] }
    }

    /// Whether any hooks are configured.
    #[must_use]
    pub fn has_hooks(&self) -> bool {
        !self.hooks.is_empty()
    }

    /// The configured hooks (read-only; used by the config-loader tests).
    #[must_use]
    pub fn hooks(&self) -> &[HookConfig] {
        &self.hooks
    }

    /// Run all matching `PreToolUse` hooks and return the aggregate result.
    ///
    /// If any hook returns `Block`, the overall result is `Block` (first wins).
    /// If any hook returns `Modify`, the last `Modify` wins.
    /// If a hook times out, crashes, or produces non-JSON output, it degrades
    /// to `Allow` (the tool call is not disrupted).
    pub async fn run_pre_tool_use(&self, tool_name: &str, ctx: &HookContext) -> PreHookResult {
        let matched = matching_hooks(&self.hooks, HookEvent::PreToolUse, Some(tool_name));
        if matched.is_empty() {
            return PreHookResult::Allow;
        }
        let mut result = PreHookResult::Allow;
        for hook in matched {
            if let Ok(stdout) = self.execute_hook(hook, ctx).await {
                if let Ok(parsed) = serde_json::from_str::<PreHookResult>(&stdout) {
                    if let PreHookResult::Block { .. } = &parsed {
                        return parsed;
                    }
                    if let PreHookResult::Modify { .. } = &parsed {
                        result = parsed;
                    }
                    // Allow → keep current result
                }
                // Non-JSON output degrades to Allow.
            }
            // Timeout or crash degrades to Allow.
        }
        result
    }

    /// Run all matching `PostToolUse` hooks (fire-and-forget).
    /// Errors are silently swallowed — post-hooks are advisory.
    pub async fn run_post_tool_use(&self, tool_name: &str, ctx: &HookContext) {
        let matched = matching_hooks(&self.hooks, HookEvent::PostToolUse, Some(tool_name));
        for hook in matched {
            let _ = self.execute_hook(hook, ctx).await;
        }
    }

    /// Run all `UserPromptSubmit` hooks in registration order. Aggregates:
    /// - Any hook returning `decision: "block"` (or exit non-zero) → Block
    /// - Hooks emitting `additionalContext` → concatenated into Inject
    /// - Otherwise → Continue
    pub async fn run_user_prompt_submit(&self, ctx: &HookContext) -> UserPromptHookResult {
        let matched = matching_hooks(&self.hooks, HookEvent::UserPromptSubmit, None);
        if matched.is_empty() {
            return UserPromptHookResult::Continue;
        }
        let mut injected = String::new();
        for hook in matched {
            match self.execute_hook(hook, ctx).await {
                Ok(stdout) => {
                    // Try JSON parse for CC-compatible decision/additionalContext.
                    if let Ok(output) = serde_json::from_str::<UserPromptSubmitOutput>(&stdout) {
                        if output.decision.as_deref() == Some("block") {
                            return UserPromptHookResult::Block(
                                output.reason.unwrap_or_else(|| "hook blocked".to_string()),
                            );
                        }
                        if let Some(ctx_text) = output.additional_context() {
                            if !injected.is_empty() {
                                injected.push_str("\n\n");
                            }
                            injected.push_str(&ctx_text);
                        }
                    } else {
                        // Plain text stdout → additional context (lenient).
                        if !stdout.trim().is_empty() {
                            if !injected.is_empty() {
                                injected.push_str("\n\n");
                            }
                            injected.push_str(stdout.trim());
                        }
                    }
                }
                // Non-zero exit (without stdout) → block per CC contract.
                Err(reason) if reason.contains("exit code") => {
                    return UserPromptHookResult::Block(format!("hook exited non-zero: {reason}"));
                }
                // Timeout/crash → Warning (non-fatal).
                Err(_) => {}
            }
        }
        if injected.is_empty() {
            UserPromptHookResult::Continue
        } else {
            UserPromptHookResult::Inject(injected)
        }
    }

    /// Execute a single hook command: spawn `sh -c <command>`, pipe ctx JSON
    /// to stdin, wait up to `timeout_ms`, return stdout. Mirrors参仓
    /// `execute_hook` shape but without stdin pipe complexity (tokio::process
    /// directly).
    async fn execute_hook(&self, hook: &HookConfig, ctx: &HookContext) -> Result<String, String> {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(&hook.command);
        cmd.env("DTCLOUD_CODE_HOOK_EVENT", ctx.event.clone());
        if let Some(ref tool) = ctx.tool_name {
            cmd.env("DTCLOUD_CODE_HOOK_TOOL", tool.clone());
        }
        cmd.env("DTCLOUD_CODE_SESSION_ID", ctx.session_id.clone());
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
        // On timeout the wait_with_output future (which owns the child) is
        // dropped; kill_on_drop ensures the process is actually SIGKILL'd.
        cmd.kill_on_drop(true);

        let mut child = cmd.spawn().map_err(|e| format!("spawn failed: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("stdin pipe failed")?;
        let payload =
            serde_json::to_string(ctx).map_err(|e| format!("ctx serialize failed: {e}"))?;

        // Leave stdout/stderr attached to the child so wait_with_output can
        // drain BOTH pipes concurrently to EOF before reaping. The previous
        // flow (wait() first, then read stdout; stderr never read) deadlocks
        // once a hook writes more than the OS pipe buffer (~64KB): the child
        // blocks in write() while we block in wait(), forcing a spurious
        // timeout that kills an otherwise-healthy hook.
        //
        // The stdin write task is awaited via a oneshot so the EOF arrives
        // BEFORE wait_with_output starts reaping. Detached tokio::spawn
        // racing wait_with_output could close the pipe before the payload
        // was actually written — the hook would see EOF and exit without
        // reading its input, silently dropping the JSON context.
        let (write_done_tx, write_done_rx) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let _ = tokio::io::AsyncWriteExt::write_all(&mut stdin, payload.as_bytes()).await;
            let _ = tokio::io::AsyncWriteExt::flush(&mut stdin).await;
            // Drop stdin to send EOF so the hook can flush.
            drop(stdin);
            let _ = write_done_tx.send(());
        });
        // Best-effort wait for the write+EOF to land before we start reaping.
        // We don't error if the writer panicked — the read side will surface
        // any real issue. This avoids the race where wait_with_output starts
        // before the child's stdin has been closed.
        let _ = write_done_rx.await;

        let timeout = Duration::from_millis(hook.timeout_ms);
        match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Ok(Ok(output)) => {
                // Surface stderr for diagnostics (advisory, non-fatal).
                if !output.stderr.is_empty() {
                    tracing::debug!(
                        target: "dtcloud_code_core::hook",
                        stderr = %String::from_utf8_lossy(&output.stderr),
                        "hook emitted stderr",
                    );
                }
                if output.status.success() {
                    Ok(String::from_utf8_lossy(&output.stdout).to_string())
                } else {
                    let code = output.status.code().unwrap_or(-1);
                    Err(format!("hook exit code {code}"))
                }
            }
            Ok(Err(e)) => Err(format!("wait failed: {e}")),
            Err(_) => {
                // Timeout: the dropped wait_with_output future dropped the
                // child, and kill_on_drop already reaped it.
                Err("hook timeout".to_string())
            }
        }
    }
}

/// Internal: parsed shape of a `UserPromptSubmit` hook's stdout (CC spec).
/// Only deserializes fields we act on; CC adds more keys and we ignore them.
#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct UserPromptSubmitOutput {
    /// Top-level decision. `"block"` blocks the prompt; absent / other
    /// values are treated as continue.
    decision: Option<String>,
    /// Reason shown to the user when `decision == "block"`.
    reason: Option<String>,
    /// Newer CC layout: hook-specific output bag.
    #[serde(rename = "hookSpecificOutput")]
    hook_specific_output: Option<UserPromptHookSpecific>,
    /// Legacy CC layout: top-level `additionalContext`. Without this field
    /// serde would silently drop the key and the hook's context was lost.
    #[serde(rename = "additionalContext")]
    additional_context: Option<String>,
}

impl UserPromptSubmitOutput {
    /// Extract additional context from either the newer `hookSpecificOutput.additionalContext`
    /// or the legacy top-level `additionalContext` key.
    fn additional_context(&self) -> Option<String> {
        if let Some(ref specific) = self.hook_specific_output {
            if specific.additional_context.is_some() {
                return specific.additional_context.clone();
            }
        }
        // Fall back to the legacy top-level key when the new layout is
        // absent or carries no additionalContext of its own.
        self.additional_context.clone()
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct UserPromptHookSpecific {
    /// Plain text appended to the user prompt as additional context.
    #[serde(rename = "additionalContext")]
    additional_context: Option<String>,
}


#[cfg(test)]
mod tests {
    use super::UserPromptSubmitOutput;

    #[test]
    fn additional_context_new_layout() {
        let out: UserPromptSubmitOutput = serde_json::from_str(
            r#"{"hookSpecificOutput": {"additionalContext": "new ctx"}}"#,
        )
        .unwrap();
        assert_eq!(out.additional_context().as_deref(), Some("new ctx"));
    }

    #[test]
    fn additional_context_legacy_top_level() {
        let out: UserPromptSubmitOutput =
            serde_json::from_str(r#"{"additionalContext": "legacy ctx"}"#).unwrap();
        assert_eq!(out.additional_context().as_deref(), Some("legacy ctx"));
    }

    #[test]
    fn additional_context_falls_back_when_specific_empty() {
        // New layout present but without additionalContext → legacy key wins.
        let out: UserPromptSubmitOutput = serde_json::from_str(
            r#"{"hookSpecificOutput": {}, "additionalContext": "legacy ctx"}"#,
        )
        .unwrap();
        assert_eq!(out.additional_context().as_deref(), Some("legacy ctx"));
    }

    #[test]
    fn additional_context_new_layout_takes_precedence() {
        let out: UserPromptSubmitOutput = serde_json::from_str(
            r#"{"hookSpecificOutput": {"additionalContext": "new ctx"}, "additionalContext": "legacy ctx"}"#,
        )
        .unwrap();
        assert_eq!(out.additional_context().as_deref(), Some("new ctx"));
    }

    #[test]
    fn additional_context_absent() {
        let out: UserPromptSubmitOutput = serde_json::from_str(r#"{"decision": "block"}"#).unwrap();
        assert_eq!(out.additional_context(), None);
    }
}
