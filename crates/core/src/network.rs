//! Network-sandbox abstraction (dependency-inversion seam).
//!
//! Symmetric with [`crate::sandbox::FileSandbox`]. The agent holds an
//! `Option<Arc<dyn NetworkSandbox>>` and consults it before dispatching any
//! tool that can open an outbound connection:
//!
//! - Tools carrying a `url` argument (`web_fetch`, `web_search`) → [`check_url`]
//! - The `bash` tool → [`check_command`] (sniffs the shell line for known
//!   network clients — `curl`, `wget`, `ssh`, `scp`, `git clone`, … — and
//!   matches the host they target)
//!
//! Implementations live outside `core` (e.g.
//! `dtcloud_code_permission::NetworkPolicy`) and are injected via
//! `Agent::with_network_sandbox`. Returning `Ok(())` permits the call;
//! `Err(reason)` blocks it and the agent surfaces the reason to the model as
//! a `ToolError`.
//!
//! This mirrors Codex's `NetworkSandboxPolicy` (Restricted/Enabled) +
//! `NetworkApprovalContext{host, protocol}`: an independent network axis that
//! the file-only [`crate::sandbox::FileSandbox`] does not cover.
//!
//! [`check_url`]: NetworkSandbox::check_url
//! [`check_command`]: NetworkSandbox::check_command

/// A network-egress sandbox: decides whether an outbound connection may be
/// opened.
///
/// Both methods return `Ok(())` when permitted and `Err(reason)` when blocked.
pub trait NetworkSandbox: Send + Sync {
    /// Check whether a URL (with scheme + host) may be requested. Called for
    /// every tool that carries a `url` argument. Implementations typically
    /// match the scheme against an allow-list and the host against a glob
    /// pattern set.
    fn check_url(&self, url: &str) -> std::result::Result<(), String>;

    /// Check whether a shell command may open an outbound connection.
    /// Implementations sniff the command line for known network clients
    /// (`curl`, `wget`, `ssh`, `scp`, `rsync`, `nc`, `git clone`, `ftp`,
    /// `telnet`, `pip`/`npm`/`cargo`/`go` `install`, …) and match each
    /// detected target host against the policy. Commands that carry no
    /// network-relevant token return `Ok(())`.
    fn check_command(&self, command: &str) -> std::result::Result<(), String>;
}
