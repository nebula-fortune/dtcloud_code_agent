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
    /// 交互中选「始终允许」(AllowAlways)时规则持久化到哪一层:`"user"`
    /// (默认)写 `~/.dtcloud-code/config.toml`,历史行为不变;`"project"`
    /// 写项目目录 `dtcloud-code.toml`,规则随项目走、可入库共享(对齐
    /// OpenCode v2 ask→always 的项目级语义)。非法取值按 `"user"` 处理
    /// (fail-open 到既有行为)。
    #[serde(default = "default_permission_persist_target")]
    pub persist_target: String,
}

fn default_permission_persist_target() -> String {
    "user".to_string()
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
            persist_target: default_permission_persist_target(),
        }
    }
}

/// Sandbox configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// OS 级沙箱（一期：Linux landlock + seccomp，约束 bash 子进程）：
    /// - "off"（默认）— 不启用 OS 强制，仅保留既有进程内路径 ACL。
    /// - "read_only" — 子进程全盘只读（写任何位置都会 EACCES）。
    /// - "workspace_write" — 工作区 + `/tmp` + `allow_write`/`writable_roots`
    ///   可写，其余只读；工作区内 `.git/.hg/.svn/.dtcloud-code` 等保护基名
    ///   仍不可写。注意 cargo/pip 等工具需要写 `~/.cargo`、`~/.cache` 时，
    ///   需把对应目录加入 `allow_write`。
    ///
    /// 无论取值如何，seccomp 危险系统调用封禁（mount/ptrace/unshare 等）
    /// 在启用时始终生效。
    #[serde(default)]
    pub os: String,
    /// `rm` 改写为移入系统回收站（默认 true）：仅接管"整条命令是单个 rm
    /// 调用"的场景（支持 -r/-R/-f 及组合），复合命令（含 && | ; 等分隔符）
    /// 落回原有权限流程。回收站内容可从系统的回收站/废纸篓恢复。
    #[serde(default = "default_trash_rm")]
    pub trash_rm: bool,
}

fn default_trash_rm() -> bool {
    true
}

// 手写 Default 与 serde 缺省对齐：trash_rm 默认 true（serde default 同值），
// 避免"程序化构造 false / TOML 解析 true"的语义漂移。
impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            workspace_root: String::new(),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
            read_only_paths: Vec::new(),
            deny_paths: Vec::new(),
            writable_roots: Vec::new(),
            os: String::new(),
            trash_rm: default_trash_rm(),
        }
    }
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
