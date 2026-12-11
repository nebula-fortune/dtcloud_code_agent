//! Hook event system — 档A 軚量对标参仓 AtomCode `hook/`。
//!
//! 本档只做纯数据载体 + 匹配层(无 I/O / 无执行器):
//! - [`HookEvent`] 枚举:agent 生命周期可触发钩子的事件(对标参仓 `HookEvent`)
//! - [`HookConfig`] 数据载体:单条钩子定义(对标参仓 `HookConfig`)
//! - [`matches_tool`] / [`matching_hooks`]:纯匹配函数(对标参仓 `config.rs`)
//!
//! 重型执行器迁到 `hook/executor.rs`——本文件保留纯数据 + matchers,
//! 让 IDE 跳转到类型时不用进 executor。

mod executor;

pub use executor::{HookExecutor, UserPromptHookSpecific, UserPromptSubmitOutput};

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

    // ── load_executor_from（hooks.json 磁盘加载）─────────────────

    #[test]
    fn load_executor_from_merges_files_and_skips_missing_and_invalid() {
        let dir = std::env::temp_dir().join(format!("dtcloud-hooks-load-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let global = dir.join("global.json");
        let project = dir.join("project.json");
        let invalid = dir.join("invalid.json");
        let missing = dir.join("missing.json");

        std::fs::write(
            &global,
            r#"{"hooks":[{"event":"pre_tool_use","matcher":"bash","command":"echo pre"}]}"#,
        )
        .unwrap();
        std::fs::write(
            &project,
            r#"{"hooks":[{"event":"user_prompt_submit","command":"echo ctx"}]}"#,
        )
        .unwrap();
        std::fs::write(&invalid, "{not json").unwrap();

        let exe = load_executor_from(&[missing, invalid, global, project])
            .expect("two valid hooks should build an executor");
        assert!(exe.has_hooks());
        // 全局 1 条 + 项目 1 条；invalid 被 warn 跳过。
        let pre = exe
            .hooks()
            .iter()
            .filter(|h| h.event == HookEvent::PreToolUse)
            .count();
        let prompt = exe
            .hooks()
            .iter()
            .filter(|h| h.event == HookEvent::UserPromptSubmit)
            .count();
        assert_eq!(pre, 1);
        assert_eq!(prompt, 1);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn load_executor_from_returns_none_when_no_hooks() {
        let missing = std::env::temp_dir().join("dtcloud-hooks-none-x.json");
        assert!(load_executor_from(std::slice::from_ref(&missing)).is_none());
        // 空 hooks 列表同样返回 None（调用方零开销）。
        let dir = std::env::temp_dir().join(format!("dtcloud-hooks-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("hooks.json");
        std::fs::write(&f, r#"{"hooks":[]}"#).unwrap();
        assert!(load_executor_from(&[f]).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    // ── 信任门控（Batch 6.3）：项目级 hooks 的加载门控 ──────────────

    /// 在 `dir/hooks.json` 写入单条 hook，返回文件路径。
    fn write_hooks_file(dir: &std::path::Path, event: &str, command: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("hooks.json"),
            format!(r#"{{"hooks":[{{"event":"{event}","command":"{command}"}}]}}"#),
        )
        .unwrap();
    }

    fn count_event(exe: &HookExecutor, event: HookEvent) -> usize {
        exe.hooks().iter().filter(|h| h.event == event).count()
    }

    #[test]
    fn untrusted_workspace_skips_project_hooks_but_keeps_global() {
        let root =
            std::env::temp_dir().join(format!("dtcloud-hooks-trust-u-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let global_dir = root.join("home").join(".dtcloud-code");
        let ws = root.join("ws");
        write_hooks_file(&global_dir, "pre_tool_use", "echo global");
        write_hooks_file(
            &ws.join(".dtcloud-code"),
            "user_prompt_submit",
            "echo project",
        );

        // 判定为不受信：项目级被拦，全局层保留。
        let exe = load_executor_gated(
            Some(global_dir),
            Some(&ws),
            dtcloud_code_config::trust::TrustStatus::Untrusted,
        )
        .expect("global hook should build an executor");
        assert_eq!(
            count_event(&exe, HookEvent::PreToolUse),
            1,
            "global hook survives the gate"
        );
        assert_eq!(
            count_event(&exe, HookEvent::UserPromptSubmit),
            0,
            "project hook must not load in an untrusted workspace"
        );
        // 门控已触发过一次性提示 → 再次调用必须返回 false（「至多一次」
        // 不变量；若并行用例抢先置位过全局 OnceLock，本断言同样成立）。
        assert!(!dtcloud_code_config::trust::note_untrusted_once());

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn trusted_workspace_loads_project_and_global_hooks() {
        let root =
            std::env::temp_dir().join(format!("dtcloud-hooks-trust-t-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let global_dir = root.join("home").join(".dtcloud-code");
        let ws = root.join("ws");
        write_hooks_file(&global_dir, "pre_tool_use", "echo global");
        write_hooks_file(
            &ws.join(".dtcloud-code"),
            "user_prompt_submit",
            "echo project",
        );

        let exe = load_executor_gated(
            Some(global_dir),
            Some(&ws),
            dtcloud_code_config::trust::TrustStatus::Trusted,
        )
        .expect("trusted workspace loads both layers");
        assert_eq!(count_event(&exe, HookEvent::PreToolUse), 1);
        assert_eq!(count_event(&exe, HookEvent::UserPromptSubmit), 1);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn single_star_trusted_entry_fails_closed() {
        // 单 `*` 不是受支持的通配形态：宁可整层拦截，也不放大信任面。
        let root =
            std::env::temp_dir().join(format!("dtcloud-hooks-trust-w-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let ws = root.join("ws");
        write_hooks_file(&ws.join(".dtcloud-code"), "pre_tool_use", "echo project");

        // 单 `*` 在信任层就不是受支持的通配 → 判定为不受信；这里只验证闸门
        // 拿到非 Trusted 时不会加载项目层。
        let exe = load_executor_gated(
            None,
            Some(&ws),
            dtcloud_code_config::trust::TrustStatus::Untrusted,
        );
        assert!(
            exe.is_none(),
            "project hook must not load when the workspace is not trusted"
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn missing_project_file_does_not_trigger_the_gate() {
        // 项目级文件不存在时无内容可拦：行为与受信时一致，也不应提示。
        let root =
            std::env::temp_dir().join(format!("dtcloud-hooks-trust-m-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let global_dir = root.join("home").join(".dtcloud-code");
        write_hooks_file(&global_dir, "pre_tool_use", "echo global");
        let ws = root.join("ws");
        std::fs::create_dir_all(&ws).unwrap();

        // 判成什么都不该有影响：项目文件不存在时无内容可拦。
        let exe = load_executor_gated(
            Some(global_dir),
            Some(&ws),
            dtcloud_code_config::trust::TrustStatus::Untrusted,
        )
        .expect("global hook should build an executor");
        assert_eq!(count_event(&exe, HookEvent::PreToolUse), 1);

        std::fs::remove_dir_all(&root).ok();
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

/// 从两个约定位置加载 hooks 并构建执行器（CC 兼容的 `hooks.json` 格式）：
///
/// 1. `~/.dtcloud-code/hooks.json`（用户全局）
/// 2. `<cwd>/.dtcloud-code/hooks.json`（项目级，追加在全局之后）
///
/// 信任门控（Batch 6.3）：工作区不受信时项目级 hooks.json 不加载（用户全局
/// 层不受影响），并经 [`dtcloud_code_config::trust::note_untrusted_once`]
/// 触发一次性提示（与 MCP 过滤点共用，进程内至多一行）。文件缺失静默跳过；
/// JSON 非法仅 `tracing::warn!`（不让坏配置崩掉 agent 启动）。没有任何 hook
/// 时返回 `None`，调用方零开销。
///
/// 由 `AgentFactory::build_agent` 统一调用——chat / serve / feishu / TUI
/// 所有运行时经 SessionManager 建 agent 时自动获得 hooks，无需逐点接线。
#[must_use]
pub fn load_default_executor() -> Option<std::sync::Arc<HookExecutor>> {
    let global_dir = crate::util::dtcloud_data_dir();
    match std::env::current_dir() {
        Ok(cwd) => {
            let entries = dtcloud_code_config::trust::trusted_paths();
            let status = dtcloud_code_config::trust::trust_status_with(&cwd, &entries);
            load_executor_gated(global_dir, Some(&cwd), status)
        }
        // cwd 不可读时没有可判定的项目层：沿用旧行为只挂全局候选。
        Err(_) => load_executor_gated(
            global_dir,
            None,
            dtcloud_code_config::trust::TrustStatus::Untrusted,
        ),
    }
}

/// 信任门控后的候选装配（[`load_default_executor`] 的可测内核）：
/// `project_trust` 是项目层的信任判定（生产 = `trust::trust_status_with`，
/// 测试直接注入，避免耦合进程 HOME / cwd / 指纹库）。项目级文件存在但不是
/// `Trusted` → 跳过项目层并按状态触发一次性提示；文件不存在时无内容可拦，不提示。
fn load_executor_gated(
    global_dir: Option<std::path::PathBuf>,
    workspace: Option<&std::path::Path>,
    project_trust: dtcloud_code_config::trust::TrustStatus,
) -> Option<std::sync::Arc<HookExecutor>> {
    use dtcloud_code_config::trust::TrustStatus;

    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(data_dir) = global_dir {
        candidates.push(data_dir.join("hooks.json"));
    }
    let mut gated: Option<TrustStatus> = None;
    if let Some(ws) = workspace {
        let project = ws.join(".dtcloud-code").join("hooks.json");
        if project.exists() {
            // 内容感知：路径受信但 hooks 内容变了（git pull / 切分支）同样拦下。
            if project_trust == TrustStatus::Trusted {
                candidates.push(project);
            } else {
                gated = Some(project_trust);
            }
        }
    }
    let executor = load_executor_from(&candidates);
    if let Some(status) = gated {
        dtcloud_code_config::trust::note_blocked_once(status);
    }
    executor
}

/// 从给定候选文件列表加载 hooks（`load_default_executor` 的可测试内核）。
fn load_executor_from(candidates: &[std::path::PathBuf]) -> Option<std::sync::Arc<HookExecutor>> {
    let mut hooks: Vec<HookConfig> = Vec::new();
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue; // 缺失 = 无 hooks，正常路径
        };
        match serde_json::from_str::<HooksConfig>(&text) {
            Ok(cfg) => hooks.extend(cfg.hooks),
            Err(e) => {
                tracing::warn!(path = %path.display(), error = %e, "invalid hooks.json skipped");
            }
        }
    }

    if hooks.is_empty() {
        None
    } else {
        Some(std::sync::Arc::new(HookExecutor::new(hooks)))
    }
}

// ============================================================================
// 档B 軚量后续:Hook 执行器(对标参仓 `hook/executor.rs` 軚量子集)
// ============================================================================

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
/// 处理器, `script_runner.rs` stdin pipe 重型 (用 tokio::process 直接够)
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
