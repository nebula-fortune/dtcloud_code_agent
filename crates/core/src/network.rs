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

use crate::error::{CoreError, Result};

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

/// dispatch 与 codemode 嵌套调用共用的出站检查：`bash`/`shell` 嗅探整条
/// 命令行，带 `url`/`urls` 参数的工具逐个过 `check_url`（标量与数组都
/// 认），其余工具放行。函数体自 `Agent::check_network` 原样提取（行为
/// 不变），两条调用链必须同源（RFC batch7 §4.2）。
pub(crate) fn check_tool_egress(
    sandbox: &dyn NetworkSandbox,
    tool_name: &str,
    args: &serde_json::Value,
) -> Result<()> {
    // `bash` / shell commands: sniff the whole command line.
    if tool_name.eq_ignore_ascii_case("bash") || tool_name.eq_ignore_ascii_case("shell") {
        if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
            if let Err(reason) = sandbox.check_command(cmd) {
                return Err(CoreError::ToolError(format!(
                    "Network sandbox denied command: {reason}"
                )));
            }
        }
        return Ok(());
    }

    // URL-carrying tools: gather from known keys (`url`, plus the
    // `web_fetch`/`web_search` shapes). Some tools use an array of URLs;
    // handle both scalar and array.
    const URL_KEYS: [&str; 2] = ["url", "urls"];
    let obj = match args.as_object() {
        Some(o) => o,
        None => return Ok(()),
    };

    for key in URL_KEYS {
        let value = match obj.get(key) {
            Some(v) => v,
            None => continue,
        };
        // Scalar string.
        if let Some(s) = value.as_str() {
            if let Err(reason) = sandbox.check_url(s) {
                return Err(CoreError::ToolError(format!(
                    "Network sandbox denied {s}: {reason}"
                )));
            }
            continue;
        }
        // Array of strings.
        if let Some(arr) = value.as_array() {
            for v in arr {
                if let Some(s) = v.as_str() {
                    if let Err(reason) = sandbox.check_url(s) {
                        return Err(CoreError::ToolError(format!(
                            "Network sandbox denied {s}: {reason}"
                        )));
                    }
                }
            }
        }
    }

    Ok(())
}
