use super::*;

#[test]
fn goal_config_defaults_to_disabled() {
    let g = GoalConfig::default();
    assert!(!g.judge_enabled);
    assert!(g.judge_model.is_empty());
    assert_eq!(g.budget_tokens, 0, "预算默认不限（0）");
}

#[test]
fn goal_config_budget_tokens_parses_from_toml() {
    let g: GoalConfig = toml::from_str("budget_tokens = 200000").unwrap();
    assert_eq!(g.budget_tokens, 200_000);
    // 部分写入：未列字段走 serde default，不被归零。
    assert!(!g.judge_enabled);
}

#[test]
fn goal_config_parses_from_toml() {
    let toml_text = r#"
judge_enabled = true
judge_model = "deepseek-chat"
"#;
    let g: GoalConfig = toml::from_str(toml_text).unwrap();
    assert!(g.judge_enabled);
    assert_eq!(g.judge_model, "deepseek-chat");
}

#[test]
fn goal_config_empty_toml_uses_defaults() {
    let g: GoalConfig = toml::from_str("").unwrap();
    assert!(!g.judge_enabled);
    assert!(g.judge_model.is_empty());
}

#[test]
fn config_includes_goal_section() {
    let toml_text = r#"
[goal]
judge_enabled = true
"#;
    let c: Config = toml::from_str(toml_text).unwrap();
    assert!(c.goal.judge_enabled);
}

#[test]
fn distill_config_defaults_to_disabled() {
    let d = DistillConfig::default();
    assert!(!d.auto);
    assert_eq!(d.interval_days, 30);
}

#[test]
fn distill_config_parses_from_toml() {
    let toml_text = r#"
auto = true
interval_days = 7
"#;
    let d: DistillConfig = toml::from_str(toml_text).unwrap();
    assert!(d.auto);
    assert_eq!(d.interval_days, 7);
}

#[test]
fn distill_config_empty_toml_uses_defaults() {
    let d: DistillConfig = toml::from_str("").unwrap();
    assert!(!d.auto);
    assert_eq!(d.interval_days, 30);
}

#[test]
fn config_includes_distill_section() {
    let toml_text = r#"
[distill]
auto = true
"#;
    let c: Config = toml::from_str(toml_text).unwrap();
    assert!(c.distill.auto);
}

// ── HooksConfig 段(对标参仓 AtomCode hook/config_loader) ──────

#[test]
fn hooks_config_defaults_to_empty() {
    let h = HooksConfig::default();
    assert!(h.hooks.is_empty());
}

#[test]
fn hooks_config_parses_from_toml() {
    let toml_text = r#"
[[hooks]]
event = "pre_tool_use"
matcher = "bash"
command = "echo pre"
timeout_ms = 5000

[[hooks]]
event = "session_start"
command = "echo hi"
"#;
    let h: HooksConfig = toml::from_str(toml_text).unwrap();
    assert_eq!(h.hooks.len(), 2);
    assert_eq!(h.hooks[0].event, "pre_tool_use");
    assert_eq!(h.hooks[0].matcher.as_deref(), Some("bash"));
    assert_eq!(h.hooks[0].command, "echo pre");
    assert_eq!(h.hooks[0].timeout_ms, 5000);
    assert_eq!(h.hooks[1].event, "session_start");
    assert!(h.hooks[1].matcher.is_none());
    assert_eq!(h.hooks[1].timeout_ms, 10_000); // default
}

#[test]
fn hooks_config_empty_toml_uses_defaults() {
    let h: HooksConfig = toml::from_str("").unwrap();
    assert!(h.hooks.is_empty());
}

#[test]
fn config_includes_hooks_section() {
    let toml_text = r#"
[hooks]
[[hooks.hooks]]
event = "session_end"
command = "echo bye"
"#;
    let c: Config = toml::from_str(toml_text).unwrap();
    assert_eq!(c.hooks.hooks.len(), 1);
    assert_eq!(c.hooks.hooks[0].event, "session_end");
    assert_eq!(c.hooks.hooks[0].command, "echo bye");
}

#[test]
fn feishu_config_defaults_to_empty() {
    let f = FeishuConfig::default();
    assert!(f.app_id.is_empty());
    assert!(f.app_secret.is_empty());
}

#[test]
fn feishu_config_parses_from_toml() {
    let toml_text = r#"
app_id = "cli_123"
app_secret = "secret123"
"#;
    let f: FeishuConfig = toml::from_str(toml_text).unwrap();
    assert_eq!(f.app_id, "cli_123");
    assert_eq!(f.app_secret, "secret123");
}

#[test]
fn config_includes_feishu_section() {
    let toml_text = r#"
[feishu]
app_id = "cli_456"
app_secret = "secret456"
"#;
    let c: Config = toml::from_str(toml_text).unwrap();
    assert_eq!(c.feishu.app_id, "cli_456");
    assert_eq!(c.feishu.app_secret, "secret456");
}

#[test]
#[serial_test::serial]
fn feishu_creds_resolve_from_env() {
    std::env::set_var("FEISHU_APP_ID", "env_id");
    std::env::set_var("FEISHU_APP_SECRET", "env_secret");
    let creds = resolve_feishu_creds("", "");
    assert!(creds.is_some());
    let (id, secret) = creds.unwrap();
    assert_eq!(id, "env_id");
    assert_eq!(secret, "env_secret");
    std::env::remove_var("FEISHU_APP_ID");
    std::env::remove_var("FEISHU_APP_SECRET");
}

#[test]
#[serial_test::serial]
fn feishu_creds_resolve_from_config_fallback() {
    std::env::remove_var("FEISHU_APP_ID");
    std::env::remove_var("FEISHU_APP_SECRET");
    let creds = resolve_feishu_creds("cfg_id", "cfg_secret");
    assert!(creds.is_some());
    let (id, secret) = creds.unwrap();
    assert_eq!(id, "cfg_id");
    assert_eq!(secret, "cfg_secret");
}

#[test]
#[serial_test::serial]
fn feishu_creds_missing_is_none() {
    std::env::remove_var("FEISHU_APP_ID");
    std::env::remove_var("FEISHU_APP_SECRET");
    let creds = resolve_feishu_creds("", "");
    assert!(creds.is_none());
}

#[test]
#[serial_test::serial]
fn feishu_creds_env_overrides_config() {
    std::env::set_var("FEISHU_APP_ID", "env_id");
    std::env::set_var("FEISHU_APP_SECRET", "env_secret");
    let creds = resolve_feishu_creds("cfg_id", "cfg_secret");
    let (id, secret) = creds.unwrap();
    assert_eq!(id, "env_id");
    assert_eq!(secret, "env_secret");
    std::env::remove_var("FEISHU_APP_ID");
    std::env::remove_var("FEISHU_APP_SECRET");
}

#[test]
fn agent_max_steps_defaults_to_defensive_cap() {
    // 缺省 → 200 防御性上限（防 auto_mode 失控无限烧 token）。
    let c: Config = toml::from_str("").unwrap();
    assert_eq!(c.agent.max_steps, 200);
    // 显式 0 = 不限（长任务逃生门）。
    let c: Config = toml::from_str("[agent]\nmax_steps = 0").unwrap();
    assert_eq!(c.agent.max_steps, 0);
}

#[test]
fn config_includes_quota_section() {
    let toml = r#"
[quota.claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
"#;
    let c: Config = toml::from_str(toml).expect("parse config with quota");
    assert!(
        c.quota.models.contains_key("claude-3-5-sonnet"),
        "expected quota model key parsed under Config.quota"
    );
}

#[test]
fn agent_cache_warming_disabled_by_default() {
    let a: super::super::AgentConfig = toml::from_str("").unwrap();
    assert!(!a.cache_warming);
    let a: super::super::AgentConfig = toml::from_str("cache_warming = true").unwrap();
    assert!(a.cache_warming);
}

#[test]
fn agent_expect_tag_remap_reserved_off_by_default() {
    // batch8 RFC S3 留位开关：默认关，TOML 可解析（实现落地前开启无效果）。
    let a: super::super::AgentConfig = toml::from_str("").unwrap();
    assert!(!a.expect_tag_remap);
    let a: super::super::AgentConfig = toml::from_str("expect_tag_remap = true").unwrap();
    assert!(a.expect_tag_remap);
}

#[test]
fn codemode_disabled_by_default_and_parses() {
    let cfg: CodemodeConfig = toml::from_str("").unwrap();
    assert!(!cfg.enabled);
    assert_eq!(cfg.tools, ["read_file", "ls", "glob", "grep"]);

    let cfg: CodemodeConfig = toml::from_str(
        "enabled = true
tools = [\"read_file\", \"repo_map\"]",
    )
    .unwrap();
    assert!(cfg.enabled);
    assert!(!cfg.include_mcp);
    assert_eq!(cfg.tools, ["read_file", "repo_map"]);
    let cfg: CodemodeConfig = toml::from_str("include_mcp = true").unwrap();
    assert!(cfg.include_mcp);
}

#[test]
fn mcp_startup_timeout_defaults_and_parses() {
    let cfg: McpConfig = toml::from_str("").unwrap();
    assert_eq!(cfg.startup_timeout_seconds, 10);
    let cfg: McpConfig = toml::from_str("startup_timeout_seconds = 25").unwrap();
    assert_eq!(cfg.startup_timeout_seconds, 25);
    // 0 = 回落默认值的语义在 CLI 层处理,解析层原样保留
    let cfg: McpConfig = toml::from_str("startup_timeout_seconds = 0").unwrap();
    assert_eq!(cfg.startup_timeout_seconds, 0);
}

#[test]
fn mcp_config_defaults_to_auto_disclosure() {
    let m = McpConfig::default();
    assert_eq!(m.on_demand, "auto");
    assert_eq!(m.disclosure_threshold, 15);
}

#[test]
fn mcp_config_parses_from_toml() {
    let toml_text = r#"
on_demand = "always"
disclosure_threshold = 5
"#;
    let m: McpConfig = toml::from_str(toml_text).unwrap();
    assert_eq!(m.on_demand, "always");
    assert_eq!(m.disclosure_threshold, 5);
}

#[test]
fn mcp_config_empty_toml_uses_defaults() {
    let m: McpConfig = toml::from_str("").unwrap();
    assert_eq!(m.on_demand, "auto");
    assert_eq!(m.disclosure_threshold, 15);
}

#[test]
fn config_includes_mcp_section() {
    let toml_text = r#"
[mcp]
on_demand = "off"
"#;
    let c: Config = toml::from_str(toml_text).unwrap();
    assert_eq!(c.mcp.on_demand, "off");
    // 未给的字段走默认
    assert_eq!(c.mcp.disclosure_threshold, 15);
}

#[test]
fn mcp_on_demand_mode_falls_back_to_auto_on_bogus_value() {
    let m = McpConfig {
        on_demand: "yes-please".to_string(),
        disclosure_threshold: 3,
        startup_timeout_seconds: 10,
        server_allow_write: false,
    };
    assert_eq!(m.on_demand_mode(), "auto");
    assert_eq!(McpConfig::default().on_demand_mode(), "auto");
    assert_eq!(
        McpConfig {
            on_demand: "always".to_string(),
            disclosure_threshold: 0,
            startup_timeout_seconds: 10,
            server_allow_write: false,
        }
        .on_demand_mode(),
        "always"
    );
    assert_eq!(
        McpConfig {
            on_demand: "off".to_string(),
            disclosure_threshold: 0,
            startup_timeout_seconds: 10,
            server_allow_write: false,
        }
        .on_demand_mode(),
        "off"
    );
}

// ── M4：[daemon] 连接模式（RFC §D3 Desktop 行）─────────────────

#[test]
fn daemon_mode_defaults_to_in_process() {
    let d = DaemonConfig::default();
    assert_eq!(d.mode, DaemonMode::InProcess);
}

#[test]
fn daemon_mode_empty_toml_uses_defaults() {
    let c: Config = toml::from_str("").unwrap();
    assert_eq!(c.daemon.mode, DaemonMode::InProcess);
}

#[test]
fn daemon_mode_parses_from_toml() {
    let c: Config = toml::from_str("[daemon]\nmode = \"shared\"").unwrap();
    assert_eq!(c.daemon.mode, DaemonMode::Shared);
    let c: Config = toml::from_str("[daemon]\nmode = \"in_process\"").unwrap();
    assert_eq!(c.daemon.mode, DaemonMode::InProcess);
}

#[test]
fn daemon_mode_parse_aliases_and_rejects_garbage() {
    assert_eq!(DaemonMode::parse("shared"), Some(DaemonMode::Shared));
    assert_eq!(DaemonMode::parse("daemon"), Some(DaemonMode::Shared));
    assert_eq!(DaemonMode::parse("in_process"), Some(DaemonMode::InProcess));
    assert_eq!(DaemonMode::parse("local"), Some(DaemonMode::InProcess));
    assert_eq!(DaemonMode::parse("always"), None);
}

#[test]
fn daemon_mode_serializes_snake_case() {
    let text = toml::to_string(&DaemonConfig {
        mode: DaemonMode::Shared,
    })
    .unwrap();
    assert!(text.contains("shared"), "序列化形态: {text}");
}
