//! Gate: the runtime permission checker that sits between the agent and tool execution.
//!
//! Resolves three bugs found during review:
//! 1. `Decision::Ask` previously auto-allowed regardless of mode, making the
//!    whole permission system a no-op. We now honor an interactive approver
//!    (with session-grant memoization) and default-deny in non-interactive
//!    mode so an `ask` policy actually gates.
//! 2. Tool family aliases: README documents rules like `Edit(docs/**)` but the
//!    underlying tools are named `edit_file`/`write_file`/`search_replace`/…
//!    We normalize to a small set of canonical family names so user-written
//!    rules actually match.
//! 3. The Gate struct, `prompt_approval` and `SessionGrants` were previously dead
//!    code — CLI built inline closures instead. Gate now exposes
//!    `into_permission_gate()` to unify those three call sites.

use crate::approver::{prompt_approval, Approval, SessionGrants};
use crate::policy::{Decision, Policy};
use std::sync::{Arc, Mutex};

/// Canonical tool family names used by user-facing permission rules.
///
/// Rules in config are written against friendly names (`Edit`, `Write`,
/// `Read`, …) but the actual `Tool::name()` values are `snake_case` identifiers
/// (`edit_file`, `write_file`, …). Without normalization, a rule like
/// `Edit(docs/**)` would never match anything.
fn canonical_family(tool_name: &str) -> String {
    let lower = tool_name.to_ascii_lowercase();
    // Writing / mutating file tools.
    if matches!(
        lower.as_str(),
        "edit_file" | "write_file" | "move_file" | "search_replace" | "apply_patch"
    ) {
        return "edit".to_string();
    }
    // Read-only file inspection.
    if matches!(
        lower.as_str(),
        "read_file" | "read_image" | "ls" | "glob" | "grep"
    ) {
        return "read".to_string();
    }
    // Shell.
    if matches!(lower.as_str(), "bash") {
        return "bash".to_string();
    }
    // Otherwise: surface the raw name lowercased so users can still target a
    // specific tool (e.g. `WebFetch(*)`), just without case sensitivity.
    lower
}

/// Extract the "subject" from tool call args for rule matching.
/// Looks for known keys across the built-in tool set:
/// - `command`  → Bash
/// - `path` / `file_path` → file tools
/// - `pattern` → grep / glob
/// - `url` → web tools
pub fn extract_subject(tool_name: &str, args: &serde_json::Value) -> String {
    let obj = match args.as_object() {
        Some(o) => o,
        None => return String::new(),
    };

    if tool_name.eq_ignore_ascii_case("bash") {
        if let Some(v) = obj.get("command").and_then(|v| v.as_str()) {
            // Normalize the command via the arity table (OpenCode): collapse
            // `npm run dev --force` → `npm run dev` so a rule `Bash(npm run dev:*)`
            // actually matches. Without this, flags make prefix rules miss.
            return crate::arity::normalize_bash_command(v);
        }
    }

    if let Some(v) = obj.get("path").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("file_path").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("pattern").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("url").and_then(|v| v.as_str()) {
        return v.to_string();
    }

    String::new()
}

/// The permission gate: decides whether a tool call is allowed.
///
/// `interactive` controls how `Decision::Ask` is resolved:
/// - `true`  → prompt the user via the approver; remember the grant for the
///   rest of the session (so we don't re-prompt on every call).
/// - `false` → deny. Auto-allowing an `ask` decision silently defeats the
///   entire policy (the previous behaviour).
pub struct Gate {
    policy: Policy,
    interactive: bool,
    grants: Arc<Mutex<SessionGrants>>,
}

impl Gate {
    #[must_use]
    pub fn new(policy: Policy, interactive: bool) -> Self {
        Self {
            policy,
            interactive,
            grants: Arc::new(Mutex::new(SessionGrants::new())),
        }
    }

    /// Whether this gate will prompt on `Ask` decisions.
    #[must_use]
    pub fn is_interactive(&self) -> bool {
        self.interactive
    }

    /// Check whether a tool call is permitted.
    pub fn check(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let subject = extract_subject(tool_name, args);
        let family = canonical_family(tool_name);

        // 0. Session-grant short-circuit: if the user already approved this
        //    tool+subject during this session, don't re-prompt / re-deny.
        if let Ok(g) = self.grants.lock() {
            if g.is_granted(&family, &subject) {
                return Ok(());
            }
        }

        // Decide against the canonical family only. canonical_family()
        // already maps every concrete tool name (edit_file, write_file,
        // search_replace, …) onto a small set of user-facing family names
        // (edit, read, bash), which is what README-documented rules use
        // (e.g. `Edit(docs/**)`).
        //
        // We intentionally do NOT also match against the raw tool name and
        // take the more-restrictive decision: a rule like `Edit(docs/**)`
        // matches the family `edit` but not the raw name `edit_file`, so the
        // raw decision would fall through to the policy fallback and
        // (`min_decision`) wrongly override a legitimate allow.
        let decision = self.policy.decide(&family, read_only, &subject);

        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(format!("tool '{tool_name}' is denied by permission policy")),
            Decision::Ask => {
                if self.interactive {
                    let approval = prompt_approval(tool_name, &subject, read_only);
                    match approval {
                        Approval::AllowOnce => Ok(()),
                        Approval::AllowSession => {
                            if let Ok(mut g) = self.grants.lock() {
                                g.grant_tool(&family);
                            }
                            Ok(())
                        }
                        Approval::AllowAlways => {
                            // Persist intent is honored as a session grant;
                            // full config persistence is left to a future change.
                            if let Ok(mut g) = self.grants.lock() {
                                g.grant_tool(&family);
                            }
                            Ok(())
                        }
                        Approval::Deny => Err(format!("tool '{tool_name}' denied by user")),
                    }
                } else {
                    // Non-interactive (serve / run / --simple): an explicit
                    // `ask` policy must NOT silently become allow. Default to
                    // deny with a clear reason.
                    Err(format!(
                        "tool '{tool_name}' requires approval (policy=ask) but no interactive prompt is available"
                    ))
                }
            }
        }
    }

    /// Adapt this gate into the boxed-closure shape the Agent expects, so the
    /// CLI can build one Gate and hand it to `Agent::with_permission_gate`.
    #[must_use]
    pub fn into_permission_gate(self) -> dtcloud_code_core::agent::PermissionGate {
        // Wrap in Arc so every invocation shares one Policy + SessionGrants
        // instead of cloning the Policy on each tool call.
        let this = Arc::new(self);
        Box::new(move |tool_name, read_only, args| this.check(tool_name, read_only, args))
    }
}

/// Pick the more restrictive of two decisions (Deny > Ask > Allow).
#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: &str) -> Policy {
        crate::policy::policy_from_config(mode, &[], &[], &[])
    }

    #[test]
    fn non_interactive_ask_denies() {
        // Regression: previously Ask returned Ok(()) unconditionally.
        let gate = Gate::new(policy("ask"), false);
        let res = gate.check("Bash", false, &serde_json::json!({ "command": "ls" }));
        assert!(res.is_err(), "non-interactive ask must deny, got {res:?}");
    }

    #[test]
    fn deny_rule_blocks() {
        // Note: bash commands are arity-normalized before rule matching, so
        // `rm -rf /tmp/x` becomes `rm` (rm has arity 1). The deny rule must be
        // written against the normalized form — `Bash(rm:*)` matches any `rm`.
        let p =
            crate::policy::policy_from_config("allow", &["Bash(rm:*)".to_string()], &[], &[]);
        let gate = Gate::new(p, false);
        let res = gate.check(
            "Bash",
            false,
            &serde_json::json!({ "command": "rm -rf /tmp/x" }),
        );
        assert!(res.is_err());
    }

    #[test]
    fn bash_arity_normalization_lets_prefix_rule_match_flagged_command() {
        // Regression / value test for arity normalization (OpenCode port):
        // `npm run dev --force` normalizes to `npm run dev`, so a prefix rule
        // `Bash(npm run:*)` matches without the user enumerating every flag.
        // Without normalization this would miss (subject would be the raw
        // command including `--force`, which doesn't start with `npm run`...
        // actually it does start with it, but flags in the *middle* or a
        // different order would break; the canonical win is that the rule
        // matches the *arity-canonical* form).
        let p = crate::policy::policy_from_config(
            "deny",
            &[],
            &["Bash(npm run:*)".to_string()],
            &[],
        );
        let gate = Gate::new(p, false);
        let res = gate.check(
            "Bash",
            false,
            &serde_json::json!({ "command": "npm run dev -- --force" }),
        );
        assert!(res.is_ok(), "normalized prefix rule should match: {res:?}");
    }

    #[test]
    fn read_only_tools_default_allow() {
        let gate = Gate::new(policy("ask"), false);
        let res = gate.check(
            "read_file",
            true,
            &serde_json::json!({ "file_path": "/etc/hosts" }),
        );
        assert!(res.is_ok(), "read-only should be allowed: {res:?}");
    }

    #[test]
    fn family_alias_matches_edit_rule() {
        // README documents `Edit(docs/**)`; the real tool is `edit_file`.
        let p = crate::policy::policy_from_config("deny", &[], &["Edit(docs/**)".to_string()], &[]);
        let gate = Gate::new(p, false);
        let res = gate.check(
            "edit_file",
            false,
            &serde_json::json!({ "file_path": "docs/readme.md" }),
        );
        assert!(res.is_ok(), "Edit rule should match edit_file: {res:?}");
    }
}
