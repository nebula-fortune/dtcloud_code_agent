//! Interactive approver: prompts the user for permission decisions.
//!
//! Two implementations live elsewhere:
//! - [`StdinApprover`] (below) — used by the `--simple` chat path and any
//!   context with a line-buffered TTY. It wraps the legacy blocking
//!   [`prompt_approval`] in `spawn_blocking` so an `async` runtime stays free.
//! - The TUI's own approver (in `crates/cli/src/tui/approver.rs`) — renders a
//!   modal in the alternate screen and awaits a keypress channel.
//!
//! Both implement the async [`Approver`] trait; [`Gate`](crate::Gate) is
//! agnostic to which one it gets.

use async_trait::async_trait;
use std::io::{self, BufRead, Write};

/// The user's choice for a permission prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Approval {
    /// Allow this one time.
    AllowOnce,
    /// Allow for the rest of this session.
    AllowSession,
    /// Always allow (persist to config).
    AllowAlways,
    /// Deny.
    Deny,
}

/// Async approver: how a [`Gate`](crate::Gate) resolves a policy `Ask`.
///
/// Implementations own whatever I/O they need (a TTY, a TUI channel, an HTTP
/// round-trip) and never block the caller's runtime — slow prompts are
/// expected to `.await` internally.
#[async_trait]
pub trait Approver: Send + Sync {
    /// Ask the user whether a tool call may proceed.
    async fn prompt(&self, tool_name: &str, subject: &str, read_only: bool) -> Approval;
}

/// Approver that talks to a line-buffered TTY via the legacy blocking
/// [`prompt_approval`]. Used by the `--simple` chat path; the blocking stdin
/// read is moved onto a blocking thread so the tokio runtime is not stalled.
pub struct StdinApprover;

#[async_trait]
impl Approver for StdinApprover {
    async fn prompt(&self, tool_name: &str, subject: &str, read_only: bool) -> Approval {
        let tool_name = tool_name.to_owned();
        let subject = subject.to_owned();
        tokio::task::spawn_blocking(move || prompt_approval(&tool_name, &subject, read_only))
            .await
            .unwrap_or(Approval::Deny)
    }
}

/// Prompt the user for a tool approval decision (interactive mode).
///
/// Legacy blocking entry point. New code should go through the async
/// [`Approver`] trait (e.g. [`StdinApprover`]); this `fn` is kept so the
/// `spawn_blocking` wrapper can reuse the exact prompt text and behaviour.
#[must_use]
pub fn prompt_approval(tool_name: &str, subject: &str, read_only: bool) -> Approval {
    eprintln!();
    if read_only {
        eprintln!("\x1b[1;33m⚠ Permission needed:\x1b[0m \x1b[1m{tool_name}\x1b[0m (read-only)");
    } else {
        eprintln!("\x1b[1;33m⚠ Permission needed:\x1b[0m \x1b[1m{tool_name}\x1b[0m (writes)");
    }
    if !subject.is_empty() {
        eprintln!("  Subject: {subject}");
    }
    eprintln!();
    eprintln!("  \x1b[1m1\x1b[0m) Allow once");
    eprintln!("  \x1b[1m2\x1b[0m) Allow for session");
    eprintln!("  \x1b[1m3\x1b[0m) Always allow (persist)");
    eprintln!("  \x1b[1m4\x1b[0m) Deny");
    eprint!("\n  Choice [1]: ");

    io::stderr().flush().ok();

    let stdin = io::stdin();
    let mut input = String::new();
    if stdin.lock().read_line(&mut input).is_err() {
        return Approval::Deny;
    }

    match input.trim() {
        "1" | "" => Approval::AllowOnce,
        "2" => Approval::AllowSession,
        "3" => Approval::AllowAlways,
        _ => Approval::Deny,
    }
}

/// Session-granted permissions (accumulated during a session).
#[derive(Debug, Default)]
pub struct SessionGrants {
    /// Tool names allowed for this session.
    allowed_tools: Vec<String>,
    /// Specific subjects (commands/paths) allowed for this session.
    allowed_subjects: Vec<String>,
}

impl SessionGrants {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant a tool for this session.
    pub fn grant_tool(&mut self, tool_name: &str) {
        if !self.allowed_tools.contains(&tool_name.to_string()) {
            self.allowed_tools.push(tool_name.to_string());
        }
    }

    /// Grant a specific subject for this session.
    pub fn grant_subject(&mut self, subject: &str) {
        if !self.allowed_subjects.contains(&subject.to_string()) {
            self.allowed_subjects.push(subject.to_string());
        }
    }

    /// Check if a tool+subject is session-granted.
    #[must_use]
    pub fn is_granted(&self, tool_name: &str, subject: &str) -> bool {
        // Tool-level grant covers all subjects.
        if self
            .allowed_tools
            .iter()
            .any(|t| t.eq_ignore_ascii_case(tool_name))
        {
            return true;
        }
        // Subject-level grant.
        if !subject.is_empty() && self.allowed_subjects.contains(&subject.to_string()) {
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_grants_new() {
        let g = SessionGrants::new();
        assert!(!g.is_granted("bash", ""));
    }

    #[test]
    fn test_session_grants_tool_level() {
        let mut g = SessionGrants::new();
        g.grant_tool("Bash");
        assert!(g.is_granted("bash", "ls -la"));
        assert!(g.is_granted("Bash", ""));
    }

    #[test]
    fn test_session_grants_subject_level() {
        let mut g = SessionGrants::new();
        g.grant_subject("edit src/main.rs");
        assert!(g.is_granted("edit_file", "edit src/main.rs"));
        assert!(!g.is_granted("edit_file", "edit other.rs"));
    }

    #[test]
    fn test_session_grants_no_duplicates() {
        let mut g = SessionGrants::new();
        g.grant_tool("Bash");
        g.grant_tool("bash"); // duplicate
                              // is_granted should still work — we just check there's no double-count bug
        assert!(g.is_granted("bash", ""));
    }

    #[test]
    fn test_approval_equality() {
        assert_eq!(Approval::AllowOnce, Approval::AllowOnce);
        assert_eq!(Approval::Deny, Approval::Deny);
        assert_ne!(Approval::AllowOnce, Approval::Deny);
    }
}
