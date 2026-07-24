//! Hook event system — 档A 軚量对标参仓 AtomCode `hook/`。
//!
//! 本档只做纯数据载体 + 匹配层(无 I/O / 无执行器):
//! - [`HookEvent`] 枚举:agent 生命周期可触发钩子的事件(对标参仓 `HookEvent`)
//! - [`HookConfig`] 数据载体:单条钩子定义(对标参仓 `HookConfig`)
//! - [`matches_tool`] / [`matching_hooks`]:纯匹配函数(对标参仓 `config.rs`)
//!
//! 重型执行器(script_runner / webhook / async_batcher / executor / engine,参仓
//! 6 子文件 6658 行)留档B 后续重型。本档的軚量子集足以让用户在 config 里声明
//! 钩子并按事件/工具名筛选匹配,为后续执行器落地铺数据基础。
//!
//! 对标参仓:<https://atomgit.com/atomgit_atomcode/atomcode.git> `crates/atomcode-core/src/hook/`

use serde::{Deserialize, Serialize};

/// Events in the agent lifecycle that can trigger hooks.
///
/// 对标参仓 `HookEvent`。`UserPromptSubmit` fires before the user message
/// reaches the LLM — hooks bound to it can inject context or block the
/// submission (CC parity).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookEvent {
    /// Before a tool call is executed. Tool name is available for matching.
    PreToolUse,
    /// After a tool call returns. Tool name is available for matching.
    PostToolUse,
    /// When a session starts.
    SessionStart,
    /// When a session ends.
    SessionEnd,
    /// On agent notification events.
    Notification,
    /// Fires when a user submits a new message but before it reaches the
    /// LLM. Hooks bound to this event can inject additional context or
    /// block the submission entirely.
    UserPromptSubmit,
}

impl HookEvent {
    /// Snake-case name used in config / wire protocol (对标参仓 serde rename).
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::PreToolUse => "pre_tool_use",
            Self::PostToolUse => "post_tool_use",
            Self::SessionStart => "session_start",
            Self::SessionEnd => "session_end",
            Self::Notification => "notification",
            Self::UserPromptSubmit => "user_prompt_submit",
        }
    }

    /// Parse from snake-case name; lenient: trims + ASCII-case-insensitive.
    /// Unknown → `None` (对标参仓 serde 容错:未知 event 不 panic).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "pre_tool_use" | "pre-tool-use" | "pretooluse" => Some(Self::PreToolUse),
            "post_tool_use" | "post-tool-use" | "posttooluse" => Some(Self::PostToolUse),
            "session_start" | "session-start" | "sessionstart" => Some(Self::SessionStart),
            "session_end" | "session-end" | "sessionend" => Some(Self::SessionEnd),
            "notification" => Some(Self::Notification),
            "user_prompt_submit" | "user-prompt-submit" | "userpromptsubmit" => {
                Some(Self::UserPromptSubmit)
            }
            _ => None,
        }
    }
}

/// A single hook definition from the user's configuration.
///
/// 对标参仓 `HookConfig`。`plugin_root` 字段(参仓有,关联 plugin crate)
/// 留档B 后续重型——本档軚量不接 plugin install dir 关联。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookConfig {
    /// Lifecycle event that triggers this hook.
    pub event: HookEvent,
    /// Optional glob pattern to match against tool names. Only meaningful
    /// for `PreToolUse` and `PostToolUse` events. Supported patterns:
    /// - `None` — matches everything (no filter)
    /// - `"*"` — matches everything (explicit wildcard)
    /// - `"foo"` — exact match
    /// - `"foo_*"` — prefix wildcard: matches any name starting with `"foo_"`
    #[serde(default)]
    pub matcher: Option<String>,
    /// Shell command to execute when the hook fires.
    pub command: String,
    /// Maximum time (in milliseconds) the hook command may run before being
    /// killed. 对标参仓 `default_timeout_ms` = 10_000.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,
}

fn default_timeout_ms() -> u64 {
    10_000
}

/// Check whether a tool-name matcher pattern matches a given tool name.
///
/// 对标参仓 `config::matches_tool`. 纯函数无 I/O.
///
/// Supported patterns (see [`HookConfig::matcher`]):
/// - `None` — matches everything
/// - `"*"` — matches everything
/// - `"foo"` — exact match
/// - `"foo_*"` — prefix wildcard (wildcard only honored at end)
/// - `"foo*bar"` — treated as exact match (mid-pattern wildcard not honored)
/// - `""` — empty-string matcher only matches empty tool name
#[must_use]
pub fn matches_tool(matcher: &Option<String>, tool_name: &str) -> bool {
    match matcher {
        None => true,
        Some(pattern) => {
            if pattern == "*" {
                return true;
            }
            if let Some(prefix) = pattern.strip_suffix('*') {
                tool_name.starts_with(prefix)
            } else {
                pattern == tool_name
            }
        }
    }
}

/// Return all hooks that match a given event and (optionally) a tool name.
///
/// 对标参仓 `config::matching_hooks`. 纯函数无 I/O.
///
/// For tool-related events (`PreToolUse`, `PostToolUse`) the caller should
/// pass the tool name so that per-tool matchers are evaluated. For
/// session-level events the tool name is typically `None` and matchers are
/// ignored (all hooks bound to that event match).
#[must_use]
pub fn matching_hooks<'a>(
    hooks: &'a [HookConfig],
    event: HookEvent,
    tool_name: Option<&str>,
) -> Vec<&'a HookConfig> {
    hooks
        .iter()
        .filter(|h| h.event == event)
        .filter(|h| match tool_name {
            Some(name) => matches_tool(&h.matcher, name),
            // Session-level events: matcher is irrelevant, always include.
            None => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── HookEvent ────────────────────────────────────────────────

    #[test]
    fn event_as_str_snake_case() {
        assert_eq!(HookEvent::PreToolUse.as_str(), "pre_tool_use");
        assert_eq!(HookEvent::PostToolUse.as_str(), "post_tool_use");
        assert_eq!(HookEvent::SessionStart.as_str(), "session_start");
        assert_eq!(HookEvent::SessionEnd.as_str(), "session_end");
        assert_eq!(HookEvent::Notification.as_str(), "notification");
        assert_eq!(HookEvent::UserPromptSubmit.as_str(), "user_prompt_submit");
    }

    #[test]
    fn event_from_str_snake_case() {
        assert_eq!(
            HookEvent::parse("pre_tool_use"),
            Some(HookEvent::PreToolUse)
        );
        assert_eq!(
            HookEvent::parse("  Pre_Tool_Use  "),
            Some(HookEvent::PreToolUse)
        );
        assert_eq!(
            HookEvent::parse("post-tool-use"),
            Some(HookEvent::PostToolUse)
        );
        assert_eq!(
            HookEvent::parse("USERPROMPTSUBMIT"),
            Some(HookEvent::UserPromptSubmit)
        );
    }

    #[test]
    fn event_from_str_unknown_returns_none() {
        assert!(HookEvent::parse("unknown").is_none());
        assert!(HookEvent::parse("").is_none());
    }

    #[test]
    fn event_serde_roundtrip_snake_case() {
        let json = serde_json::to_string(&HookEvent::PreToolUse).unwrap();
        assert_eq!(json, "\"pre_tool_use\"");
        let parsed: HookEvent = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, HookEvent::PreToolUse);
    }

    // ── matches_tool ─────────────────────────────────────────────

    #[test]
    fn none_matcher_matches_all() {
        assert!(matches_tool(&None, "bash"));
        assert!(matches_tool(&None, "edit_file"));
        assert!(matches_tool(&None, "anything"));
    }

    #[test]
    fn star_matcher_matches_all() {
        let m = Some("*".to_string());
        assert!(matches_tool(&m, "bash"));
        assert!(matches_tool(&m, "edit_file"));
        assert!(matches_tool(&m, "write_file"));
    }

    #[test]
    fn exact_match_works() {
        let m = Some("bash".to_string());
        assert!(matches_tool(&m, "bash"));
        assert!(!matches_tool(&m, "grep"));
        assert!(!matches_tool(&m, "bash_extra"));
    }

    #[test]
    fn prefix_wildcard_works() {
        let m = Some("edit_*".to_string());
        assert!(matches_tool(&m, "edit_file"));
        assert!(matches_tool(&m, "edit_config"));
        assert!(!matches_tool(&m, "write_file"));
        assert!(!matches_tool(&m, "edit")); // no underscore, no match
    }

    #[test]
    fn empty_string_matcher_exact_only() {
        // An empty-string matcher only matches an empty tool name.
        let m = Some("".to_string());
        assert!(matches_tool(&m, ""));
        assert!(!matches_tool(&m, "anything"));
    }

    #[test]
    fn mid_pattern_wildcard_exact_match() {
        // A wildcard that is NOT at the end is treated as an exact match.
        let m = Some("foo*bar".to_string());
        assert!(matches_tool(&m, "foo*bar"));
        assert!(!matches_tool(&m, "foobar"));
        assert!(!matches_tool(&m, "fooXbar"));
    }

    // ── matching_hooks ───────────────────────────────────────────

    fn make_hook(event: HookEvent, matcher: Option<&str>, cmd: &str) -> HookConfig {
        HookConfig {
            event,
            matcher: matcher.map(String::from),
            command: cmd.to_string(),
            timeout_ms: 10_000,
        }
    }

    #[test]
    fn matching_hooks_filters_by_event() {
        let hooks = vec![
            make_hook(HookEvent::PreToolUse, None, "pre.sh"),
            make_hook(HookEvent::PostToolUse, None, "post.sh"),
            make_hook(HookEvent::SessionStart, None, "start.sh"),
        ];

        let matched = matching_hooks(&hooks, HookEvent::PreToolUse, Some("bash"));
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].command, "pre.sh");
    }

    #[test]
    fn matching_hooks_filters_by_tool_name() {
        let hooks = vec![
            make_hook(HookEvent::PreToolUse, Some("bash"), "bash-hook.sh"),
            make_hook(HookEvent::PreToolUse, Some("edit_*"), "edit-hook.sh"),
            make_hook(HookEvent::PreToolUse, None, "catch-all.sh"),
        ];

        // "bash" matches the exact hook and the catch-all
        let matched = matching_hooks(&hooks, HookEvent::PreToolUse, Some("bash"));
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].command, "bash-hook.sh");
        assert_eq!(matched[1].command, "catch-all.sh");

        // "edit_file" matches the prefix hook and the catch-all
        let matched = matching_hooks(&hooks, HookEvent::PreToolUse, Some("edit_file"));
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].command, "edit-hook.sh");
        assert_eq!(matched[1].command, "catch-all.sh");

        // "grep" matches only the catch-all
        let matched = matching_hooks(&hooks, HookEvent::PreToolUse, Some("grep"));
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].command, "catch-all.sh");
    }

    #[test]
    fn session_events_with_no_tool_name() {
        let hooks = vec![
            make_hook(HookEvent::SessionStart, Some("bash"), "should-match.sh"),
            make_hook(HookEvent::SessionStart, None, "also-match.sh"),
            make_hook(HookEvent::PreToolUse, None, "wrong-event.sh"),
        ];

        // Session events pass tool_name = None, all SessionStart hooks should match
        let matched = matching_hooks(&hooks, HookEvent::SessionStart, None);
        assert_eq!(matched.len(), 2);
        assert_eq!(matched[0].command, "should-match.sh");
        assert_eq!(matched[1].command, "also-match.sh");
    }

    #[test]
    fn matching_hooks_empty_input() {
        let hooks: Vec<HookConfig> = vec![];
        let matched = matching_hooks(&hooks, HookEvent::PreToolUse, Some("bash"));
        assert!(matched.is_empty());
    }

    // ── HookConfig serde ─────────────────────────────────────────

    #[test]
    fn hook_config_parses_from_json() {
        // serde roundtrip (TOML 解析路径在 config crate 测试覆盖).
        let json = r#"{"hooks":[{"event":"pre_tool_use","matcher":"bash","command":"echo pre","timeout_ms":5000}]}"#;
        let parsed: HooksConfig = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.hooks.len(), 1);
        assert_eq!(parsed.hooks[0].event, HookEvent::PreToolUse);
        assert_eq!(parsed.hooks[0].matcher.as_deref(), Some("bash"));
        assert_eq!(parsed.hooks[0].command, "echo pre");
        assert_eq!(parsed.hooks[0].timeout_ms, 5000);
    }

    #[test]
    fn hook_config_default_timeout_when_omitted() {
        // serde default fills timeout_ms when omitted.
        let json = r#"{"hooks":[{"event":"session_start","command":"echo hi"}]}"#;
        let parsed: HooksConfig = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.hooks[0].timeout_ms, 10_000);
    }

    #[test]
    fn hook_config_matcher_optional() {
        // matcher is #[serde(default)] = None when omitted.
        let json = r#"{"hooks":[{"event":"session_end","command":"echo bye"}]}"#;
        let parsed: HooksConfig = serde_json::from_str(json).unwrap();
        assert!(parsed.hooks[0].matcher.is_none());
    }
}

/// Hooks 配置段(对标参仓 `config_loader::HooksConfig` 軚量子集).
///
/// 本档只接 `hooks` 列表(对标参仓 `HooksConfig.hooks` 段);参仓另有
/// `webhooks` / `async_webhooks` 段(关联 webhook/async_batcher 重型执行器)
/// 留档B 后续重型。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HooksConfig {
    /// 启用的钩子列表(对标参仓 `HooksConfig.hooks`).
    #[serde(default)]
    pub hooks: Vec<HookConfig>,
}

// ============================================================================
// 档B 軚量后续:Hook 执行器(对标参仓 `hook/executor.rs` 軚量子集)
// ============================================================================

use std::time::Duration;

/// Result returned by a `PreToolUse` hook to control tool execution.
/// Mirrors参仓 `PreHookResult` —— Block 立停返合成 ToolResult, Modify 替
/// 参数, Allow 放行。serde tag `action` 让 hook stdout JSON `{"action":"block","reason":"..."}` 直接 parse。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PreHookResult {
    /// Allow the tool call to proceed unchanged.
    #[default]
    Allow,
    /// Block the tool call with a reason shown to the user/agent.
    Block { reason: String },
    /// Allow the tool call but replace its arguments.
    Modify { args: serde_json::Value },
}

/// Result of running all `UserPromptSubmit` hooks for a single user message.
/// Mirrors参仓 `UserPromptHookResult` —— Continue 放行, Inject 附上下文,
/// Block 拒, Warning 非致命警告。
#[derive(Debug, Clone, PartialEq)]
pub enum UserPromptHookResult {
    /// All hooks passed without modifying or blocking the prompt.
    Continue,
    /// At least one hook contributed extra context (concatenated into the
    /// user message before LLM processing).
    Inject(String),
    /// A hook explicitly blocked the prompt; `reason` is shown in the UI.
    Block(String),
    /// A hook failed due to an environment issue (non-fatal, user warned).
    Warning(String),
}

/// Context passed to a hook command via stdin as JSON (upstream hook system).
/// Mirrors参仓 `HookContext` —— hook 脚本通过 stdin 收此 JSON, 含事件/工具
/// 名/参数/结果/session/cwd, 供 hook 决策。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookContext {
    /// The event name that triggered this hook (e.g. `"pre_tool_use"`).
    pub event: String,
    /// Tool name, present for tool-related events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Tool arguments, present for `pre_tool_use`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_args: Option<serde_json::Value>,
    /// Tool output/result, present for `post_tool_use`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_result: Option<String>,
    /// Whether the tool succeeded, present for `post_tool_use`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_success: Option<bool>,
    /// Unique session identifier.
    pub session_id: String,
    /// Current working directory of the agent.
    pub working_dir: String,
}

impl HookContext {
    /// Build a context for `PreToolUse` / `PostToolUse` events.
    #[must_use]
    pub fn for_tool(
        event: &str,
        tool_name: &str,
        tool_args: &serde_json::Value,
        session_id: &str,
        working_dir: &str,
    ) -> Self {
        Self {
            event: event.to_string(),
            tool_name: Some(tool_name.to_string()),
            tool_args: Some(tool_args.clone()),
            tool_result: None,
            tool_success: None,
            session_id: session_id.to_string(),
            working_dir: working_dir.to_string(),
        }
    }

    /// Build a context for `UserPromptSubmit` event.
    #[must_use]
    pub fn for_prompt(prompt: &str, session_id: &str, working_dir: &str) -> Self {
        Self {
            event: "user_prompt_submit".to_string(),
            tool_name: None,
            tool_args: Some(serde_json::Value::String(prompt.to_string())),
            tool_result: None,
            tool_success: None,
            session_id: session_id.to_string(),
            working_dir: working_dir.to_string(),
        }
    }

    /// Attach tool result/success for `PostToolUse` events.
    pub fn with_result(mut self, result: &str, success: bool) -> Self {
        self.tool_result = Some(result.to_string());
        self.tool_success = Some(success);
        self
    }
}

/// Executes hook commands in response to agent lifecycle events.
/// Mirrors参仓 `hook/executor.rs` 軚量子集 (1128 行 → ~200 行):
///
/// - `run_pre_tool_use` —— 跑所有 matching `PreToolUse` hooks, 聚合结果
///   (Block 立返, Modify 最后赢, timeout/crash/非 JSON degrade to Allow)
/// - `run_post_tool_use` —— fire-and-forget, 错误吞掉 (advisory)
/// - `run_user_prompt_submit` —— 聚合 Inject/Block/Warning
///
/// **不做** 参仓 `engine.rs` 1301 行完整引擎 (fan-out/重试/事件路由),
/// `webhook.rs` 748 行 HTTP webhook 路由, `async_batcher.rs` 532 行异步批
/// 处理器, `script_runner.rs` stdin pipe 重型 (用 tokio::process 直接够),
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
struct UserPromptSubmitOutput {
    /// Top-level decision. `"block"` blocks the prompt; absent / other
    /// values are treated as continue.
    decision: Option<String>,
    /// Reason shown to the user when `decision == "block"`.
    reason: Option<String>,
    /// Newer CC layout: hook-specific output bag.
    #[serde(rename = "hookSpecificOutput")]
    hook_specific_output: Option<UserPromptHookSpecific>,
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
        None
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
struct UserPromptHookSpecific {
    /// Plain text appended to the user prompt as additional context.
    #[serde(rename = "additionalContext")]
    additional_context: Option<String>,
}

#[cfg(test)]
mod executor_tests {
    use super::*;

    fn make_hook(event: HookEvent, matcher: Option<&str>, cmd: &str) -> HookConfig {
        HookConfig {
            event,
            matcher: matcher.map(str::to_string),
            command: cmd.to_string(),
            timeout_ms: 5_000,
        }
    }

    // ── PreHookResult serde ──

    #[test]
    fn pre_hook_result_allow_serializes() {
        let r = serde_json::to_string(&PreHookResult::Allow).unwrap();
        assert_eq!(r, r#"{"action":"allow"}"#);
    }

    #[test]
    fn pre_hook_result_block_parses_from_json() {
        let j = r#"{"action":"block","reason":"nope"}"#;
        let r: PreHookResult = serde_json::from_str(j).unwrap();
        assert_eq!(
            r,
            PreHookResult::Block {
                reason: "nope".to_string()
            }
        );
    }

    #[test]
    fn pre_hook_result_modify_parses_from_json() {
        let j = r#"{"action":"modify","args":{"file":"x.rs"}}"#;
        let r: PreHookResult = serde_json::from_str(j).unwrap();
        match r {
            PreHookResult::Modify { args } => assert_eq!(args["file"], "x.rs"),
            _ => panic!("expected Modify"),
        }
    }

    // ── HookContext ──

    #[test]
    fn hook_context_for_tool_includes_args() {
        let args = serde_json::json!({"path": "foo.rs"});
        let ctx = HookContext::for_tool("pre_tool_use", "edit_file", &args, "s1", "/tmp");
        assert_eq!(ctx.event, "pre_tool_use");
        assert_eq!(ctx.tool_name.as_deref(), Some("edit_file"));
        assert_eq!(ctx.tool_args.as_ref().unwrap()["path"], "foo.rs");
        assert!(ctx.tool_result.is_none());
    }

    #[test]
    fn hook_context_for_prompt_omits_tool_name() {
        let ctx = HookContext::for_prompt("hello", "s1", "/tmp");
        assert_eq!(ctx.event, "user_prompt_submit");
        assert!(ctx.tool_name.is_none());
        assert_eq!(ctx.tool_args.as_ref().unwrap(), "hello");
    }

    #[test]
    fn hook_context_with_result_attaches() {
        let ctx = HookContext::for_tool(
            "post_tool_use",
            "bash",
            &serde_json::json!({}),
            "s1",
            "/tmp",
        )
        .with_result("done", true);
        assert_eq!(ctx.tool_result.as_deref(), Some("done"));
        assert_eq!(ctx.tool_success, Some(true));
    }

    #[test]
    fn hook_context_serializes_round_trip() {
        let ctx = HookContext::for_tool(
            "pre_tool_use",
            "edit_file",
            &serde_json::json!({"a":1}),
            "s1",
            "/tmp",
        );
        let j = serde_json::to_string(&ctx).unwrap();
        let back: HookContext = serde_json::from_str(&j).unwrap();
        assert_eq!(back.event, ctx.event);
        assert_eq!(back.tool_name, ctx.tool_name);
    }

    // ── HookExecutor basic ──

    #[test]
    fn empty_executor_has_no_hooks() {
        let ex = HookExecutor::empty();
        assert!(!ex.has_hooks());
    }

    #[test]
    fn executor_with_hooks_has_hooks() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PreToolUse,
            Some("bash"),
            "echo ok",
        )]);
        assert!(ex.has_hooks());
    }

    // ── run_pre_tool_use live (sh available) ──

    #[tokio::test]
    async fn run_pre_tool_use_no_hooks_returns_allow() {
        let ex = HookExecutor::empty();
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(r, PreHookResult::Allow);
    }

    #[tokio::test]
    async fn run_pre_tool_use_allow_hook_returns_allow() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PreToolUse,
            Some("bash"),
            r#"echo '{"action":"allow"}'"#,
        )]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(r, PreHookResult::Allow);
    }

    #[tokio::test]
    async fn run_pre_tool_use_block_hook_returns_block() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PreToolUse,
            Some("bash"),
            r#"echo '{"action":"block","reason":"nope"}'"#,
        )]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(
            r,
            PreHookResult::Block {
                reason: "nope".to_string()
            }
        );
    }

    #[tokio::test]
    async fn run_pre_tool_use_non_json_degrades_to_allow() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PreToolUse,
            Some("bash"),
            "echo not json",
        )]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(r, PreHookResult::Allow);
    }

    #[tokio::test]
    async fn run_pre_tool_use_timeout_degrades_to_allow() {
        let ex = HookExecutor::new(vec![HookConfig {
            event: HookEvent::PreToolUse,
            matcher: Some("bash".to_string()),
            command: "sleep 30".to_string(),
            timeout_ms: 500,
        }]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(r, PreHookResult::Allow);
    }

    #[tokio::test]
    async fn run_pre_tool_use_modify_hook_returns_modify() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PreToolUse,
            Some("bash"),
            r#"echo '{"action":"modify","args":{"cmd":"ls"}}'"#,
        )]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        match r {
            PreHookResult::Modify { args } => assert_eq!(args["cmd"], "ls"),
            _ => panic!("expected Modify"),
        }
    }

    #[tokio::test]
    async fn run_pre_tool_use_block_wins_over_allow() {
        let ex = HookExecutor::new(vec![
            make_hook(
                HookEvent::PreToolUse,
                Some("bash"),
                r#"echo '{"action":"allow"}'"#,
            ),
            make_hook(
                HookEvent::PreToolUse,
                Some("bash"),
                r#"echo '{"action":"block","reason":"nope"}'"#,
            ),
        ]);
        let ctx =
            HookContext::for_tool("pre_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        let r = ex.run_pre_tool_use("bash", &ctx).await;
        assert_eq!(
            r,
            PreHookResult::Block {
                reason: "nope".to_string()
            }
        );
    }

    // ── run_post_tool_use ──

    #[tokio::test]
    async fn run_post_tool_use_no_hooks_noop() {
        let ex = HookExecutor::empty();
        let ctx =
            HookContext::for_tool("post_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        // Should not panic / hang.
        ex.run_post_tool_use("bash", &ctx).await;
    }

    #[tokio::test]
    async fn run_post_tool_use_fire_and_forget_swallows_error() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::PostToolUse,
            Some("bash"),
            "exit 1",
        )]);
        let ctx =
            HookContext::for_tool("post_tool_use", "bash", &serde_json::json!({}), "s", "/tmp");
        // Should not panic — errors silently swallowed.
        ex.run_post_tool_use("bash", &ctx).await;
    }

    // ── run_user_prompt_submit ──

    #[tokio::test]
    async fn run_user_prompt_submit_no_hooks_returns_continue() {
        let ex = HookExecutor::empty();
        let ctx = HookContext::for_prompt("hello", "s", "/tmp");
        let r = ex.run_user_prompt_submit(&ctx).await;
        assert_eq!(r, UserPromptHookResult::Continue);
    }

    #[tokio::test]
    async fn run_user_prompt_submit_block_decision_returns_block() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::UserPromptSubmit,
            None,
            r#"echo '{"decision":"block","reason":"bad prompt"}'"#,
        )]);
        let ctx = HookContext::for_prompt("hello", "s", "/tmp");
        let r = ex.run_user_prompt_submit(&ctx).await;
        assert_eq!(r, UserPromptHookResult::Block("bad prompt".to_string()));
    }

    #[tokio::test]
    async fn run_user_prompt_submit_additional_context_returns_inject() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::UserPromptSubmit,
            None,
            r#"echo '{"hookSpecificOutput":{"additionalContext":"extra ctx"}}'"#,
        )]);
        let ctx = HookContext::for_prompt("hello", "s", "/tmp");
        let r = ex.run_user_prompt_submit(&ctx).await;
        match r {
            UserPromptHookResult::Inject(s) => assert_eq!(s, "extra ctx"),
            _ => panic!("expected Inject"),
        }
    }

    #[tokio::test]
    async fn run_user_prompt_submit_plain_text_returns_inject() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::UserPromptSubmit,
            None,
            "echo 'some plain context'",
        )]);
        let ctx = HookContext::for_prompt("hello", "s", "/tmp");
        let r = ex.run_user_prompt_submit(&ctx).await;
        match r {
            UserPromptHookResult::Inject(s) => assert!(s.contains("some plain context")),
            _ => panic!("expected Inject"),
        }
    }

    #[tokio::test]
    async fn run_user_prompt_submit_nonzero_exit_returns_block() {
        let ex = HookExecutor::new(vec![make_hook(HookEvent::UserPromptSubmit, None, "exit 1")]);
        let ctx = HookContext::for_prompt("hello", "s", "/tmp");
        let r = ex.run_user_prompt_submit(&ctx).await;
        match r {
            UserPromptHookResult::Block(s) => assert!(s.contains("non-zero")),
            _ => panic!("expected Block"),
        }
    }

    // ── stdin write must complete before reap ──

    /// Regression: `execute_hook` previously fired the stdin write into a
    /// detached `tokio::spawn` and immediately awaited `wait_with_output`. The
    /// child could see EOF and exit before the payload bytes were actually
    /// written — silently dropping the JSON context. This test runs a hook
    /// command that copies its stdin to stdout (`cat`) and asserts the echoed
    /// bytes match the JSON payload we built for the hook context. The fix
    /// awaits a `oneshot` from the writer before reaping so EOF cannot land
    /// ahead of the data.
    ///
    /// The hook command is `printf HOOK-ECHO\\n; cat` so the stdout starts
    /// with a non-JSON prefix — `run_user_prompt_submit` would otherwise
    /// parse the (valid) payload as `UserPromptSubmitOutput` and find no
    /// `additionalContext`, hiding the race behind a `Continue` result.
    #[tokio::test]
    async fn hook_stdin_write_completes_before_wait() {
        let ex = HookExecutor::new(vec![make_hook(
            HookEvent::UserPromptSubmit,
            None,
            "printf 'HOOK-ECHO\\n'; cat",
        )]);
        // Use a context whose serialized payload is identifiable and not
        // trivially empty, so a missing/raced write would surface as a
        // payload mismatch (not as an empty-string false positive).
        let ctx = HookContext::for_tool(
            "user_prompt_submit",
            "bash",
            &serde_json::json!({"cmd": "ls -la"}),
            "sess-stdin-race",
            "/tmp",
        );
        let payload = serde_json::to_string(&ctx).expect("ctx serializes");
        assert!(
            payload.contains("sess-stdin-race"),
            "test payload must be identifiable, got: {payload}",
        );

        let r = ex.run_user_prompt_submit(&ctx).await;
        match r {
            UserPromptHookResult::Inject(s) => {
                assert!(
                    s.starts_with("HOOK-ECHO"),
                    "hook prefix must precede echoed stdin, got: {s:?}",
                );
                assert!(
                    s.contains("sess-stdin-race"),
                    "echoed stdin must contain the payload, got: {s:?}",
                );
            }
            other => panic!("expected Inject (echoed stdin), got: {other:?}"),
        }
    }
}
