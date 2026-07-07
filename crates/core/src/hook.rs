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
    pub fn from_str(name: &str) -> Option<Self> {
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
            HookEvent::from_str("pre_tool_use"),
            Some(HookEvent::PreToolUse)
        );
        assert_eq!(
            HookEvent::from_str("  Pre_Tool_Use  "),
            Some(HookEvent::PreToolUse)
        );
        assert_eq!(
            HookEvent::from_str("post-tool-use"),
            Some(HookEvent::PostToolUse)
        );
        assert_eq!(
            HookEvent::from_str("USERPROMPTSUBMIT"),
            Some(HookEvent::UserPromptSubmit)
        );
    }

    #[test]
    fn event_from_str_unknown_returns_none() {
        assert!(HookEvent::from_str("unknown").is_none());
        assert!(HookEvent::from_str("").is_none());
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
