//! Gate: the runtime permission checker that sits between the agent and tool execution.

use crate::policy::{Decision, Policy};
use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

/// Extract the "subject" from tool call args for rule matching.
/// Looks for known keys: "command" (bash), "path"/"file_path" (file tools), "pattern" (grep/glob).
fn extract_subject(tool_name: &str, args: &serde_json::Value) -> String {
    let obj = match args.as_object() {
        Some(o) => o,
        None => return String::new(),
    };

    // Bash: use "command" key.
    if tool_name.eq_ignore_ascii_case("bash") {
        if let Some(v) = obj.get("command").and_then(|v| v.as_str()) {
            return v.to_string();
        }
    }

    // File tools: try "path" then "file_path".
    if let Some(v) = obj.get("path").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("file_path").and_then(|v| v.as_str()) {
        return v.to_string();
    }

    // Search tools: "pattern".
    if let Some(v) = obj.get("pattern").and_then(|v| v.as_str()) {
        return v.to_string();
    }

    String::new()
}

/// The permission gate: decides whether a tool call is allowed.
pub struct Gate {
    policy: Policy,
    /// Whether we're in interactive mode (can prompt the user).
    interactive: bool,
}

impl Gate {
    pub fn new(policy: Policy, interactive: bool) -> Self {
        Self { policy, interactive }
    }

    /// Check whether a tool call is permitted.
    /// Returns Ok(()) if allowed, Err with reason if denied.
    /// For Ask decisions: in interactive mode we'd prompt (TODO: TUI),
    /// in non-interactive mode we auto-allow (preserving autonomous behavior).
    pub fn check(
        &self,
        tool: &Arc<dyn Tool>,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let subject = extract_subject(tool.name(), args);
        let decision = self.policy.decide(tool.name(), tool.read_only(), &subject);

        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(format!("tool '{}' is denied by permission policy", tool.name())),
            Decision::Ask => {
                if self.interactive {
                    // TODO: prompt the user via TUI.
                    // For now, auto-allow in interactive mode too (M4 will add real prompting).
                    Ok(())
                } else {
                    // Non-interactive: auto-allow to preserve autonomous behavior.
                    Ok(())
                }
            }
        }
    }
}
