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

/// `AllowAlways` 持久化 hook 的共享类型（避免 clippy::type_complexity）。
pub type PersistHook = Arc<dyn Fn(&str) + Send + Sync>;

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
    /// Called when the user picks "始终允许" (`Approval::AllowAlways`) with the
    /// rule string to persist (e.g. `Bash(npm test:*)`). Wired by the CLI to
    /// append the rule to `[permissions].allow` in the user config file;
    /// `None` (tests, non-interactive hosts) = session-only grant.
    persist_hook: Option<PersistHook>,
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
            persist_hook: None,
        }
    }

    /// Attach a hook invoked with the rule string when the user chooses
    /// `AllowAlways` (对标 Codex `ExecPolicyAmendment` 的持久化语义).
    #[must_use]
    pub fn with_persist_hook(mut self, hook: PersistHook) -> Self {
        self.persist_hook = Some(hook);
        self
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

        // 危险模式降级（关键安全层）：即便用户的 prefix allow 规则让某命令
        // 通过（如 `Bash(rm:*)`），单条命令本身若命中危险黑名单（rm -rf ~、
        // cat ~/.ssh/id_*、curl | sh、git push -f 等），也必须降级为 Ask——
        // 用户每次都要在交互 prompt 中显式批准，避免 prompt-injection 一次
        // 提权永久生效。详见 `dangerous_commands::check_dangerous`。
        if matches!(decision, Decision::Allow) && family == "bash" {
            if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
                if let Some(dm) = crate::dangerous_commands::check_dangerous(cmd) {
                    tracing::warn!(
                        pattern = dm.pattern_id,
                        reason = dm.reason,
                        "bash command hit dangerous pattern; downgrading Allow to Ask"
                    );
                    decision = Decision::Ask;
                }
            }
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
                            // 会话级 amendment：有具体 subject 时只授权该前缀
                            // （如 `npm test` → `npm test --watch` 也放行），
                            // 而不是放开整个 tool family（Codex prefix_rule 语义）。
                            self.grant_for(&family, &subject);
                            Ok(())
                        }
                        Approval::AllowAlways => {
                            self.grant_for(&family, &subject);
                            // 持久化 amendment：交给 CLI 注入的 hook 写入
                            // `[permissions].allow`；未接 hook 时退化为会话授权。
                            if let Some(hook) = &self.persist_hook {
                                hook(&amendment_rule(&family, &subject));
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
    /// Record a session grant for an approved call. With a concrete subject
    /// (bash command / file path) we grant only that prefix; without one we
    /// fall back to a whole-family grant.
    fn grant_for(&self, family: &str, subject: &str) {
        if let Ok(mut g) = self.grants.lock() {
            if subject.is_empty() {
                g.grant_tool(family);
            } else {
                g.grant_subject(subject);
            }
        }
    }
}

/// Build the persistable rule string for an `AllowAlways` amendment.
///
/// bash subjects are already arity-normalized (`npm run dev`), so a prefix
/// rule `Bash(npm run dev:*)` reproduces the session semantics in config.
/// Everything else is an exact specifier against its canonical family.
#[must_use]
pub fn amendment_rule(family: &str, subject: &str) -> String {
    if subject.is_empty() {
        return family.to_string();
    }
    let tool = match family {
        "bash" => "Bash",
        "edit" => "Edit",
        "read" => "Read",
        other => other,
    };
    if family == "bash" {
        format!("{tool}({subject}:*)")
    } else {
        format!("{tool}({subject})")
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

    /// Stub approver that always returns a fixed approval.
    struct FixedApprover(Approval);

    #[async_trait]
    impl Approver for FixedApprover {
        async fn prompt(&self, _tool: &str, _subject: &str, _ro: bool) -> Approval {
            self.0.clone()
        }
    }

    #[tokio::test]
    async fn allow_session_grants_command_prefix_not_whole_family() {
        // ExecPolicyAmendment 语义：批准 `npm test`（会话级）后，
        // `npm test --watch` 放行，但 `rm -rf` 仍须重新询问（ask 失败关闭）。
        let gate = Gate::with_approver(
            policy("ask"),
            Some(Arc::new(FixedApprover(Approval::AllowSession))),
        );
        gate.check("bash", false, &serde_json::json!({ "command": "npm test" }))
            .await
            .expect("first call approved");
        // 同前缀（含 flag 变体）→ 会话授权命中，不再询问。
        // 注意：grant 检查在 approver 之前，换成 Deny approver 无法验证；
        // 直接用非交互 gate 语义：换一批无 approver 的检查走 grant 短路。
        gate.check(
            "bash",
            false,
            &serde_json::json!({ "command": "npm test -- --watch" }),
        )
        .await
        .expect("prefix variant must be session-granted");
        // 不同命令 → 仍会走到 approver（FixedApprover 仍回 AllowSession，
        // 所以这里验证的是 grant 未误命中：换成 Deny approver 的 gate 不行，
        // 改验证 grants 内容）。
        let grants = gate.grants.lock().unwrap();
        assert!(grants.is_granted("bash", "npm test -- --watch"));
        assert!(!grants.is_granted("bash", "rm -rf /tmp/x"));
        assert!(!grants.is_granted("bash", "cargo build"));
    }

    #[tokio::test]
    async fn allow_always_invokes_persist_hook_with_prefix_rule() {
        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let c2 = captured.clone();
        let gate = Gate::with_approver(
            policy("ask"),
            Some(Arc::new(FixedApprover(Approval::AllowAlways))),
        )
        .with_persist_hook(Arc::new(move |rule: &str| {
            c2.lock().unwrap().push(rule.to_string());
        }));
        gate.check(
            "bash",
            false,
            &serde_json::json!({ "command": "cargo build --release" }),
        )
        .await
        .expect("approved");
        let rules = captured.lock().unwrap();
        assert_eq!(rules.len(), 1);
        // arity 归一化后 `cargo build --release` → `cargo build`，
        // 持久化规则必须是前缀形式。
        assert_eq!(rules[0], "Bash(cargo build:*)");
    }

    #[test]
    fn amendment_rule_shapes() {
        assert_eq!(amendment_rule("bash", "npm test"), "Bash(npm test:*)");
        assert_eq!(amendment_rule("edit", "src/main.rs"), "Edit(src/main.rs)");
        assert_eq!(amendment_rule("read", "docs/a.md"), "Read(docs/a.md)");
        assert_eq!(amendment_rule("bash", ""), "bash");
        // 持久化的 bash 规则必须能被 Rule 解析且命中后续带 flag 的命令。
        let r: crate::policy::Rule = amendment_rule("bash", "npm test").parse().unwrap();
        assert!(r.matches("bash", "npm test -- --watch"));
        assert!(!r.matches("bash", "rm"));
    }

    /// 危险模式降级：用户 policy 是 allow + 用户配了 `Bash(rm:*)` allow 规则，
    /// 仍然要求 `rm -rf ~` 等危险命令必须走 Ask（不能被 prefix allow 自动放行）。
    #[tokio::test]
    async fn dangerous_pattern_downgrades_allow_to_ask() {
        use crate::dangerous_commands::check_dangerous;
        // 先单独验证 dangerous_commands 模块本身能识别（不是 gate 的责任）。
        let dm = check_dangerous("rm -rf ~").expect("rm -rf ~ must hit");
        assert_eq!(dm.pattern_id, "rm-rf-home");

        // 然后验证 gate 在 user allow 规则下也会降级到 Ask：用计数 approver
        // 断言"approver 真的被调到了"（如果是 Allow 直放行，approver 不会被调）。
        let approver = std::sync::Arc::new(CountingApprover {
            count: std::sync::Arc::new(std::sync::Mutex::new(0)),
        });
        let gate = Gate::with_approver(
            crate::policy::policy_from_config("allow", &[], &["Bash(rm:*)".to_string()], &[]),
            Some(approver.clone()),
        );

        // 1. 普通 rm（不危险）应被 allow 直接放行，approver 不被调
        let safe_args = serde_json::json!({"command": "rm -rf node_modules"});
        gate.check("bash", false, &safe_args)
            .await
            .expect("safe rm must pass");
        assert_eq!(approver.call_count(), 0, "safe rm 不该触发 approver");

        // 2. 危险 rm 必须 Ask → approver 必须被调
        let danger_args = serde_json::json!({"command": "rm -rf ~"});
        let _ = gate.check("bash", false, &danger_args).await;
        assert_eq!(
            approver.call_count(),
            1,
            "rm -rf ~ 必须触发 approver 一次（降级 Ask），实际调用次数={}",
            approver.call_count()
        );
    }

    /// 测试用 Approver：直接返回 AllowOnce 并记录调用次数。
    #[derive(Clone)]
    struct CountingApprover {
        count: std::sync::Arc<std::sync::Mutex<u32>>,
    }
    impl CountingApprover {
        fn call_count(&self) -> u32 {
            *self.count.lock().unwrap()
        }
    }
    #[async_trait::async_trait]
    impl Approver for CountingApprover {
        async fn prompt(&self, _tool: &str, _subject: &str, _read_only: bool) -> crate::Approval {
            *self.count.lock().unwrap() += 1;
            crate::Approval::AllowOnce
        }
    }
}
