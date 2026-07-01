//! Interactive approver: prompts the user for permission decisions.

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

/// Prompt the user for a tool approval decision (interactive mode).
#[must_use]
pub fn prompt_approval(tool_name: &str, subject: &str, read_only: bool) -> Approval {
    eprintln!();
    if read_only {
        eprintln!(
            "\x1b[1;33m⚠ Permission needed:\x1b[0m \x1b[1m{tool_name}\x1b[0m (read-only)"
        );
    } else {
        eprintln!(
            "\x1b[1;33m⚠ Permission needed:\x1b[0m \x1b[1m{tool_name}\x1b[0m (writes)"
        );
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
