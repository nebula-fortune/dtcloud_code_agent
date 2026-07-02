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
//! This mirrors OpenAI Codex CLI's `--sandbox` / `--ask-for-approval` model so
//! users moving between the two tools share muscle memory, while remaining
//! backward-compatible with the existing flat `[permissions]` + `[sandbox]`
//! config (those still work as the underlying primitives).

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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalPolicy {
    /// Treat the working directory as untrusted. Ask before any non-read-only
    /// action; in non-interactive contexts (run/serve) this DENIES writes
    /// rather than silently allowing them. Maps to the legacy `mode = "ask"`.
    #[default]
    Untrusted,
    /// Auto-run within the sandbox boundary; only escalate (ask) when the
    /// agent must leave it. Read-only tools always pass; write/bash tools pass
    /// when they target the workspace and are blocked by policy otherwise.
    /// Behaviourally maps to legacy `mode = "ask"` with read-only auto-allow
    /// (which the Policy already implements), so this is the default for
    /// trusted repos in interactive sessions.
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
}
