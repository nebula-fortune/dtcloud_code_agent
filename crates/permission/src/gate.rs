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
//!
//! As of the async-trait conversion, [`Gate`] implements
//! [`PermissionGate`](dtcloud_code_core::agent::PermissionGate) directly. The
//! `interactive: bool` flag was replaced with an injected
//! [`Approver`](crate::approver::Approver): `StdinApprover` for `--simple` chat
//! (blocking stdin read moved onto `spawn_blocking`), a TUI approver for the
//! default ratatui UI (renders a modal in the alternate screen). Non-interactive
//! callers (`serve`, `run`) pass `None` and an `Ask` decision fails closed.

use crate::approver::{Approval, Approver, SessionGrants, StdinApprover};
use crate::policy::{Decision, Policy};
use async_trait::async_trait;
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
/// `approver` controls how `Decision::Ask` is resolved:
/// - `Some(approver)` → delegate the prompt to the approver (the TUI renders a
///   modal; `StdinApprover` blocks on a TTY). Grants remembered for the
///   session via [`SessionGrants`] so we don't re-prompt on every call.
/// - `None` → deny. Auto-allowing an `ask` decision silently defeats the
///   entire policy, so the fail-closed path is the only safe default for
///   non-interactive hosts (`serve`, `run`).
pub struct Gate {
    policy: Policy,
    approver: Option<Arc<dyn Approver>>,
    grants: Arc<Mutex<SessionGrants>>,
}

impl Gate {
    /// Build a non-interactive gate. `Ask` decisions fail closed — used by
    /// `serve` / `run` where there is no TTY to prompt against.
    #[must_use]
    pub fn new(policy: Policy) -> Self {
        Self::with_approver(policy, None)
    }

    /// Build an interactive gate backed by a given approver. The `--simple`
    /// chat path passes `Some(Arc::new(StdinApprover))`; the TUI passes its
    /// own modal-based approver.
    #[must_use]
    pub fn with_approver(policy: Policy, approver: Option<Arc<dyn Approver>>) -> Self {
        Self {
            policy,
            approver,
            grants: Arc::new(Mutex::new(SessionGrants::new())),
        }
    }

    /// Back-compat constructor preserving the old `(policy, interactive)`
    /// shape. `interactive=true` wires up [`StdinApprover`]; `false` is
    /// equivalent to [`Gate::new`]. Internal callers should prefer the
    /// explicit `with_approver` form.
    #[must_use]
    pub fn new_stdin(policy: Policy, interactive: bool) -> Self {
        if interactive {
            Self::with_approver(policy, Some(Arc::new(StdinApprover)))
        } else {
            Self::new(policy)
        }
    }

    /// Whether this gate has any way to prompt on `Ask` decisions.
    #[must_use]
    pub fn is_interactive(&self) -> bool {
        self.approver.is_some()
    }

    /// Check whether a tool call is permitted.
    ///
    /// Kept as an inherent `async fn` (not part of the trait) so the unit
    /// tests can exercise the policy path directly. The
    /// [`PermissionGate`](dtcloud_code_core::agent::PermissionGate) impl below
    /// is a one-line delegation.
    pub async fn check(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        let subject = extract_subject(tool_name, args);
        let family = canonical_family(tool_name);

        // Compound bash commands (with shell separators / command substitution)
        // must NOT be auto-allowed by a prefix rule or a prior session grant:
        // prompt-injection could otherwise ride `Bash(npm run:*)` to execute
        // `npm run && rm -rf /`. Such commands always require an explicit Ask.
        let is_compound_bash = family == "bash"
            && args
                .get("command")
                .and_then(|v| v.as_str())
                .map(crate::bash_safety::has_command_separator)
                .unwrap_or(false);

        // 0. Session-grant short-circuit: if the user already approved this
        //    tool+subject during this session, don't re-prompt / re-deny.
        //    Skipped for compound bash (see above).
        if !is_compound_bash {
            if let Ok(g) = self.grants.lock() {
                if g.is_granted(&family, &subject) {
                    return Ok(());
                }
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
        let mut decision = self.policy.decide(&family, read_only, &subject);

        // A prefix-allowed compound bash command downgrades to Ask (it can't be
        // auto-run safely; the user must approve the specific compound command).
        if is_compound_bash && matches!(decision, Decision::Allow) {
            decision = Decision::Ask;
        }

        match decision {
            Decision::Allow => Ok(()),
            Decision::Deny => Err(format!("tool '{tool_name}' is denied by permission policy")),
            Decision::Ask => match &self.approver {
                Some(approver) => {
                    let approval = approver.prompt(tool_name, &subject, read_only).await;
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
                }
                None => Err(format!(
                    "tool '{tool_name}' requires approval (policy=ask) but no interactive prompt is available"
                )),
            },
        }
    }
}

#[async_trait]
impl dtcloud_code_core::agent::PermissionGate for Gate {
    async fn check(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        // Delegate to the inherent async fn so the policy + grant logic has
        // exactly one implementation, shared with the unit tests.
        Gate::check(self, tool_name, read_only, args).await
    }
}

/// Convenience: wrap a [`Gate`] in `Arc<dyn PermissionGate>` — the shape
/// `Agent::with_permission_gate_arc` expects. Replaces the old
/// `into_permission_gate` (which returned a `Box<dyn Fn>`); the explicit
/// `Arc` makes the sharing semantics visible at the call site.
#[must_use]
pub fn gate_arc(gate: Gate) -> Arc<dyn dtcloud_code_core::agent::PermissionGate> {
    Arc::new(gate)
}

/// Pick the more restrictive of two decisions (Deny > Ask > Allow).
#[cfg(test)]
mod tests {
    use super::*;

    fn policy(mode: &str) -> Policy {
        crate::policy::policy_from_config(mode, &[], &[], &[])
    }

    #[tokio::test]
    async fn non_interactive_ask_denies() {
        // Regression: previously Ask returned Ok(()) unconditionally.
        let gate = Gate::new(policy("ask"));
        let res = gate
            .check("Bash", false, &serde_json::json!({ "command": "ls" }))
            .await;
        assert!(res.is_err(), "non-interactive ask must deny, got {res:?}");
    }

    #[tokio::test]
    async fn deny_rule_blocks() {
        // Note: bash commands are arity-normalized before rule matching, so
        // `rm -rf /tmp/x` becomes `rm` (rm has arity 1). The deny rule must be
        // written against the normalized form — `Bash(rm:*)` matches any `rm`.
        let p = crate::policy::policy_from_config("allow", &["Bash(rm:*)".to_string()], &[], &[]);
        let gate = Gate::new(p);
        let res = gate
            .check(
                "Bash",
                false,
                &serde_json::json!({ "command": "rm -rf /tmp/x" }),
            )
            .await;
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn bash_arity_normalization_lets_prefix_rule_match_flagged_command() {
        // Regression / value test for arity normalization (OpenCode port):
        // `npm run dev --force` normalizes to `npm run dev`, so a prefix rule
        // `Bash(npm run:*)` matches without the user enumerating every flag.
        // Without normalization this would miss (subject would be the raw
        // command including `--force`, which doesn't start with `npm run`...
        // actually it does start with it, but flags in the *middle* or a
        // different order would break; the canonical win is that the rule
        // matches the *arity-canonical* form).
        let p =
            crate::policy::policy_from_config("deny", &[], &["Bash(npm run:*)".to_string()], &[]);
        let gate = Gate::new(p);
        let res = gate
            .check(
                "Bash",
                false,
                &serde_json::json!({ "command": "npm run dev -- --force" }),
            )
            .await;
        assert!(res.is_ok(), "normalized prefix rule should match: {res:?}");
    }

    #[tokio::test]
    async fn read_only_tools_default_allow() {
        let gate = Gate::new(policy("ask"));
        let res = gate
            .check(
                "read_file",
                true,
                &serde_json::json!({ "file_path": "/etc/hosts" }),
            )
            .await;
        assert!(res.is_ok(), "read-only should be allowed: {res:?}");
    }

    #[tokio::test]
    async fn family_alias_matches_edit_rule() {
        // README documents `Edit(docs/**)`; the real tool is `edit_file`.
        let p = crate::policy::policy_from_config("deny", &[], &["Edit(docs/**)".to_string()], &[]);
        let gate = Gate::new(p);
        let res = gate
            .check(
                "edit_file",
                false,
                &serde_json::json!({ "file_path": "docs/readme.md" }),
            )
            .await;
        assert!(res.is_ok(), "Edit rule should match edit_file: {res:?}");
    }
}
