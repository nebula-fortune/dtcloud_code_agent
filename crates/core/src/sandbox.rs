//! File-sandbox abstraction (dependency-inversion seam).
//!
//! `Agent` lives in `core`, the concrete `Sandbox` lives in `permission`, and
//! `permission` depends on `core` — so `core` cannot name the concrete type.
//! Mirroring the existing `PermissionGate = Box<dyn Fn>` pattern, we define a
//! trait here that the concrete `Sandbox` implements; the agent holds an
//! `Option<Arc<dyn FileSandbox>>` and checks every file-touching tool against
//! it before dispatching.

use std::path::Path;

/// A file-access sandbox: decides whether a path may be read or written.
///
/// Implementations live outside `core` (e.g. `dtcloud_code_permission::Sandbox`)
/// and are injected via `Agent::with_sandbox`. Both methods return `Ok(())` when
/// the access is permitted and `Err(reason)` when it must be blocked; the agent
/// surfaces the reason to the model as a `ToolError`.
pub trait FileSandbox: Send + Sync {
    /// Check whether a path may be written.
    fn check_write(&self, path: &Path) -> std::result::Result<(), String>;

    /// Check whether a path may be read.
    fn check_read(&self, path: &Path) -> std::result::Result<(), String>;

    /// Whether this sandbox is in plan (read-only) mode — the agent uses this
    /// to refuse sub-agent spawns under plan mode (对标 OpenCode `task.general:
    /// deny` in plan agent's Ruleset). Default `false`; the concrete `Sandbox`
    /// overrides it when `mode == ReadOnly`.
    fn is_plan_mode(&self) -> bool {
        false
    }
}
