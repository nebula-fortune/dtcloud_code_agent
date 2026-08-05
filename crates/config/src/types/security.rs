use serde::{Deserialize, Serialize};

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
    /// Bash 工具子进程是否启用 env 隔离（默认 true）：
    /// - true  → 子进程拿不到父进程的 `*_API_KEY` / OAuth token 等敏感
    ///   凭据，仅透传 PATH / HOME / LANG 等安全子集 + 用户在
    ///   `env: { KEY = \"...\" }` 显式配置的变量。与 MCP/插件子进程的
    ///   凭据隔离策略保持一致（共享 `core::util::safe_env_subset`）。
    /// - false → 关闭隔离，让 bash 子进程继承父进程完整环境——
    ///   逃生门，极少数真的依赖父环境（如某些脚本硬编码 `$DEEPSEEK_API_KEY`）。
    ///
    /// 与 `dangerous_commands` 黑名单不同：本开关是**结构性**的环境
    /// 隔离，影响每一次 bash 调用；黑名单只针对单条命令模式。
    #[serde(default = "default_bash_safe_env")]
    pub bash_safe_env: bool,
}

fn default_permission_mode() -> String {
    "ask".to_string()
}

fn default_bash_safe_env() -> bool {
    true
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
            bash_safe_env: default_bash_safe_env(),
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
    /// Explicit deny ACL (Codex `FileSystemAccessMode::Deny`): no read AND no
    /// write, enforced in every sandbox mode including `danger-full-access`.
    /// Use for paths the agent must never touch (`~/.ssh`, key stores).
    #[serde(default)]
    pub deny_paths: Vec<String>,
    /// Extra writable roots with per-root read-only ACLs (Codex `WritableRoot`).
    /// TOML form:
    /// ```toml
    /// [[sandbox.writable_roots]]
    /// root = "/data/shared"
    /// read_only_subpaths = ["/data/shared/vendor"]
    /// ```
    #[serde(default)]
    pub writable_roots: Vec<WritableRootConfig>,
}

/// A writable root entry in `[sandbox]` config (see `SandboxConfig::writable_roots`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WritableRootConfig {
    /// Writable directory root.
    pub root: String,
    /// Subpaths inside `root` that stay read-only.
    #[serde(default)]
    pub read_only_subpaths: Vec<String>,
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
