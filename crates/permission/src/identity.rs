//! Agent identity — per-agent configuration bundle (对标 OpenCode `Agent.Info`).
//!
//! 档B 重型第一档:把 agent 从「单 agent + `/mode` 热切三轴」升级为「per-agent
//! identity 绑定」——切 agent 即切整套 ruleset + system prompt + model override,
//! 而非零散切三轴。对标 OpenCode `packages/opencode/src/agent/agent.ts` 的 `Info`
//! schema (`{name, mode, permission: Ruleset, model, prompt, options, steps}`)。
//!
//! 本仓的 `AgentIdentity` 与参仓 `Info` 的对应:
//! - `name` / `description` / `mode` / `system_prompt` / `model_override` 直译
//! - `permission: Ruleset` → `preset: ModePreset`:参仓 Ruleset 是细粒度三元组表,
//!   本仓用 `permission::ModePreset` 四档预设(plan/build/auto/yolo)覆盖三轴,
//!   工程级取舍(细 Ruleset 已在 `policy::Policy` 落地,identity 层用预设足矣)
//! - `steps` → 复用 `core::AgentConfig::max_steps`(不在此重复)
//! - `options` → 留后续(per-agent tool options,本档不做)
//!
//! 5 个 native agent 预设对标参仓 6 个(build/plan/general/explore/compaction/title):
//! - `build` — 全权限 primary(参仓 build agent)
//! - `plan` — ReadOnly + plans-dir 例外 + plan_exit allow primary(参仓 plan agent)
//! - `general` — subagent,全权限(参仓 general subagent)
//! - `explore` — subagent,只读探查(参仓 explore subagent)
//! - `compaction` — primary,全 deny(参仓 compaction agent,本仓 compaction.rs 已有)
//!
//! 不做 `title` agent(参仓是给 session 起 title 的 hidden agent,本仓无此概念)。
//!
//!
//! **范围取舍**:本档只做 identity 数据载体 + native 预设库 + apply helper。
//! apply 的真工厂(sandbox/gate/network 三轴构造)在 `cli` 层因要引 `config`,
//! 此处只提供 `apply_identity` 把已构造好的三轴 + prompt + model 注入 `Agent`。
//! 不做 agent 即配置的真文件加载(参仓从 `.opencode/agent/*.md` 加载,本档代码内嵌)。
//!
//! **档B 后续档(per-agent provider 隔离)**已落:`AgentIdentity.provider` 字段
//! (对标参仓 `Info.model: {providerID}` 的 providerID 部分)指向 config 里某个
//! provider entry 名,切 identity 即按名重建真 provider 实例(切 kind=切 crate 路由,
//! 如 DeepSeek→Claude 需真换 provider-openai↔provider-claude)。`None` = 不重建,
//! 用 caller 当前 provider(对标参仓 `Info.model` optional 语义)。`model_override`
//! 仍保留作同 provider 内的轻量模型切换(不重建 provider,参仓 `modelID` 部分)。
//! 不做 agent 即配置真文件加载(参仓从 `.opencode/agent/*.md` 加载,本档代码内嵌)。

use crate::modes::{ApprovalPolicy, ModePreset, SandboxMode};

/// Agent mode — 对标 OpenCode `Info.mode: Literals(["subagent","primary","all"])`。
///
/// `Primary` agent 是顶层主代理(build/plan/compaction),`Subagent` 是被 spawn 的
/// 子代理(general/explore)。本仓当前 `subagent` 工具是通用单 agent spawn 不区分
/// role,此枚举预留给后续档B 后续档做 per-role subagent 配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentMode {
    /// 顶层主代理,跑在 chat REPL / run / serve 主循环里。
    Primary,
    /// 被 `subagent` 工具 spawn 的子代理。
    Subagent,
}

impl AgentMode {
    /// Lowercase string for display / serde,对标参仓 `"primary"|"subagent"|"all"`。
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Subagent => "subagent",
        }
    }
}

/// Per-agent identity bundle — 对标 OpenCode `Agent.Info`。纯数据,无 I/O。
///
/// 持 name + mode + description + system_prompt + model_override + preset(三轴预设)。
/// apply 时把 preset 的三轴 + prompt + model 注入 `core::Agent`。
/// `system_prompt` 为 `None` 时保留 caller 给的 prompt(对标参仓 `prompt: Schema.optional`)。
/// `model_override` 为 `None` 时用 provider 默认 model。
#[derive(Debug, Clone)]
pub struct AgentIdentity {
    /// Stable kebab-case identifier,对标参仓 `Info.name`。用户在 `/agent <name>` 输入。
    pub name: &'static str,
    /// Primary or Subagent,对标参仓 `Info.mode`。
    pub mode: AgentMode,
    /// One-line human description,shown in `/agent` help。对标参仓 `Info.description`。
    pub description: &'static str,
    /// Per-agent system prompt override。`None` = 保留 caller 给的 prompt。
    /// 对标参仓 `Info.prompt: Schema.optional(Schema.String)`。
    pub system_prompt: Option<&'static str>,
    /// Per-agent model override。`None` = provider 默认。
    /// 对标参仓 `Info.model: Schema.optional({modelID, providerID})` 的 `modelID` 部分。
    /// 轻量切换:同 provider 内改 model 字符串,不重建 provider 实例(同 base_url+api_key)。
    pub model_override: Option<&'static str>,
    /// Per-agent provider name,指向 caller 的 config 里某个 provider entry 名。
    /// `None` = 不重建 provider,用 caller 当前 provider 实例(对标参仓 optional 语义)。
    /// `Some("claude")` = 切 identity 时按名查 config provider entry 重建真 provider
    /// 实例(切 kind=切 crate 路由,如 OpenAI↔Claude 需真换 provider),真隔离能力。
    /// 对标参仓 `Info.model: Schema.optional({modelID, providerID})` 的 `providerID` 部分。
    pub provider: Option<&'static str>,
    /// Three-axis preset (sandbox + approval),对标参仓 `Info.permission: Ruleset`。
    /// 本仓用 `ModePreset` 四档覆盖,而非细 Ruleset(工程级取舍)。
    pub preset: ModePreset,
    /// Whether this is a hidden agent (不进 `/agent` 切换菜单但可被系统调)。
    /// 对标参仓 `Info.hidden: Schema.optional(Schema.Boolean)`。compaction 用。
    pub hidden: bool,
}

impl AgentIdentity {
    /// All built-in native agents,对标参仓 `const agents: Record<string, Info>`。
    /// 顺序:primary 先(build/plan/compaction),subagent 后(general/explore)。
    /// hidden 的放末尾,`/agent` 菜单过滤掉。
    #[must_use]
    pub fn natives() -> &'static [AgentIdentity] {
        &[
            // build — 全权限 primary。对标参仓 build agent。
            // defaults + question:allow + plan_enter:allow → 本仓 preset=build(WorkspaceWrite+OnRequest),
            // question:allow 对标本仓 ask_user 工具默认就 allow(不需 preset 覆盖),
            // plan_enter:allow 对标本仓 /plan exit 切回 build(已落地)。
            AgentIdentity {
                name: "build",
                mode: AgentMode::Primary,
                description: "The default agent. Executes tools based on configured permissions.",
                system_prompt: None,
                model_override: None,
                provider: None,
                preset: ModePreset {
                    name: "build",
                    sandbox: SandboxMode::WorkspaceWrite,
                    approval: ApprovalPolicy::OnRequest,
                    desc: "workspace-write + Auto Edit: edits apply, commands still ask",
                },
                hidden: false,
            },
            // plan — ReadOnly + plans-dir 例外 primary。对标参仓 plan agent。
            // edit: {"*": "deny", ".opencode/plans/*.md": "allow"} → 本仓 ReadOnly + plans-dir 例外
            // (permission/src/sandbox.rs Sandbox::check_write ReadOnly 分支已落地 plans-dir 例外)。
            // task.general: allow → general 子代理全模式放行（depth budget 控制嵌套），
            // plan mode 仍只放行 explore 用于只读探查。
            // plan_exit: allow → 本仓 plan_exit 工具(档B 軚量已落地)。
            AgentIdentity {
                name: "plan",
                mode: AgentMode::Primary,
                description:
                    "Plan mode. Read-only exploration, writes only to .dtcloud-code/plans/.",
                system_prompt: Some(crate::PLAN_PROMPT),
                model_override: None,
                provider: None,
                preset: ModePreset {
                    name: "plan",
                    sandbox: SandboxMode::ReadOnly,
                    approval: ApprovalPolicy::Untrusted,
                    desc: "read-only + ask: safe review/exploration",
                },
                hidden: false,
            },
            // general — subagent,全权限。对标参仓 general subagent。
            // 用于子代理 spawn 时的默认 identity,本档预留(cli 层 apply 时用)。
            AgentIdentity {
                name: "general",
                mode: AgentMode::Subagent,
                description: "General-purpose subagent for multi-step tasks.",
                system_prompt: None,
                model_override: None,
                provider: None,
                preset: ModePreset {
                    name: "auto",
                    sandbox: SandboxMode::WorkspaceWrite,
                    approval: ApprovalPolicy::Never,
                    desc: "workspace-write + never ask: hands-off subagent",
                },
                hidden: true,
            },
            // explore — subagent,只读探查。对标参仓 explore subagent。
            // "*": "deny" + grep/glob/list/bash/webfetch/websearch/read: "allow" →
            // 本仓 preset=plan(ReadOnly+Untrusted)。档B 軚量已放行 explore role。
            AgentIdentity {
                name: "explore",
                mode: AgentMode::Subagent,
                description: "Fast read-only subagent specialized for exploring codebases.",
                system_prompt: Some(crate::EXPLORE_PROMPT),
                model_override: None,
                provider: None,
                preset: ModePreset {
                    name: "plan",
                    sandbox: SandboxMode::ReadOnly,
                    approval: ApprovalPolicy::Untrusted,
                    desc: "read-only exploration subagent",
                },
                hidden: true,
            },
            // compaction — primary,全 deny。对标参仓 compaction agent。
            // 本仓 compaction.rs 已有,此 identity 预留(hidden 不进 /agent 菜单)。
            AgentIdentity {
                name: "compaction",
                mode: AgentMode::Primary,
                description: "Context compaction agent (system-invoked, hidden).",
                system_prompt: None,
                model_override: None,
                provider: None,
                preset: ModePreset {
                    name: "plan",
                    sandbox: SandboxMode::ReadOnly,
                    approval: ApprovalPolicy::Never,
                    desc: "read-only compaction",
                },
                hidden: true,
            },
        ]
    }

    /// Look up a native agent by name (case-insensitive). 对标参仓 `Service.get(agent)`.
    /// Returns `None` if not found. Hidden agents are findable by name (system call),
    /// just not listed in `/agent` menu (use [`Self::natives_visible`]).
    /// Lifetime: `natives()` returns `&'static [AgentIdentity]`, so `iter().find()`
    /// yields `&'static AgentIdentity` directly — no clone, no copied() needed.
    #[must_use]
    pub fn by_name(name: &str) -> Option<&'static AgentIdentity> {
        let n = name.trim().to_ascii_lowercase();
        Self::natives()
            .iter()
            .find(|a| a.name == n)
            .map(|a| a as &'static AgentIdentity)
    }

    /// Native agents visible in `/agent` menu (hidden filtered out).
    /// 对标参仓 `Service.list()` 过滤 hidden。
    #[must_use]
    pub fn natives_visible() -> &'static [AgentIdentity] {
        // Static slice of indices into natives(); we return a static filtered slice.
        // For simplicity return the whole natives() and let caller filter,
        // but provide a cleaner static visible list here.
        // NOTE: natives() order has visible first, hidden last; we slice.
        // This relies on the order in natives(): build/plan (visible) then general/explore/compaction (hidden).
        &AgentIdentity::natives()[..2] // build, plan
    }

    /// Human label like "plan (read-only + untrusted)" for status display.
    #[must_use]
    pub fn label(&self) -> String {
        format!(
            "{} ({}, {})",
            self.name,
            self.preset.sandbox.as_str(),
            self.preset.approval.as_str()
        )
    }

    /// Render the `/agent` help table. 对标参仓 `/agent` 命令无参时列 agent。
    #[must_use]
    pub fn help_text() -> String {
        let mut s = String::from("Available agents (name → mode + sandbox + approval):\n");
        for a in Self::natives_visible() {
            s.push_str("  /agent ");
            s.push_str(a.name);
            s.push_str("  →  ");
            s.push_str(a.mode.as_str());
            s.push_str(" + ");
            s.push_str(a.preset.sandbox.as_str());
            s.push_str(" + ");
            s.push_str(a.preset.approval.as_str());
            s.push_str("   ");
            s.push_str(a.description);
            s.push('\n');
        }
        s.push_str("\nSwitch with: /agent <name>   (example: /agent plan)");
        s
    }
}

/// Parse the argument portion of `/agent <args>` (everything after the `/agent` token).
/// Returns:
/// - `Ok(Some(identity))` — apply this identity (name matched a native agent)
/// - `Ok(None)` — no argument; caller should print `help_text()`
/// - `Err(msg)` — unknown agent name; caller should print error + help_text()
///
/// 对标参仓 OpenCode `agent/agent.ts` `Service.get(agent)` 查 native agents by name。
/// Case-insensitive, accepts leading/trailing whitespace。
pub fn parse_agent_command(
    args: &str,
) -> std::result::Result<Option<&'static AgentIdentity>, String> {
    let trimmed = args.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match AgentIdentity::by_name(trimmed) {
        Some(ident) => {
            if ident.hidden {
                // Hidden agents can't be switched to via /agent (system-invoked only).
                return Err(format!(
                    "agent '{}' is system-only (hidden), not switchable",
                    ident.name
                ));
            }
            Ok(Some(ident))
        }
        None => Err(format!(
            "unknown agent '{}': available agents are build, plan",
            trimmed
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natives_has_build_and_plan_primary() {
        let natives = AgentIdentity::natives();
        let build = natives
            .iter()
            .find(|a| a.name == "build")
            .expect("build agent exists");
        let plan = natives
            .iter()
            .find(|a| a.name == "plan")
            .expect("plan agent exists");
        assert_eq!(build.mode, AgentMode::Primary, "build is primary");
        assert_eq!(plan.mode, AgentMode::Primary, "plan is primary");
        assert_eq!(
            build.preset.sandbox,
            SandboxMode::WorkspaceWrite,
            "build = workspace-write"
        );
        assert_eq!(
            plan.preset.sandbox,
            SandboxMode::ReadOnly,
            "plan = read-only"
        );
    }

    #[test]
    fn natives_has_general_and_explore_subagent() {
        let natives = AgentIdentity::natives();
        let general = natives
            .iter()
            .find(|a| a.name == "general")
            .expect("general exists");
        let explore = natives
            .iter()
            .find(|a| a.name == "explore")
            .expect("explore exists");
        assert_eq!(general.mode, AgentMode::Subagent, "general is subagent");
        assert_eq!(explore.mode, AgentMode::Subagent, "explore is subagent");
        assert!(explore.system_prompt.is_some(), "explore has prompt");
    }

    #[test]
    fn natives_has_compaction_hidden() {
        let compaction = AgentIdentity::natives()
            .iter()
            .find(|a| a.name == "compaction")
            .expect("compaction exists");
        assert!(compaction.hidden, "compaction is hidden");
    }

    #[test]
    fn natives_visible_excludes_hidden() {
        let visible = AgentIdentity::natives_visible();
        assert_eq!(visible.len(), 2, "only build + plan visible");
        assert!(visible.iter().all(|a| !a.hidden), "no hidden in visible");
        assert!(visible.iter().any(|a| a.name == "build"));
        assert!(visible.iter().any(|a| a.name == "plan"));
    }

    #[test]
    fn by_name_case_insensitive() {
        assert!(AgentIdentity::by_name("plan").is_some(), "lowercase");
        assert!(AgentIdentity::by_name("PLAN").is_some(), "uppercase");
        assert!(AgentIdentity::by_name("  plan  ").is_some(), "trimmed");
        assert!(
            AgentIdentity::by_name("nonexistent").is_none(),
            "unknown → None"
        );
        // hidden but findable by name (system call)
        assert!(
            AgentIdentity::by_name("compaction").is_some(),
            "hidden findable by name"
        );
    }

    #[test]
    fn label_format() {
        let plan = AgentIdentity::by_name("plan").unwrap();
        let lbl = plan.label();
        assert!(lbl.contains("plan"), "label has name: {lbl}");
        assert!(lbl.contains("read-only"), "label has sandbox: {lbl}");
    }

    #[test]
    fn help_text_lists_visible_agents() {
        let h = AgentIdentity::help_text();
        assert!(h.contains("build"), "help has build: {h}");
        assert!(h.contains("plan"), "help has plan: {h}");
        assert!(!h.contains("compaction"), "help excludes hidden: {h}");
        assert!(h.contains("/agent"), "help hints usage: {h}");
    }

    #[test]
    fn parse_empty_returns_none() {
        assert!(parse_agent_command("").unwrap().is_none(), "empty → None");
        assert!(
            parse_agent_command("   ").unwrap().is_none(),
            "whitespace → None"
        );
    }

    #[test]
    fn parse_known_returns_identity() {
        let ident = parse_agent_command("plan").unwrap().unwrap();
        assert_eq!(ident.name, "plan");
        let ident = parse_agent_command("BUILD").unwrap().unwrap();
        assert_eq!(ident.name, "build");
    }

    #[test]
    fn parse_unknown_returns_error() {
        let err = parse_agent_command("nonexistent").unwrap_err();
        assert!(err.contains("unknown agent"), "error msg: {err}");
        assert!(err.contains("build"), "error lists available: {err}");
    }

    #[test]
    fn parse_hidden_returns_error() {
        let err = parse_agent_command("compaction").unwrap_err();
        assert!(err.contains("hidden"), "hidden error: {err}");
    }

    #[test]
    fn agent_mode_as_str() {
        assert_eq!(AgentMode::Primary.as_str(), "primary");
        assert_eq!(AgentMode::Subagent.as_str(), "subagent");
    }

    #[test]
    fn plan_identity_has_plan_prompt() {
        let plan = AgentIdentity::by_name("plan").unwrap();
        assert!(plan.system_prompt.is_some(), "plan has system_prompt");
        // PLAN_PROMPT comes from crate root re-export
        let p = plan.system_prompt.unwrap();
        assert!(
            p.contains("plan mode") || p.contains("Plan Mode"),
            "prompt mentions plan mode: {p}"
        );
    }

    #[test]
    fn explore_identity_has_explore_prompt() {
        let explore = AgentIdentity::by_name("explore").unwrap();
        let p = explore.system_prompt.expect("explore has prompt");
        assert!(!p.is_empty(), "explore prompt non-empty");
    }

    /// 档B 后续档:所有 native 预设默认 `provider: None`(不重建 provider)。
    /// 真隔离能力由 caller 在 `/agent` slash 时按 `identity.provider` 重建,
    /// 预设本身不绑死 provider 名(用户 config 决定哪个 provider 叫什么名)。
    #[test]
    fn natives_default_provider_is_none() {
        for a in AgentIdentity::natives() {
            assert!(
                a.provider.is_none(),
                "native agent '{}' should default provider=None (caller decides rebuild)",
                a.name
            );
        }
    }

    /// `provider` 字段存在且可设(非 None 时指向 caller config 的 provider entry 名)。
    /// 验字段是对标参仓 `Info.model.providerID` 的载体,切 identity 即切真 provider。
    #[test]
    fn provider_field_is_optional_static_str() {
        // 构一个带 provider 的 identity 验字段可达(非 native,纯测字段形状)。
        let custom = AgentIdentity {
            name: "claude-only",
            mode: AgentMode::Primary,
            description: "test identity with provider pin",
            system_prompt: None,
            model_override: None,
            provider: Some("claude"),
            preset: ModePreset {
                name: "build",
                sandbox: SandboxMode::WorkspaceWrite,
                approval: ApprovalPolicy::OnRequest,
                desc: "",
            },
            hidden: false,
        };
        assert_eq!(custom.provider, Some("claude"), "provider pin settable");
        assert_eq!(
            AgentIdentity::by_name("build").unwrap().provider,
            None,
            "native build defaults None"
        );
    }
}
