//! Configuration types (mirrors dtcloud-code structure).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Top-level configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    /// Default model reference (provider name or provider/model).
    #[serde(default)]
    pub default_model: String,

    /// UI language (empty = auto-detect).
    #[serde(default)]
    pub language: Option<String>,

    /// Provider entries.
    #[serde(default)]
    pub providers: Vec<ProviderEntry>,

    /// Tool settings.
    #[serde(default)]
    pub tools: ToolsConfig,

    /// Permission settings.
    #[serde(default)]
    pub permissions: PermissionsConfig,

    /// Agent settings.
    #[serde(default)]
    pub agent: AgentConfig,

    /// Sandbox settings.
    #[serde(default)]
    pub sandbox: SandboxConfig,

    /// Network egress settings (independent of the file sandbox).
    #[serde(default)]
    pub network: NetworkConfig,

    /// Plugin (MCP server) entries.
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
}

/// A provider entry in config.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    /// Direct API key (takes precedence over api_key_env).
    #[serde(default)]
    pub api_key: String,
    /// Environment variable name holding the API key.
    #[serde(default)]
    pub api_key_env: String,
    /// Additional models offered by the same endpoint.
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// Tool configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolsConfig {
    /// Enabled built-in tools (empty = all).
    #[serde(default)]
    pub enabled: Vec<String>,
    /// Bash timeout in seconds.
    #[serde(default = "default_bash_timeout")]
    pub bash_timeout_seconds: u64,
}

fn default_bash_timeout() -> u64 {
    120
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            enabled: Vec::new(),
            bash_timeout_seconds: 120,
        }
    }
}

/// Permission configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionsConfig {
    /// Fallback mode: "ask", "allow", or "deny".
    #[serde(default = "default_permission_mode")]
    pub mode: String,
    /// Dual-axis override for file-editing tools (Tier 5A / ZCode "Auto Edit"):
    /// "allow"/"ask"/"deny". Empty = inherit `mode`. Lets the user keep edits
    /// flowing while still gating bash via `command_mode`.
    #[serde(default)]
    pub edit_mode: String,
    /// Dual-axis override for shell commands (Tier 5A): "allow"/"ask"/"deny".
    /// Empty = inherit `mode`.
    #[serde(default)]
    pub command_mode: String,
    /// Always-denied rules.
    #[serde(default)]
    pub deny: Vec<String>,
    /// Always-allowed rules.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Ask-first rules.
    #[serde(default)]
    pub ask: Vec<String>,
}

fn default_permission_mode() -> String {
    "ask".to_string()
}

impl Default for PermissionsConfig {
    fn default() -> Self {
        Self {
            mode: "ask".to_string(),
            edit_mode: String::new(),
            command_mode: String::new(),
            deny: Vec::new(),
            allow: Vec::new(),
            ask: Vec::new(),
        }
    }
}

/// Agent configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Max tool-call rounds (0 = unlimited).
    #[serde(default)]
    pub max_steps: u32,
    /// Planner model (optional, for two-model collaboration).
    #[serde(default)]
    pub planner_model: Option<String>,
    /// Planner max steps.
    #[serde(default)]
    pub planner_max_steps: u32,
    /// Reasoning language: auto|zh|en.
    #[serde(default = "default_reasoning_language")]
    pub reasoning_language: String,
}

fn default_reasoning_language() -> String {
    "auto".to_string()
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: 0,
            planner_model: None,
            planner_max_steps: 0,
            reasoning_language: "auto".to_string(),
        }
    }
}

/// Sandbox configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxConfig {
    /// Workspace root for file writes (empty = current dir).
    #[serde(default)]
    pub workspace_root: String,
    /// Extra directories where writes are allowed.
    #[serde(default)]
    pub allow_write: Vec<String>,
    /// Directories the agent must not read.
    #[serde(default)]
    pub forbid_read: Vec<String>,
    /// Subpaths forced read-only even when inside the writable workspace /
    /// `allow_write` dirs (Codex `default_read_only_subpaths_for_writable_root`).
    /// Use to protect lockfiles (`Cargo.lock`), build dirs (`target/`), vendored
    /// code, etc. Entries are canonicalized/normalized the same way as
    /// `allow_write`. Both files and directory prefixes match: a path is blocked
    /// for writing if it `starts_with` any entry here.
    #[serde(default)]
    pub read_only_paths: Vec<String>,
}

/// Network egress configuration (Codex `NetworkSandboxPolicy`). Mirrors the
/// file-only `SandboxConfig` as an independent network axis.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NetworkConfig {
    /// Coarse preset: "enabled" (default, all egress), "restricted"
    /// (scheme + host allow-list), "disabled" (all egress blocked).
    /// Empty = derive from the active sandbox mode (`read-only` → disabled,
    /// otherwise enabled) so `/mode plan` disables egress without an
    /// explicit `[network]` section.
    #[serde(default)]
    pub mode: String,
    /// URL schemes the agent may use (empty = `["http", "https"]`).
    #[serde(default)]
    pub allowed_schemes: Vec<String>,
    /// Glob patterns for permitted hosts (`["*.github.com", "crates.io"]`).
    /// Empty = any host passes the scheme check.
    #[serde(default)]
    pub allowed_hosts: Vec<String>,
    /// Glob patterns for hosts always denied, even when otherwise allowed.
    #[serde(default)]
    pub denied_hosts: Vec<String>,
}

/// A plugin (MCP server) entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginEntry {
    pub name: String,
    /// Transport type: "stdio" (default) or "http".
    #[serde(default = "default_plugin_type")]
    pub r#type: String,
    /// Command to launch (stdio transport).
    #[serde(default)]
    pub command: String,
    /// Args for the command.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables.
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// URL (http transport).
    #[serde(default)]
    pub url: String,
    /// Static headers (http transport).
    #[serde(default)]
    pub headers: HashMap<String, String>,
    /// Per-server MCP call timeout.
    #[serde(default)]
    pub call_timeout_seconds: Option<u64>,
    /// Pre-trusted read-only tool names.
    #[serde(default)]
    pub trusted_read_only_tools: Vec<String>,
}

fn default_plugin_type() -> String {
    "stdio".to_string()
}

/// Resolve the API key from the environment variable named in `api_key_env`.
#[must_use]
pub fn resolve_api_key(api_key_env: &str) -> Option<String> {
    std::env::var(api_key_env).ok()
}
