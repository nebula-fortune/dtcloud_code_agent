//! Codex-style security model: two orthogonal axes.
//!
//! - [`SandboxMode`]: what filesystem access the agent has without supervision.
//! - [`ApprovalPolicy`]: when the agent must pause for human approval.
//!
//! The two compose freely. For example `--sandbox read-only --ask-for-approval never`
//! gives a hands-off, read-only reviewer; `--sandbox workspace-write --ask-for-approval on-request`
//! is the trusted-repo "auto" preset; `--sandbox danger-full-access --ask-for-approval never`
//! is the `--yolo` shortcut (aka `--dangerously-bypass-approvals-and-sandbox`).
//!
//! [`ModePreset`] bundles the two axes into named postures (`plan`/`build`/`auto`/`yolo`)
//! so the `/mode` slash command can hot-switch at runtime without a process restart.

use std::str::FromStr;

/// Filesystem access level the agent operates under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SandboxMode {
    /// Agent can read files but every write is blocked. Ideal for planning,
    /// code review, or exploring an untrusted repo. Combines with any approval
    /// policy to give a genuinely read-only agent (the `[sandbox]` config alone
    /// cannot express "block all writes" — it only confines writes to a root).
    ReadOnly,
    /// Agent may read freely and write inside the workspace root (plus
    /// `[sandbox].allow_write` extras). Version-control metadata (`.git/`,
    /// `.hg/`, `.svn/`) stays read-only even here, so a stray `rm -rf .git`
    /// can't destroy history. This is the default and the trusted-repo preset.
    #[default]
    WorkspaceWrite,
    /// No filesystem sandbox. Writes go anywhere the OS permits. Only use
    /// inside an already-isolated environment (container / VM). Equivalent to
    /// the old `--yolo` sandbox behaviour.
    DangerFullAccess,
}

impl SandboxMode {
    /// All valid string spellings, for error messages and completion.
    #[must_use]
    pub fn variants() -> &'static [&'static str] {
        &["read-only", "workspace-write", "danger-full-access"]
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }

    /// Whether writes are blocked entirely (read-only mode). The gate uses this
    /// to short-circuit write tool calls before they even reach the sandbox.
    #[must_use]
    pub fn is_read_only(self) -> bool {
        matches!(self, Self::ReadOnly)
    }
}

impl FromStr for SandboxMode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "read-only" | "readonly" | "ro" => Ok(Self::ReadOnly),
            "workspace-write" | "workspace" | "ww" => Ok(Self::WorkspaceWrite),
            "danger-full-access" | "full-access" | "danger" => Ok(Self::DangerFullAccess),
            other => Err(format!(
                "unknown sandbox mode '{other}' (expected one of: {})",
                Self::variants().join(", ")
            )),
        }
    }
}

/// When the agent must pause for human approval before running a tool.
///
/// This is a **dual-axis** enum as of Tier 5A (ZCode "Auto Edit" / Codex
/// `EscalationPermissions`): `OnRequest` no longer means "ask before every
/// write" — it means "auto-apply edits, still ask before bash". See
/// [`ApprovalPolicy::dual_legacy_modes`] for the per-axis breakdown the gate
/// consumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalPolicy {
    /// Treat the working directory as untrusted. Ask before any non-read-only
    /// action (both edits and commands); in non-interactive contexts (run/serve)
    /// this DENIES writes rather than silently allowing them. Maps to the
    /// legacy `mode = "ask"`.
    ///
    /// **Codex naming note**: the equivalent variant in `openai/codex` is
    /// `AskForApproval::UnlessTrusted` — the name there emphasises "the
    /// trusted-set exempts commands from asking", which presumes a per-command
    /// trusted registry we do not (yet) implement. We keep the name `Untrusted`
    /// because our semantics are the simpler "ask on every non-read action"
    /// with no trusted-set shortcut; renaming now would be misleading. When a
    /// trusted-set / `ExecPolicyAmendment` engine lands (ROADMAP P2), this
    /// variant should be renamed `UnlessTrusted` to match.
    #[default]
    Untrusted,
    /// **Auto Edit** (ZCode terminology): edits auto-apply within the sandbox
    /// boundary, but bash/shell commands still pause for approval. This is the
    /// trusted-repo default — destructive side effects (shell) stay gated while
    /// file edits flow freely. The two axes are
    /// `edit_mode = "allow"` + `bash_mode = "ask"` (see `dual_legacy_modes`).
    OnRequest,
    /// Never prompt. Every tool call the sandbox permits is allowed. This is
    /// the hands-off automation preset — pair it with `--sandbox read-only`
    /// for a safe reviewer, or with `DangerFullAccess` (= `--yolo`) for raw
    /// access. Maps to legacy `mode = "allow"`.
    Never,
}

impl ApprovalPolicy {
    #[must_use]
    pub fn variants() -> &'static [&'static str] {
        &["untrusted", "on-request", "never"]
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "untrusted",
            Self::OnRequest => "on-request",
            Self::Never => "never",
        }
    }

    /// The legacy `[permissions].mode` string this policy maps to, so we can
    /// reuse the existing `Policy` machinery without forking it.
    #[must_use]
    pub fn legacy_mode(self) -> &'static str {
        match self {
            // Both ask-on-everything and ask-on-write use the "ask" fallback;
            // the difference is whether the sandbox also confines writes.
            Self::Untrusted | Self::OnRequest => "ask",
            Self::Never => "allow",
        }
    }

    /// The dual-axis breakdown the gate consumes: returns `(edit_mode, bash_mode)`
    /// as legacy mode strings ("allow"/"ask"/"deny"). Either element may be
    /// `None` to inherit the generic [`legacy_mode`] fallback (used by
    /// `Untrusted` and `Never`, which keep a single axis).
    ///
    /// `OnRequest` is the only genuinely dual-axis variant: edit="allow"
    /// (ZCode "Auto Edit"), bash="ask" (commands still pause).
    #[must_use]
    pub fn dual_legacy_modes(self) -> (Option<&'static str>, Option<&'static str>) {
        match self {
            Self::Untrusted => (None, None),
            Self::OnRequest => (Some("allow"), Some("ask")),
            Self::Never => (Some("allow"), Some("allow")),
        }
    }
}

impl FromStr for ApprovalPolicy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim() {
            "untrusted" | "ask" => Ok(Self::Untrusted),
            "on-request" | "onrequest" => Ok(Self::OnRequest),
            "never" | "allow" => Ok(Self::Never),
            other => Err(format!(
                "unknown approval policy '{other}' (expected one of: {})",
                Self::variants().join(", ")
            )),
        }
    }
}

/// A named preset combining a [`SandboxMode`] and [`ApprovalPolicy`], used by
/// the `/mode` slash command for runtime hot-switching (no process restart).
///
/// Mirrors OpenCode/Codex per-agent Rulesets and ZCode's Shift+Tab preset
/// cycle, expressed as named postures so the user can switch with muscle
/// memory: `/mode plan`, `/mode build`, `/mode auto`, `/mode yolo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModePreset {
    /// Stable kebab-case identifier the user types after `/mode`.
    pub name: &'static str,
    pub sandbox: SandboxMode,
    pub approval: ApprovalPolicy,
    /// One-line human description, shown in `/mode` help.
    pub desc: &'static str,
}

impl ModePreset {
    /// All built-in presets, in canonical cycle order (most-restrictive first),
    /// as used by Shift+Tab and `/mode` with no argument.
    #[must_use]
    pub const fn all() -> &'static [ModePreset] {
        &[
            ModePreset {
                name: "plan",
                sandbox: SandboxMode::ReadOnly,
                approval: ApprovalPolicy::Untrusted,
                desc: "read-only + ask: safe review/exploration",
            },
            ModePreset {
                name: "build",
                sandbox: SandboxMode::WorkspaceWrite,
                approval: ApprovalPolicy::OnRequest,
                desc: "workspace-write + Auto Edit: edits apply, commands still ask",
            },
            ModePreset {
                name: "auto",
                sandbox: SandboxMode::WorkspaceWrite,
                approval: ApprovalPolicy::Never,
                desc: "workspace-write + never ask: hands-off automation",
            },
            ModePreset {
                name: "yolo",
                sandbox: SandboxMode::DangerFullAccess,
                approval: ApprovalPolicy::Never,
                desc: "full access + never ask: isolated env only",
            },
        ]
    }

    /// Look up a preset by name (case-insensitive).
    #[must_use]
    pub fn by_name(name: &str) -> Option<Self> {
        let n = name.trim().to_ascii_lowercase();
        Self::all().iter().copied().find(|p| p.name == n)
    }

    /// Render the preset table for `/mode` (no args) help output.
    /// Uses flat `push_str` concatenation — no nested `format!` — to keep the
    /// rendering trivially auditable.
    #[must_use]
    pub fn help_text() -> String {
        let mut s = String::from("Available modes (name -> sandbox + approval):\n");
        for p in Self::all() {
            s.push_str("  /mode ");
            s.push_str(p.name);
            s.push_str("  ->  ");
            s.push_str(p.sandbox.as_str());
            s.push_str(" + ");
            s.push_str(p.approval.as_str());
            s.push_str("   ");
            s.push_str(p.desc);
            s.push('\n');
        }
        s.push_str("\nSwitch with: /mode <name>   (example: /mode plan)");
        s
    }

    /// Human label like "plan (read-only + untrusted)" for status display.
    #[must_use]
    pub fn label(&self) -> String {
        let mut s = String::from(self.name);
        s.push_str(" (");
        s.push_str(self.sandbox.as_str());
        s.push_str(" + ");
        s.push_str(self.approval.as_str());
        s.push(')');
        s
    }
}

/// Parse the argument portion of `/mode <args>` (everything after the `/mode`
/// token, already trimmed). Returns:
/// - `Ok(Some(preset))` — apply this preset
/// - `Ok(None)` — no argument; caller should print `help_text()`
/// - `Err(msg)` — unrecognized name; caller prints `msg`
pub fn parse_mode_command(args: &str) -> Result<Option<ModePreset>, String> {
    let args = args.trim();
    if args.is_empty() {
        return Ok(None);
    }
    match ModePreset::by_name(args) {
        Some(p) => Ok(Some(p)),
        None => {
            let mut msg = String::from("unknown mode '");
            msg.push_str(args);
            msg.push_str("'.\n");
            msg.push_str(&ModePreset::help_text());
            Err(msg)
        }
    }
}

/// Resolve the effective per-axis mode strings for a given approval policy,
/// letting explicit config overrides win over the policy's defaults.
///
/// Returns `(generic_mode, edit_mode, bash_mode)` as legacy mode strings
/// (`"allow"`/`"ask"`/`"deny"`), ready to feed [`crate::policy_from_config_dual`].
/// The `config_edit` / `config_bash` arguments are the raw `[permissions]`
/// `edit_mode` / `command_mode` strings from config; a non-empty value overrides
/// the policy's axis default (Tier 5A lets the user pin an axis independent of
/// the `--ask-for-approval` preset).
#[must_use]
pub fn resolve_dual_modes(
    approval: ApprovalPolicy,
    config_edit: &str,
    config_bash: &str,
) -> (&'static str, Option<&'static str>, Option<&'static str>) {
    let generic = approval.legacy_mode();
    let (default_edit, default_bash) = approval.dual_legacy_modes();
    let edit = if config_edit.trim().is_empty() {
        default_edit
    } else {
        // Validate; fall back to the policy default on an unknown value so a
        // typo can't accidentally widen permissions (fail-closed).
        match config_edit.trim() {
            "allow" | "ask" | "deny" => Some(static_mode(config_edit.trim())),
            _ => default_edit,
        }
    };
    let bash = if config_bash.trim().is_empty() {
        default_bash
    } else {
        match config_bash.trim() {
            "allow" | "ask" | "deny" => Some(static_mode(config_bash.trim())),
            _ => default_bash,
        }
    };
    (generic, edit, bash)
}

/// Map a validated mode string literal to its `&'static str`. Only call with
/// one of "allow"/"ask"/"deny" (caller validates).
fn static_mode(s: &str) -> &'static str {
    match s {
        "allow" => "allow",
        "deny" => "deny",
        _ => "ask",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_default_is_workspace_write() {
        assert_eq!(SandboxMode::default(), SandboxMode::WorkspaceWrite);
    }

    #[test]
    fn approval_default_is_untrusted() {
        assert_eq!(ApprovalPolicy::default(), ApprovalPolicy::Untrusted);
    }

    #[test]
    fn sandbox_parse_accepts_canonical_and_aliases() {
        assert_eq!("read-only".parse(), Ok(SandboxMode::ReadOnly));
        assert_eq!("readonly".parse(), Ok(SandboxMode::ReadOnly));
        assert_eq!("workspace-write".parse(), Ok(SandboxMode::WorkspaceWrite));
        assert_eq!("danger-full-access".parse(), Ok(SandboxMode::DangerFullAccess));
    }

    #[test]
    fn approval_parse_accepts_canonical_and_legacy() {
        assert_eq!("untrusted".parse(), Ok(ApprovalPolicy::Untrusted));
        assert_eq!("ask".parse(), Ok(ApprovalPolicy::Untrusted));
        assert_eq!("on-request".parse(), Ok(ApprovalPolicy::OnRequest));
        assert_eq!("never".parse(), Ok(ApprovalPolicy::Never));
        assert_eq!("allow".parse(), Ok(ApprovalPolicy::Never));
    }

    #[test]
    fn sandbox_parse_rejects_unknown_with_helpful_message() {
        let err = SandboxMode::from_str("bogus").unwrap_err();
        assert!(err.contains("read-only"));
        assert!(err.contains("workspace-write"));
        assert!(err.contains("danger-full-access"));
    }

    #[test]
    fn approval_parse_rejects_unknown_with_list() {
        let err = ApprovalPolicy::from_str("nope").unwrap_err();
        assert!(err.contains("untrusted"));
        assert!(err.contains("on-request"));
        assert!(err.contains("never"));
    }

    #[test]
    fn is_read_only_only_for_read_only() {
        assert!(SandboxMode::ReadOnly.is_read_only());
        assert!(!SandboxMode::WorkspaceWrite.is_read_only());
        assert!(!SandboxMode::DangerFullAccess.is_read_only());
    }

    #[test]
    fn legacy_mode_mapping() {
        assert_eq!(ApprovalPolicy::Untrusted.legacy_mode(), "ask");
        assert_eq!(ApprovalPolicy::OnRequest.legacy_mode(), "ask");
        assert_eq!(ApprovalPolicy::Never.legacy_mode(), "allow");
    }

    #[test]
    fn dual_legacy_modes_on_request_is_auto_edit() {
        // Tier 5A: OnRequest = Auto Edit = edit auto + command ask.
        let (edit, bash) = ApprovalPolicy::OnRequest.dual_legacy_modes();
        assert_eq!(edit, Some("allow"));
        assert_eq!(bash, Some("ask"));
    }

    #[test]
    fn dual_legacy_modes_untrusted_and_never() {
        // Untrusted: single axis (no override → inherits "ask" fallback).
        let (edit, bash) = ApprovalPolicy::Untrusted.dual_legacy_modes();
        assert_eq!(edit, None);
        assert_eq!(bash, None);
        // Never: single axis at "allow" (everything flows).
        let (edit, bash) = ApprovalPolicy::Never.dual_legacy_modes();
        assert_eq!(edit, Some("allow"));
        assert_eq!(bash, Some("allow"));
    }

    #[test]
    fn resolve_dual_modes_config_overrides_axis() {
        // Config pins bash=deny → overrides the OnRequest default (ask).
        let (gen, edit, bash) =
            resolve_dual_modes(ApprovalPolicy::OnRequest, "", "deny");
        assert_eq!(gen, "ask");
        assert_eq!(edit, Some("allow")); // edit still auto (policy default)
        assert_eq!(bash, Some("deny")); // bash pinned deny by config
    }

    #[test]
    fn resolve_dual_modes_invalid_config_falls_back() {
        // A typo in config must NOT widen perms — fall back to policy default.
        // Never's default is allow for both; typo falls back to default.
        let (_, _, bash) = resolve_dual_modes(ApprovalPolicy::Never, "alow", "permint");
        assert_eq!(bash, Some("allow"));
        // And an invalid edit value also falls back (Never default = allow).
        let (_, edit, _) = resolve_dual_modes(ApprovalPolicy::Never, "xyz", "");
        assert_eq!(edit, Some("allow"));
    }

    #[test]
    fn serde_roundtrip_kebab_case() {
        for m in SandboxMode::variants() {
            let mode: SandboxMode = m.parse().unwrap();
            let s = serde_json::to_string(&mode).unwrap();
            assert!(s.contains(&m.replace('-', "_")) || s.contains(m), "{s}");
        }
        for p in ApprovalPolicy::variants() {
            let pol: ApprovalPolicy = p.parse().unwrap();
            let s = serde_json::to_string(&pol).unwrap();
            assert!(s.contains(&p.replace('-', "_")) || s.contains(p), "{s}");
        }
    }

    #[test]
    fn preset_all_has_four_in_order() {
        let all = ModePreset::all();
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].name, "plan");
        assert_eq!(all[1].name, "build");
        assert_eq!(all[2].name, "auto");
        assert_eq!(all[3].name, "yolo");
        // plan is the most restrictive, yolo the least.
        assert!(all[0].sandbox.is_read_only());
        assert_eq!(all[3].sandbox, SandboxMode::DangerFullAccess);
    }

    #[test]
    fn preset_by_name_case_insensitive() {
        assert_eq!(ModePreset::by_name("plan").map(|p| p.name), Some("plan"));
        assert_eq!(ModePreset::by_name("BUILD").map(|p| p.name), Some("build"));
        assert_eq!(ModePreset::by_name("  Yolo  ").map(|p| p.name), Some("yolo"));
        assert!(ModePreset::by_name("nonsense").is_none());
    }

    #[test]
    fn parse_mode_command_empty_returns_none() {
        assert_eq!(parse_mode_command("").unwrap(), None);
        assert_eq!(parse_mode_command("   ").unwrap(), None);
    }

    #[test]
    fn parse_mode_command_known_returns_preset() {
        let p = parse_mode_command("auto").unwrap().unwrap();
        assert_eq!(p.name, "auto");
        assert_eq!(p.sandbox, SandboxMode::WorkspaceWrite);
        assert_eq!(p.approval, ApprovalPolicy::Never);
    }

    #[test]
    fn parse_mode_command_unknown_returns_helpful_error() {
        let err = parse_mode_command("bogus").unwrap_err();
        assert!(err.contains("unknown mode 'bogus'"));
        assert!(err.contains("/mode plan"));
    }

    #[test]
    fn preset_label_contains_axes() {
        let p = ModePreset::by_name("build").unwrap();
        let lbl = p.label();
        assert!(lbl.contains("build"));
        assert!(lbl.contains("workspace-write"));
        assert!(lbl.contains("on-request"));
    }

    #[test]
    fn help_text_lists_all_presets() {
        let h = ModePreset::help_text();
        for p in ModePreset::all() {
            assert!(h.contains(p.name), "help_text missing {p:?}");
        }
    }
}
