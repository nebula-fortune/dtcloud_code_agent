//! `DTCode` core: Provider/Tool traits, Session, Agent, and type definitions.

// 当前 agent 的 session_id，供工具（如 todowrite）在 `Agent::run()` 期间读取。
// 替代进程级 `DTCLOUD_CODE_SESSION_ID` env var——后者在并发 agent（serve 多租户）
// 下会互相覆盖，且 POSIX setenv/getenv 并发存在数据竞态。`Agent::run` 会在该
// task_local 作用域内执行；`/skill` 等非 run 路径仍回退到 env。
tokio::task_local! {
    pub static SESSION_ID: String;
}

pub mod activation;
pub mod agent;
pub mod agent_utils;
pub mod agents;
pub mod auth;
pub mod automation;
pub mod automation_store;
pub mod autostart;
mod batch_drain;
pub mod bg_session;
pub mod budget;
pub mod builtin_skills;
pub mod capabilities;
pub mod capability_log;
pub mod capability_probe;
pub mod capability_router;
pub mod checkpoint;
pub mod compaction;
pub mod content_tag;
pub mod coordinator;
pub mod daemon_client;
#[cfg(windows)]
pub mod daemon_ipc_security;
pub mod distill;
pub mod dtcloud;
pub mod dtframe;
pub mod error;
pub mod file_context;
pub mod file_locks;
pub mod gateway_probe;
pub mod git_workflow;
pub mod goal;
pub mod goal_judge;
pub mod guardian;
pub mod hook;
pub mod json_repair;
pub(crate) mod log_batch;
pub mod loop_guard;
pub mod loop_mode;

pub mod mcp_auth;
pub mod mcp_disclosure;
pub mod mcp_oauth;
pub mod message;
pub mod model_routing;
pub mod nested_guard;
pub mod network;
pub mod os_sandbox;
#[cfg(windows)]
pub mod os_sandbox_msys;
#[cfg(windows)]
pub mod os_sandbox_win;
pub mod output_budget;
pub mod pattern;
pub mod plan;
pub mod plugin_install;
pub mod plugin_market;
pub mod process_stats;
pub mod project_instructions;
pub mod provider;
pub mod provider_error_classify;
pub mod provider_fallback;
pub mod provider_presets;
pub mod provider_retry;
pub mod quota_log;
pub mod read_tag_registry;
pub mod recall;
pub mod remote;
pub mod rules;
pub mod runaway;
pub mod sandbox;
pub mod schema_metrics;
pub mod session;
pub mod session_manager;
pub mod session_store;
pub mod session_title;
pub mod skills;
pub mod slash_command;
pub mod sse;
pub mod ssrf;
pub mod subagent_state;
pub mod system_verify;
pub mod task_dispatcher;
pub mod task_payload;
pub mod task_registry;
pub mod telemetry;
pub mod text_search;
pub mod tool;
pub mod tool_errors;
pub mod truncate;
pub mod util;
pub mod vision;
pub mod watch;
pub mod worktree;

pub use nested_guard::{NestedApprovalGuard, NestedCallGuard};
