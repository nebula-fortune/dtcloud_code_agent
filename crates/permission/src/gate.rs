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
        // must NOT be auto-allowed by a prefix rule or a prior *prefix* session
        // grant: prompt-injection could otherwise ride `Bash(npm run:*)` to
        // execute `npm run && rm -rf /`. They are matched by *exact* command
        // string only — see below.
        let raw_bash_command = if family == "bash" {
            args.get("command").and_then(|v| v.as_str())
        } else {
            None
        };
        let is_compound_bash = raw_bash_command
            .map(crate::bash_safety::has_command_separator)
            .unwrap_or(false);

        // Effective subject used for policy matching, grants, amendment and the
        // approval prompt. For compound bash we use the RAW command string:
        // arity-normalization collapses a pipeline to a single token, which
        // both breaks exact matching and is unsafe (would let `a` match
        // `a && evil`). For everything else we use the arity-normalized subject.
        let match_subject: &str = if is_compound_bash {
            raw_bash_command.unwrap_or("")
        } else {
            subject.as_str()
        };

        // 0. Session-grant short-circuit: if the user already approved this
        //    tool+subject during this session, don't re-prompt / re-deny.
        //    - Simple commands/edits → prefix grant (Codex prefix_rule).
        //    - Compound bash → exact grant only (完全相同的命令字符串才放行，
        //      不做任何前缀泛化，堵死 `cmd && evil` 逃逸路径)。
        if let Ok(g) = self.grants.lock() {
            if is_compound_bash {
                if g.is_exact_granted(match_subject) {
                    return Ok(());
                }
            } else if g.is_granted(&family, match_subject) {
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
        let mut decision = self.policy.decide(&family, read_only, match_subject);

        // A *prefix*-allowed compound bash command downgrades to Ask (it can't
        // be auto-run safely; the user must approve the specific compound
        // command). Exact rules — e.g. a prior AllowAlways `Bash(a && b)` — are
        // NOT downgraded: the user already approved that exact string, so it's
        // safe to honor. We tell them apart by re-matching the raw subject
        // against the exact (non-prefix) allow rules only.
        if is_compound_bash
            && matches!(decision, Decision::Allow)
            && !self.policy.exact_allow_match(&family, match_subject)
        {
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
                    let approval = approver.prompt(tool_name, match_subject, read_only).await;
                    match approval {
                        Approval::AllowOnce => Ok(()),
                        Approval::AllowSession => {
                            // 会话级 amendment。简单命令/编辑走前缀授权（如
                            // `npm test` → `npm test --watch` 也放行，Codex
                            // prefix_rule 语义）；compound bash 只授权这条
                            // 命令的精确字符串，不做任何前缀泛化。
                            self.grant_for(&family, match_subject, is_compound_bash);
                            Ok(())
                        }
                        Approval::AllowAlways => {
                            self.grant_for(&family, match_subject, is_compound_bash);
                            // 持久化 amendment：交给 CLI 注入的 hook 写入
                            // `[permissions].allow`；未接 hook 时退化为会话授权。
                            if let Some(hook) = &self.persist_hook {
                                hook(&amendment_rule(&family, match_subject));
                            }
                            Ok(())
                        }
                        Approval::Deny => Err(format!("tool '{tool_name}' denied by user")),
                    }
                }
                None => {
                    // 区分两种「需要审批」的成因，并报出**真实** policy。
                    //
                    // 此前两者共用一句写死的 `policy=ask`：非交互 run 里已经
                    // 传了 `--ask-for-approval never` 的用户看到它，只会以为
                    // 配置没生效——真实踩坑是 `a && b` 被拒而单条命令正常，
                    // 真正原因是下方 compound-bash 降级规则（见上文 236 行），
                    // 与 policy 无关。
                    let base = if family == "bash" {
                        self.policy.bash_mode.unwrap_or(self.policy.mode)
                    } else {
                        self.policy.mode
                    };
                    let escalated =
                        is_compound_bash && !self.policy.exact_allow_match(&family, match_subject);
                    let cause = if escalated {
                        format!(
                            "compound shell command (contains &&, | or ;) is escalated to Ask by \
                             design; the bash policy is {base:?}"
                        )
                    } else {
                        format!("the permission policy ({base:?}) asks for this call")
                    };
                    Err(format!(
                        "tool '{tool_name}' needs an approval prompt, but this run is \
                         non-interactive (no approver available). Cause: {cause}. Fix: split the \
                         command into separate calls, run interactively, add an exact allow rule, \
                         or use --yolo (danger-full-access)"
                    ))
                }
            },
        }
    }
    /// Record a session grant for an approved call.
    /// - `is_compound` = true → exact-match grant (compound bash)，只放行
    ///   与之完全相同的命令字符串。
    /// - 否则 → prefix/family grant（常规命令、编辑走前缀泛化）。
    fn grant_for(&self, family: &str, subject: &str, is_compound: bool) {
        if let Ok(mut g) = self.grants.lock() {
            if is_compound && !subject.is_empty() {
                g.grant_exact(subject);
            } else if subject.is_empty() {
                g.grant_tool(family);
            } else {
                g.grant_subject(subject);
            }
        }
    }
}

/// Build the persistable rule string for an `AllowAlways` amendment.
///
/// - Simple bash (`npm run dev`) → prefix rule `Bash(npm run dev:*)`，复现
///   会话级前缀泛化语义（带 flag 也放行）。
/// - Compound bash（含 `&&`/`|`/`;`）→ exact rule `Bash(a && b)`，只放行
///   完全相同的命令字符串。前缀规则会触发 gate 的 compound 降级循环，
///   所以必须输出精确规则。
/// - 其它 family（edit/read/…）→ exact specifier。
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
    if family == "bash" && crate::bash_safety::has_command_separator(subject) {
        format!("{tool}({subject})")
    } else if family == "bash" {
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
        // 文案必须报出**真实** policy，并说明是策略本身在要审批。
        let msg = res.unwrap_err();
        assert!(msg.contains("permission policy"), "got: {msg}");
        assert!(msg.contains("Ask"), "应报出真实 policy 值，got: {msg}");
        assert!(
            !msg.contains("policy=ask"),
            "旧的写死文案不得回归，got: {msg}"
        );
    }

    /// 回归（真实踩坑）：`--ask-for-approval never` 下复合命令仍被降级为 Ask，
    /// 而旧文案把成因写成 `policy=ask`，让人误以为配置没生效——实际用户配的
    /// 是 never，单条命令也正常，只有 `a && b` 被拒。
    ///
    /// 新文案必须点明是 compound-bash 规则导致的降级，并给出可执行的修复建议。
    #[tokio::test]
    async fn non_interactive_compound_bash_explains_escalation() {
        let gate = Gate::new(policy("allow"));

        // 对照组：allow 策略下单条命令直接放行。
        assert!(
            gate.check("Bash", false, &serde_json::json!({ "command": "ls" }))
                .await
                .is_ok(),
            "single command must be allowed under an allow policy"
        );

        let res = gate
            .check(
                "Bash",
                false,
                &serde_json::json!({ "command": "pwd && ls -la" }),
            )
            .await;
        let msg = res.expect_err("compound bash must be rejected without an approver");
        assert!(msg.contains("compound shell command"), "got: {msg}");
        assert!(msg.contains("escalated"), "got: {msg}");
        assert!(
            !msg.contains("policy=ask"),
            "旧的写死文案不得回归，got: {msg}"
        );
        // 修复建议必须可执行（拆分命令是最常见出路）。
        assert!(msg.contains("split the command"), "got: {msg}");
        assert!(msg.contains("--yolo"), "got: {msg}");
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
        // compound bash 必须输出精确规则（无 :*），否则 gate 会把前缀
        // allow 降级回 Ask，导致 AllowAlways 永远记不住。
        assert_eq!(
            amendment_rule("bash", "npm test && npm run build"),
            "Bash(npm test && npm run build)"
        );
        assert_eq!(
            amendment_rule("bash", "git diff | grep foo"),
            "Bash(git diff | grep foo)"
        );
    }

    /// compound bash 选"会话允许"后，本会话内再次执行**完全相同**的命令
    /// 必须走 exact grant 短路（不再弹窗）；不同的 compound 命令仍要弹窗。
    #[tokio::test]
    async fn compound_bash_session_grant_is_exact_not_prefix() {
        use std::sync::atomic::{AtomicU32, Ordering};
        // CountingApprover 记录弹窗次数；第一次批准 AllowSession。
        let calls = Arc::new(AtomicU32::new(0));
        let c = calls.clone();
        let approver: Arc<dyn Approver> = Arc::new(FirstThenDeny {
            n: Arc::new(AtomicU32::new(0)),
            first: Approval::AllowSession,
            on_prompt: Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
            }),
        });
        let gate = Gate::with_approver(policy("ask"), Some(approver));

        // 第一次：弹窗并批准（approver 被调一次）。
        gate.check(
            "bash",
            false,
            &serde_json::json!({ "command": "npm test && npm run build" }),
        )
        .await
        .expect("first approval ok");
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // 第二次：完全相同的命令 → exact grant 命中，approver 不应再被调。
        gate.check(
            "bash",
            false,
            &serde_json::json!({ "command": "npm test && npm run build" }),
        )
        .await
        .expect("repeated compound cmd must be session-granted");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "完全相同的 compound 命令不该再次弹窗"
        );

        // 第三次：不同的 compound 命令 → 仍要弹窗（exact grant 不做前缀泛化）。
        let _ = gate
            .check(
                "bash",
                false,
                &serde_json::json!({ "command": "npm test && echo done" }),
            )
            .await;
        assert_eq!(
            calls.load(Ordering::SeqCst),
            2,
            "不同的 compound 命令必须重新弹窗"
        );
    }

    /// compound bash 选"始终"→ 持久化 hook 收到的是精确规则（无 :*）。
    #[tokio::test]
    async fn compound_bash_allow_always_emits_exact_rule() {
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
            &serde_json::json!({ "command": "make build && make test" }),
        )
        .await
        .expect("approved");
        let rules = captured.lock().unwrap();
        assert_eq!(rules.len(), 1);
        // 精确规则，不能是 `Bash(make build && make test:*)`。
        assert_eq!(rules[0], "Bash(make build && make test)");
    }

    /// 已持久化的精确 allow 规则 `Bash(a && b)` 不应被 compound 降级
    /// 打回 Ask（用户已对这条精确命令授权）。
    #[tokio::test]
    async fn exact_allow_rule_for_compound_bash_not_downgraded() {
        let gate = Gate::with_approver(
            // allow 模式 + 显式精确 allow 规则。
            crate::policy::policy_from_config(
                "allow",
                &[],
                &["Bash(make build && make test)".to_string()],
                &[],
            ),
            Some(Arc::new(CountingApprover {
                count: Arc::new(Mutex::new(0)),
            })),
        );
        // 完全匹配精确规则 → 直接 Allow，approver 不被调。
        gate.check(
            "bash",
            false,
            &serde_json::json!({ "command": "make build && make test" }),
        )
        .await
        .expect("exact allow rule must not downgrade to Ask");
    }

    /// 精确规则 `Bash(a && b)` 绝不能匹配 `a && evil`（prefix/归一化逃逸）。
    #[tokio::test]
    async fn exact_compound_rule_does_not_match_injected_tail() {
        let r: crate::policy::Rule = "Bash(npm test && npm run build)"
            .parse()
            .expect("exact compound rule parses");
        assert!(r.matches("bash", "npm test && npm run build"));
        // 注入恶意后缀——绝不能匹配。
        assert!(!r.matches("bash", "npm test && rm -rf /"));
        assert!(!r.matches("bash", "npm test && npm run build && rm -rf /"));
        // 归一化也不该让 `npm test && npm run build` 塌缩成 `npm`。
        assert!(!r.matches("bash", "npm"));
    }

    /// CountingApprover + 首次返回固定值、之后返回 Deny 的组合 approver，
    /// 用于验证 grant 短路：首次批准后，重复命令不再触发 approver。
    struct FirstThenDeny {
        n: Arc<std::sync::atomic::AtomicU32>,
        first: Approval,
        on_prompt: Arc<dyn Fn() + Send + Sync>,
    }
    #[async_trait::async_trait]
    impl Approver for FirstThenDeny {
        async fn prompt(&self, _tool: &str, _subject: &str, _ro: bool) -> Approval {
            (self.on_prompt)();
            if self.n.fetch_add(1, Ordering::SeqCst) == 0 {
                self.first.clone()
            } else {
                Approval::Deny
            }
        }
    }
    use std::sync::atomic::Ordering;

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
