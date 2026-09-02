//! Sandbox: file-write confinement and read restrictions.
//!
//! Implements the Codex-style [`SandboxMode`] presets on top of the existing
//! workspace_root + allow_write + forbid_read primitives:
//!
//! - `ReadOnly`: every write is rejected, regardless of path.
//! - `WorkspaceWrite` (default): writes inside the workspace root (+ extras)
//!   are allowed; version-control + agent metadata (`.git`, `.hg`, `.svn`,
//!   `.agents`, `.codex`, `.dtcloud-code`) stays read-only even inside the
//!   workspace to protect history and peer-agent config.
//! - `DangerFullAccess`: no confinement; the OS is the only limit.

use crate::modes::SandboxMode;
use dtcloud_code_core::sandbox::FileSandbox;
use std::path::{Path, PathBuf};

/// Directory base names that remain read-only under `WorkspaceWrite`, so a
/// stray write/delete can't destroy version-control history. Codex's
/// `PROTECTED_METADATA_PATH_NAMES` = [".git", ".agents", ".codex"]; we keep
/// parity with that set and additionally extend to other VCS metadata
/// (`.hg`, `.svn`) and our own config dir.
const PROTECTED_BASENAMES: &[&str] = &[
    ".git",
    ".hg",
    ".svn", // VCS metadata (we extend beyond Codex)
    ".agents",
    ".codex",        // Codex parity: peer agent config dirs
    ".dtcloud-code", // our own config dir
];

/// Per-path access mode (Codex `FileSystemAccessMode`).
///
/// Returned by [`WritableRoot::access_for`]; the sandbox maps it to a
/// write decision. `Deny` is also used by the sandbox-level `deny_paths`
/// ACL, which blocks reads as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSystemAccessMode {
    /// Read-only: writes rejected.
    Read,
    /// Read + write allowed.
    Write,
    /// No access at all: reads AND writes rejected.
    Deny,
}

/// A writable root carrying its own read-only subpaths ACL
/// (Codex `WritableRoot` + `default_read_only_subpaths_for_writable_root`).
///
/// Unlike the sandbox-wide `read_only_paths` (which applies to every
/// writable area), the subpaths here only take effect inside `root`.
#[derive(Debug, Clone)]
pub struct WritableRoot {
    /// The writable directory root (normalized at construction).
    pub root: PathBuf,
    /// Subpaths inside `root` that stay read-only.
    pub read_only_subpaths: Vec<PathBuf>,
}

impl WritableRoot {
    /// Build a root, normalizing every path (canonicalize-or-lexical).
    #[must_use]
    pub fn new(root: PathBuf, read_only_subpaths: Vec<PathBuf>) -> Self {
        Self {
            root: normalize_config_path(&root),
            read_only_subpaths: read_only_subpaths
                .iter()
                .map(|p| normalize_config_path(p))
                .collect(),
        }
    }

    /// The access mode this root grants for an already-resolved path, or
    /// `None` when the path lies outside `root`.
    #[must_use]
    pub fn access_for(&self, resolved: &Path) -> Option<FileSystemAccessMode> {
        let root = self
            .root
            .canonicalize()
            .map(|p| strip_verbatim(&p))
            .unwrap_or_else(|_| self.root.clone());
        if !resolved.starts_with(&root) {
            return None;
        }
        for ro in &self.read_only_subpaths {
            let ro = ro
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| ro.clone());
            if resolved.starts_with(&ro) {
                return Some(FileSystemAccessMode::Read);
            }
        }
        Some(FileSystemAccessMode::Write)
    }
}

/// Sandbox configuration.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// Workspace root: file writers confined here (empty = current dir).
    pub workspace_root: PathBuf,
    /// Extra directories where writes are allowed.
    pub allow_write: Vec<PathBuf>,
    /// Directories the agent must not read or list.
    pub forbid_read: Vec<PathBuf>,
    /// Subpaths forced read-only even inside the writable workspace /
    /// `allow_write` dirs (Codex `default_read_only_subpaths_for_writable_root`).
    /// A write is rejected if the resolved path `starts_with` any entry here.
    pub read_only_paths: Vec<PathBuf>,
    /// Additional writable roots with per-root read-only ACLs
    /// (Codex `WritableRoot`). Checked after `workspace_root` and
    /// `allow_write`; a matching root's `Read` verdict rejects the write.
    pub writable_roots: Vec<WritableRoot>,
    /// Explicit **deny** ACL (`FileSystemAccessMode::Deny`): no read AND no
    /// write, enforced in every mode including `DangerFullAccess` — an
    /// explicit user denial always beats a coarse preset. Use for paths that
    /// must never be touched (`~/.ssh`, key stores, production configs).
    pub deny_paths: Vec<PathBuf>,
    /// Coarse access preset. Defaults to `WorkspaceWrite`.
    pub mode: SandboxMode,
}

impl Sandbox {
    /// Create a sandbox from config values.
    #[must_use]
    pub fn from_config(
        workspace_root: &str,
        allow_write: &[String],
        forbid_read: &[String],
        read_only_paths: &[String],
    ) -> Self {
        let workspace_root = if workspace_root.is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            PathBuf::from(workspace_root)
        };

        let normalize = |s: &String| -> PathBuf { normalize_config_path(Path::new(s)) };

        Self {
            workspace_root: workspace_root
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or(workspace_root),
            // Normalize entries that don't exist on disk so a relative `..`
            // in an allow/forbid/read-only path can't defeat `starts_with`.
            allow_write: allow_write.iter().map(normalize).collect(),
            forbid_read: forbid_read.iter().map(normalize).collect(),
            read_only_paths: read_only_paths.iter().map(normalize).collect(),
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::default(),
        }
    }

    /// Builder: set the access preset.
    #[must_use]
    pub fn with_mode(mut self, mode: SandboxMode) -> Self {
        self.mode = mode;
        self
    }

    /// Builder: attach per-root writable ACLs (Codex `WritableRoot`).
    #[must_use]
    pub fn with_writable_roots(mut self, roots: Vec<WritableRoot>) -> Self {
        self.writable_roots = roots;
        self
    }

    /// Builder: set the explicit deny ACL (`FileSystemAccessMode::Deny`).
    /// Entries are normalized the same way as `allow_write`.
    #[must_use]
    pub fn with_deny_paths(mut self, paths: Vec<PathBuf>) -> Self {
        self.deny_paths = paths.iter().map(|p| normalize_config_path(p)).collect();
        self
    }

    /// Whether `resolved` falls under the explicit deny ACL.
    fn match_deny(&self, resolved: &Path) -> Option<PathBuf> {
        for d in &self.deny_paths {
            let d_resolved = d
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| d.clone());
            if resolved.starts_with(&d_resolved) {
                return Some(d.clone());
            }
        }
        None
    }

    /// Check if a path is allowed for writing.
    /// Resolves symlinks and `..` to prevent escape.
    pub fn check_write(&self, path: &Path) -> Result<(), String> {
        let resolved = self.resolve_path(path);

        // Explicit deny ACL wins over EVERY mode (incl. DangerFullAccess):
        // the user named this path as untouchable.
        if let Some(blocked) = self.match_deny(&resolved) {
            return Err(format!(
                "write to '{}' blocked: path is denied via sandbox deny_paths ('{}')",
                path.display(),
                blocked.display()
            ));
        }

        // DangerFullAccess: skip confinement entirely (OS is the only limit).
        if matches!(self.mode, SandboxMode::DangerFullAccess) {
            return Ok(());
        }

        // ReadOnly: reject every write before path checks. The error mentions
        // the preset so the model can surface a useful hint to the user.
        // EXCEPTION: the plan directory `<workspace>/.dtcloud-code/plans/` is
        // writable under ReadOnly (对标 OpenCode plan agent's Ruleset
        // `edit: { "*": "deny", ".opencode/plans/*.md": "allow" }`). This is
        // the plan agent's落盘 path — `/plan` writes the plan file there so the
        // user can review/approve before switching to build mode.
        if matches!(self.mode, SandboxMode::ReadOnly) {
            let plans_dir = self.workspace_root.join(".dtcloud-code").join("plans");
            let plans_resolved = plans_dir
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or(plans_dir);
            if resolved.starts_with(&plans_resolved) {
                return Ok(());
            }
            return Err(format!(
                "write to '{}' blocked by read-only sandbox (switch to --sandbox workspace-write to allow writes; only .dtcloud-code/plans/ is writable under plan mode)",
                path.display()
            ));
        }

        // WorkspaceWrite: protect VCS / config metadata even inside the
        // workspace. A path is protected if any ancestor component (or the
        // leaf itself) is one of PROTECTED_BASENAMES. We check the lexical
        // form BEFORE canonicalizing so a symlinked `.git` is still caught
        // after `resolve_path` (which canonicalizes when the target exists).
        if path_component_protected(&resolved) || path_component_protected(path) {
            return Err(format!(
                "write to '{}' blocked: version-control / config metadata is read-only under workspace-write",
                path.display()
            ));
        }

        // Check workspace root.
        if resolved.starts_with(&self.workspace_root) {
            // Per-path ACL (Codex default_read_only_subpaths_for_writable_root):
            // even inside the writable workspace, named subpaths stay read-only.
            if let Some(blocked) = self.match_read_only(&resolved) {
                return Err(format!(
                    "write to '{}' blocked: path is marked read-only via sandbox config ('{}')",
                    path.display(),
                    blocked.display()
                ));
            }
            return Ok(());
        }

        // Check extra allowed dirs.
        for allowed in &self.allow_write {
            let allowed_resolved = allowed
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| allowed.clone());
            if resolved.starts_with(&allowed_resolved) {
                // ACL applies inside allow_write dirs too.
                if let Some(blocked) = self.match_read_only(&resolved) {
                    return Err(format!(
                        "write to '{}' blocked: path is marked read-only via sandbox config ('{}')",
                        path.display(),
                        blocked.display()
                    ));
                }
                return Ok(());
            }
        }

        // Check per-root writable ACLs (Codex WritableRoot). A root that
        // grants Read rejects the write; Write also honours the sandbox-wide
        // read_only_paths for consistency with workspace/allow_write.
        for root in &self.writable_roots {
            match root.access_for(&resolved) {
                Some(FileSystemAccessMode::Write) => {
                    if let Some(blocked) = self.match_read_only(&resolved) {
                        return Err(format!(
                            "write to '{}' blocked: path is marked read-only via sandbox config ('{}')",
                            path.display(),
                            blocked.display()
                        ));
                    }
                    return Ok(());
                }
                Some(FileSystemAccessMode::Read) => {
                    return Err(format!(
                        "write to '{}' blocked: path is read-only under writable root '{}'",
                        path.display(),
                        root.root.display()
                    ));
                }
                Some(FileSystemAccessMode::Deny) | None => {}
            }
        }

        Err(format!(
            "path '{}' is outside sandbox workspace '{}'",
            path.display(),
            self.workspace_root.display()
        ))
    }

    /// Return the first `read_only_paths` entry that `resolved` falls under,
    /// if any. Entries are canonicalized at construction; we also try
    /// canonicalizing them lazily here so a path that didn't exist at sandbox
    /// build time (and was therefore only lexically normalized) still matches
    /// once it appears on disk.
    fn match_read_only(&self, resolved: &Path) -> Option<PathBuf> {
        for ro in &self.read_only_paths {
            let ro_resolved = ro
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| ro.clone());
            if resolved.starts_with(&ro_resolved) {
                return Some(ro.clone());
            }
        }
        None
    }

    /// Check if a path is allowed for reading.
    pub fn check_read(&self, path: &Path) -> Result<(), String> {
        let resolved = self.resolve_path(path);

        // Explicit deny ACL blocks reads too (FileSystemAccessMode::Deny).
        if let Some(blocked) = self.match_deny(&resolved) {
            return Err(format!(
                "read of '{}' blocked: path is denied via sandbox deny_paths ('{}')",
                path.display(),
                blocked.display()
            ));
        }

        for forbidden in &self.forbid_read {
            let forbidden_resolved = forbidden
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| forbidden.clone());
            if resolved.starts_with(&forbidden_resolved) {
                return Err(format!(
                    "path '{}' is in forbidden read directory '{}'",
                    path.display(),
                    forbidden.display()
                ));
            }
        }

        Ok(())
    }

    /// Current access preset.
    #[must_use]
    pub fn mode(&self) -> SandboxMode {
        self.mode
    }

    /// Resolve a path: canonicalize if exists, otherwise normalize lexically
    /// (collapsing `..`) against the workspace root. The previous version just
    /// `join`ed non-existent paths without resolving `..`, which let
    /// `workspace_root/../etc/passwd` defeat the sandbox on write.
    fn resolve_path(&self, path: &Path) -> PathBuf {
        // Try canonicalize (resolves symlinks and ..).
        if let Ok(canonical) = path.canonicalize() {
            return strip_verbatim(&canonical);
        }

        // Path doesn't exist yet — normalize lexically so `..` segments are
        // collapsed (a relative `foo/../../etc/passwd` must not slip past the
        // workspace-root check just because the leaf doesn't exist on disk).
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        };
        normalize_lexical(&joined)
    }
}

/// 统一剥掉 Windows canonicalize 产生的 `\\?\` verbatim 前缀：
/// 词法归一化的路径没有该前缀，混比会让 starts_with 恒 false（新文件
/// 写入被误拒），两侧都过本函数再比较。
fn strip_verbatim(path: &Path) -> PathBuf {
    let s = path.as_os_str().to_string_lossy();
    const VERBATIM: &str = "\\\\?\\";
    if let Some(rest) = s.strip_prefix(VERBATIM) {
        PathBuf::from(rest.to_string())
    } else {
        path.to_path_buf()
    }
}

/// Whether any component of `path` (or the leaf itself) is a protected VCS /
/// agent-config metadata basename. Used to keep `.git/`, `.hg/`, `.svn/`,
/// `.agents/`, `.codex/`, `.dtcloud-code/` read-only even under `WorkspaceWrite`.
fn path_component_protected(path: &Path) -> bool {
    for comp in path.components() {
        if let std::path::Component::Normal(os) = comp {
            if let Some(s) = os.to_str() {
                if PROTECTED_BASENAMES.contains(&s) {
                    return true;
                }
            }
        }
    }
    false
}

/// Normalize a config-supplied path: canonicalize when it exists on disk,
/// otherwise collapse `..` lexically so a relative escape can't defeat
/// `starts_with` checks.
fn normalize_config_path(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| normalize_lexical(p))
}

/// Lexically normalize a path: resolve `.` and `..` segments without touching
/// the filesystem. Used when a path does not exist yet (canonicalize fails) so
/// that `..` cannot escape the sandbox on write/create operations.
///
/// Preserves absolute roots on Unix (`/`) and Windows (`C:\`); a leading `..`
/// that would escape above the root is kept (and will naturally fail any
/// `starts_with(workspace_root)` check, which is the intended outcome).
fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut out: Vec<Component> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                // Pop the last normal component if possible. We never pop a
                // RootDir/Prefix, so escaping above `/` or `C:\` is impossible.
                match out.last() {
                    Some(Component::Normal(_)) => {
                        out.pop();
                    }
                    _ => out.push(comp),
                }
            }
            Component::CurDir => { /* drop `.` */ }
            other => out.push(other),
        }
    }
    let mut ret = out.into_iter().collect::<PathBuf>();
    if ret.as_os_str().is_empty() {
        ret.push(".");
    }
    ret
}

impl Default for Sandbox {
    fn default() -> Self {
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            workspace_root: workspace_root
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or(workspace_root),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
            read_only_paths: Vec::new(),
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::default(),
        }
    }
}

/// Wire the concrete `Sandbox` into the core crate's `FileSandbox` trait object
/// shape that `Agent::execute_tool` consumes. This is the dependency-inversion
/// seam: `core` cannot name `permission::Sandbox` (permission depends on core),
/// so core defines the trait and permission provides the implementation.
impl FileSandbox for Sandbox {
    fn check_write(&self, path: &Path) -> std::result::Result<(), String> {
        Sandbox::check_write(self, path)
    }

    fn check_read(&self, path: &Path) -> std::result::Result<(), String> {
        Sandbox::check_read(self, path)
    }

    /// Plan mode = ReadOnly sandbox (对标 OpenCode plan agent's read-only Ruleset).
    /// The agent checks this to refuse sub-agent spawns under plan mode.
    fn is_plan_mode(&self) -> bool {
        matches!(self.mode, SandboxMode::ReadOnly)
    }

    /// Plan mode 下放行只读 `explore` 子代理；`general` 子代理全模式放行。
    /// 对齐需求：SDD 等编排场景需要 general subagent 在 WorkspaceWrite 等模式下也能被 spawn。
    fn allow_subagent_role(&self, role: &str) -> bool {
        // general 子代理所有模式都放行（通过 depth budget 控制嵌套层数）
        if role.eq_ignore_ascii_case("general") {
            return true;
        }
        // explore 子代理在 ReadOnly 模式下放行（计划模式 Phase 1 探查）
        matches!(self.mode, SandboxMode::ReadOnly) && role.eq_ignore_ascii_case("explore")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox_in(root: &Path) -> Sandbox {
        Sandbox {
            workspace_root: root
                .canonicalize()
                .map(|p| strip_verbatim(&p))
                .unwrap_or_else(|_| root.to_path_buf()),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
            read_only_paths: Vec::new(),
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        }
    }

    #[test]
    fn write_inside_workspace_allowed() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_allow");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        // Non-existent file inside workspace: must be allowed.
        assert!(sb.check_write(&tmp.join("src/new_file.rs")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn write_escape_via_dotdot_rejected() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_escape");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        // Non-existent path that escapes via .. — the bug this fixes.
        let escaped = tmp.join("../../../etc/passwd");
        let res = sb.check_write(&escaped);
        assert!(res.is_err(), "escape via .. must be rejected, got {res:?}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn write_absolute_outside_rejected() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_abs");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        let res = sb.check_write(Path::new("/etc/passwd"));
        assert!(
            res.is_err(),
            "absolute path outside workspace must be rejected"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn write_in_extra_allow_write_dir_allowed() {
        // Regression for `/add-dir`: a writable dir OUTSIDE the workspace
        // root appears in `allow_write`, so writes inside it must succeed.
        // This is the primitive the multi-root workflow relies on.
        let ws = std::env::temp_dir().join("dtcloud_sb_ws");
        let extra = std::env::temp_dir().join("dtcloud_sb_extra");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        let sb = Sandbox {
            workspace_root: ws.canonicalize().map(|p| strip_verbatim(&p)).unwrap(),
            allow_write: vec![extra.canonicalize().unwrap()],
            forbid_read: Vec::new(),
            read_only_paths: Vec::new(),
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        };
        // Inside the extra dir → allowed.
        assert!(
            sb.check_write(&extra.join("new.txt")).is_ok(),
            "write inside allow_write dir must succeed"
        );
        // Outside both → rejected.
        assert!(
            sb.check_write(Path::new("/etc/passwd")).is_err(),
            "write outside ws + allow_write must be rejected"
        );
        std::fs::remove_dir_all(&ws).ok();
        std::fs::remove_dir_all(&extra).ok();
    }

    #[test]
    fn forbid_read_blocks_sensitive_dir() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_read");
        let secret = tmp.join("secrets");
        std::fs::create_dir_all(&secret).unwrap();
        let sb = Sandbox {
            workspace_root: tmp.canonicalize().map(|p| strip_verbatim(&p)).unwrap(),
            allow_write: Vec::new(),
            forbid_read: vec![secret.canonicalize().unwrap()],
            read_only_paths: Vec::new(),
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        };
        let res = sb.check_read(&secret.join("id_rsa"));
        assert!(res.is_err(), "forbid_read must block, got {res:?}");
        // A file outside the forbidden dir is fine.
        assert!(sb.check_read(&tmp.join("ok.txt")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn normalize_lexical_collapses_dotdot() {
        let p = normalize_lexical(Path::new("/a/b/../c/./d"));
        assert_eq!(p, PathBuf::from("/a/c/d"));
        // Escaping above root keeps the leading `..` (and will fail any
        // starts_with(workspace) check — intended).
        let p = normalize_lexical(Path::new("/a/../../../etc"));
        assert_eq!(p, PathBuf::from("/../../etc"));
    }

    #[test]
    fn read_only_mode_blocks_all_writes_even_in_workspace() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_ro");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp).with_mode(SandboxMode::ReadOnly);
        let res = sb.check_write(&tmp.join("any.rs"));
        assert!(res.is_err(), "read-only must block in-workspace writes");
        assert!(
            res.unwrap_err().contains("read-only"),
            "error should mention the preset"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Regression for `/plan` plan-dir exception (对标 OpenCode plan agent's
    /// `.opencode/plans/*.md: allow` under `edit: "*": "deny"`). ReadOnly sandbox
    /// must allow writes to `<workspace>/.dtcloud-code/plans/` so the plan agent
    /// can落盘 its plan, while still blocking every other write.
    #[test]
    fn read_only_allows_plans_dir_but_blocks_elsewhere() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_plan");
        std::fs::create_dir_all(&tmp).unwrap();
        // Pre-create the plans dir so canonicalize resolves (the exception
        // canonicalizes lazily; a non-existent dir still matches lexically via
        // the unwrap_or fallback, but creating it exercises the canonical path).
        std::fs::create_dir_all(tmp.join(".dtcloud-code").join("plans")).unwrap();
        let sb = sandbox_in(&tmp).with_mode(SandboxMode::ReadOnly);

        // Write to the plans dir is allowed.
        let plan_file = tmp.join(".dtcloud-code").join("plans").join("fix-bug-1.md");
        assert!(
            sb.check_write(&plan_file).is_ok(),
            "plan dir writes must be allowed under ReadOnly"
        );

        // Every other write is still blocked.
        let elsewhere = tmp.join("src.rs");
        let res = sb.check_write(&elsewhere);
        let err = res.unwrap_err();
        assert!(
            err.contains("plan mode"),
            "error should hint plan mode, got: {err}"
        );

        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn read_only_plans_exception_only_within_workspace() {
        // A plans dir OUTSIDE the workspace must not be writable even though
        // it's named `.dtcloud-code/plans` — the exception is scoped to the
        // workspace root, matching OpenCode's relative-path Ruleset.
        let tmp = std::env::temp_dir().join("dtcloud_sb_plan_scope");
        let other = std::env::temp_dir().join("dtcloud_sb_plan_other");
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::create_dir_all(other.join(".dtcloud-code").join("plans")).unwrap();
        let sb = sandbox_in(&tmp).with_mode(SandboxMode::ReadOnly);
        let outside_plan = other.join(".dtcloud-code").join("plans").join("x.md");
        let res = sb.check_write(&outside_plan);
        assert!(
            res.is_err(),
            "plans dir outside workspace must not be writable"
        );
        std::fs::remove_dir_all(&tmp).ok();
        std::fs::remove_dir_all(&other).ok();
    }

    ///档B 軅量 regression:plan mode (ReadOnly) 放行只读 `explore` 子代理对标
    /// OpenCode plan-mode workflow Phase 1,其余 role 仍拒对标 `task.general: deny`。
    ///档A 全拒子代理过严,档B 放行 explore 解锁 Phase 1 探查。
    #[test]
    fn read_only_allows_explore_subagent_but_blocks_other_roles() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_plan_explore");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp).with_mode(SandboxMode::ReadOnly);
        // explore role 放行对标 OpenCode Phase 1
        assert!(
            sb.allow_subagent_role("explore"),
            "ReadOnly must allow 'explore' subagent (档B Phase 1)"
        );
        // 大小写无关
        assert!(
            sb.allow_subagent_role("EXPLORE"),
            "allow_subagent_role is case-insensitive"
        );
        // general 子代理全模式放行（depth budget 控制嵌套）
        assert!(
            sb.allow_subagent_role("general"),
            "general must be allowed in all modes"
        );
        assert!(
            !sb.allow_subagent_role("scout"),
            "ReadOnly must deny 'scout' subagent"
        );
        assert!(
            !sb.allow_subagent_role("reviewer"),
            "ReadOnly must deny 'reviewer' subagent"
        );
        assert!(!sb.allow_subagent_role(""), "empty role must be denied");
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// regression:非 ReadOnly 模式下 general 放行（depth budget 控制），explore 仍拒。
    #[test]
    fn non_read_only_modes_allow_general_but_deny_explore() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_no_explore");
        std::fs::create_dir_all(&tmp).unwrap();
        for mode in [SandboxMode::WorkspaceWrite, SandboxMode::DangerFullAccess] {
            let sb = sandbox_in(&tmp).with_mode(mode);
            assert!(
                !sb.allow_subagent_role("explore"),
                "{mode:?} must not allow explore via this hook (depth budget governs)"
            );
            assert!(
                sb.allow_subagent_role("general"),
                "{mode:?} must allow general subagent"
            );
        }
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn danger_full_access_allows_outside_workspace() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_danger");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp).with_mode(SandboxMode::DangerFullAccess);
        // Even /etc/passwd is allowed at the sandbox layer (the OS still owns
        // real enforcement; this is intentional for container/VM use).
        assert!(sb.check_write(Path::new("/etc/passwd")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn workspace_write_protects_dotgit_even_inside_workspace() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_git");
        let git_dir = tmp.join(".git");
        std::fs::create_dir_all(&git_dir).unwrap();
        let sb = sandbox_in(&tmp); // default WorkspaceWrite
                                   // A write inside .git/ must be rejected even though .git/ is inside
                                   // the workspace root.
        let res = sb.check_write(&git_dir.join("config"));
        assert!(res.is_err(), ".git must be read-only: {res:?}");
        assert!(
            res.unwrap_err().contains("read-only"),
            "error should explain the protection"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn workspace_write_protects_nested_dotgit_path() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_git2");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        // A non-existent path whose components include `.git`.
        let res = sb.check_write(&tmp.join("subdir/.git/refs/heads/main"));
        assert!(res.is_err(), "nested .git path must be blocked: {res:?}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn workspace_write_protects_codex_peer_agent_metadata() {
        // Codex parity: `.agents` and `.codex` are peer-agent config dirs and
        // must stay read-only under WorkspaceWrite, exactly like `.git`.
        let tmp = std::env::temp_dir().join("dtcloud_sb_codex");
        for dir in [".agents", ".codex"] {
            std::fs::create_dir_all(tmp.join(dir)).unwrap();
        }
        let sb = sandbox_in(&tmp);
        for dir in [".agents", ".codex"] {
            let res = sb.check_write(&tmp.join(dir).join("config.json"));
            assert!(
                res.is_err(),
                "{dir} must be read-only under WorkspaceWrite: {res:?}"
            );
            assert!(
                res.unwrap_err().contains("read-only"),
                "{dir} protection error should explain read-only"
            );
        }
        // Nested path whose components include `.agents` (even if it doesn't
        // physically exist yet) is also blocked.
        let res = sb.check_write(&tmp.join("subdir/.agents/prefs.json"));
        assert!(res.is_err(), "nested .agents path must be blocked: {res:?}");
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn workspace_write_allows_normal_files() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_ok");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        assert!(sb.check_write(&tmp.join("src/main.rs")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    // --- per-path ACL (Codex default_read_only_subpaths_for_writable_root) ---

    #[test]
    fn read_only_path_blocks_write_inside_workspace() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_acl_file");
        std::fs::create_dir_all(&tmp).unwrap();
        let lockfile = tmp.join("Cargo.lock");
        std::fs::write(&lockfile, "# lock").unwrap();
        let sb = Sandbox {
            workspace_root: tmp.canonicalize().map(|p| strip_verbatim(&p)).unwrap(),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
            read_only_paths: vec![lockfile.canonicalize().map(|p| strip_verbatim(&p)).unwrap()],
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        };
        let res = sb.check_write(&lockfile);
        assert!(res.is_err(), "Cargo.lock must be read-only: {res:?}");
        assert!(res.unwrap_err().contains("read-only"));
        // A sibling file is still writable.
        assert!(sb.check_write(&tmp.join("src/main.rs")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn read_only_dir_blocks_all_descendants() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_acl_dir");
        let target = tmp.join("target");
        std::fs::create_dir_all(&target).unwrap();
        let sb = Sandbox {
            workspace_root: tmp.canonicalize().map(|p| strip_verbatim(&p)).unwrap(),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
            read_only_paths: vec![target.canonicalize().map(|p| strip_verbatim(&p)).unwrap()],
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        };
        // A nested file under target/ must be blocked.
        let res = sb.check_write(&target.join("debug/app"));
        assert!(res.is_err(), "target/ subtree must be read-only: {res:?}");
        // A file outside target/ is fine.
        assert!(sb.check_write(&tmp.join("Cargo.toml")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn read_only_path_via_from_config_normalizes() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_acl_cfg");
        std::fs::create_dir_all(&tmp).unwrap();
        let rel = "vendor/dep.rs";
        let abs = tmp.join(rel);
        std::fs::create_dir_all(abs.parent().unwrap()).unwrap();
        std::fs::write(&abs, "").unwrap();
        // Pass an absolute path; from_config canonicalizes it.
        let sb = Sandbox::from_config(
            tmp.to_str().unwrap(),
            &[],
            &[],
            &[abs.to_string_lossy().to_string()],
        )
        .with_mode(SandboxMode::WorkspaceWrite);
        let res = sb.check_write(&abs);
        assert!(
            res.is_err(),
            "read_only_paths via config must block: {res:?}"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn read_only_path_inside_allow_write_still_blocks() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_acl_extra");
        std::fs::create_dir_all(&tmp).unwrap();
        let protected = tmp.join("do-not-touch");
        std::fs::create_dir_all(&protected).unwrap();
        // tmp is an extra allow_write dir (outside any workspace root) but
        // protected/ is pinned read-only inside it.
        let sb = Sandbox {
            workspace_root: tmp.join("nonexistent-workspace"),
            allow_write: vec![tmp.canonicalize().unwrap()],
            forbid_read: Vec::new(),
            read_only_paths: vec![protected.canonicalize().unwrap()],
            writable_roots: Vec::new(),
            deny_paths: Vec::new(),
            mode: SandboxMode::WorkspaceWrite,
        };
        assert!(sb.check_write(&tmp.join("ok.txt")).is_ok());
        assert!(sb.check_write(&protected.join("x")).is_err());
        std::fs::remove_dir_all(&tmp).ok();
    }

    // --- FileSystemAccessMode::Deny + WritableRoot per-root ACL ---

    #[test]
    fn deny_paths_block_write_and_read_in_workspace_mode() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_deny");
        let ssh = tmp.join(".ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let sb = sandbox_in(&tmp).with_deny_paths(vec![ssh.clone()]);
        // WorkspaceWrite 下：deny 路径写被拒（即使在工作区内）。
        let res = sb.check_write(&ssh.join("id_rsa"));
        assert!(res.is_err(), "deny_paths must block writes: {res:?}");
        assert!(res.unwrap_err().contains("deny_paths"));
        // 读也被拒（FileSystemAccessMode::Deny 语义）。
        assert!(sb.check_read(&ssh.join("id_rsa")).is_err());
        // 邻近路径不受影响。
        assert!(sb.check_write(&tmp.join("src/main.rs")).is_ok());
        assert!(sb.check_read(&tmp.join("src/main.rs")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn deny_paths_win_even_under_danger_full_access() {
        // 显式 deny 优先于粗粒度 preset：DangerFullAccess 也不放行。
        let tmp = std::env::temp_dir().join("dtcloud_sb_deny_danger");
        let keys = tmp.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        let sb = sandbox_in(&tmp)
            .with_mode(SandboxMode::DangerFullAccess)
            .with_deny_paths(vec![keys.clone()]);
        assert!(sb.check_write(&keys.join("prod.pem")).is_err());
        assert!(sb.check_read(&keys.join("prod.pem")).is_err());
        // DangerFullAccess 下其它路径仍全放行。
        assert!(sb.check_write(&tmp.join("anything")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn writable_root_grants_write_inside_root_only() {
        let ws = std::env::temp_dir().join("dtcloud_sb_wr_ws");
        let extra = std::env::temp_dir().join("dtcloud_sb_wr_extra");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&extra).unwrap();
        let sb =
            sandbox_in(&ws).with_writable_roots(vec![WritableRoot::new(extra.clone(), vec![])]);
        // root 内可写。
        assert!(sb.check_write(&extra.join("out.txt")).is_ok());
        // root 外（且不在 workspace）仍拒。
        assert!(sb.check_write(Path::new("/etc/passwd")).is_err());
        std::fs::remove_dir_all(&ws).ok();
        std::fs::remove_dir_all(&extra).ok();
    }

    #[test]
    fn writable_root_read_only_subpath_blocks_write() {
        // Per-root ACL：root 内可写，但其 read_only_subpaths 不可写。
        let ws = std::env::temp_dir().join("dtcloud_sb_wr_acl_ws");
        let extra = std::env::temp_dir().join("dtcloud_sb_wr_acl_extra");
        let pinned = extra.join("vendor");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&pinned).unwrap();
        let sb = sandbox_in(&ws)
            .with_writable_roots(vec![WritableRoot::new(extra.clone(), vec![pinned.clone()])]);
        assert!(sb.check_write(&extra.join("src/lib.rs")).is_ok());
        let res = sb.check_write(&pinned.join("dep.rs"));
        assert!(
            res.is_err(),
            "per-root read-only subpath must block: {res:?}"
        );
        assert!(res.unwrap_err().contains("read-only"));
        // 同一 subpath 若位于另一个 root 之外则不受此 ACL 约束（ACL 是 per-root 的）。
        assert!(sb.check_write(&ws.join("vendor/dep.rs")).is_ok());
        std::fs::remove_dir_all(&ws).ok();
        std::fs::remove_dir_all(&extra).ok();
    }

    #[test]
    fn writable_root_normalizes_dotdot_escape() {
        let ws = std::env::temp_dir().join("dtcloud_sb_wr_norm");
        std::fs::create_dir_all(&ws).unwrap();
        // root 路径含 `..`：必须在构造时被归一化，不能逃逸。
        let tricky = ws.join("a").join("..");
        let root = WritableRoot::new(tricky, vec![]);
        assert_eq!(root.root, ws.canonicalize().unwrap());
        std::fs::remove_dir_all(&ws).ok();
    }
}
