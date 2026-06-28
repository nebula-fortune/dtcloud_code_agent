//! Permission policy: static rules that decide allow/ask/deny for a tool call.

use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// The decision for a tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Allow,
    Ask,
    Deny,
}

/// A permission rule, e.g. "Bash(go test:*)" or "Edit(docs/**)".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    /// The raw rule string.
    pub raw: String,
    /// The tool family (e.g. "Bash", "Edit").
    pub tool: String,
    /// The specifier (e.g. "go test:*" or "docs/**"). Empty = match any call in the family.
    pub specifier: String,
    /// Whether this is a prefix rule (ends with ":*").
    pub is_prefix: bool,
}

impl FromStr for Rule {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, String> {
        let raw = s.to_string();
        if let Some(rest) = s.strip_suffix(":*") {
            // Prefix rule like "Bash(go test:*)"
            if let Some(_spec) = rest.strip_suffix("(") {
                // malformed
                return Err(format!("invalid rule: {}", s));
            }
            // Parse "Tool(spec:*)" → tool=Tool, spec=spec:*, is_prefix=true
            if let Some(idx) = s.find('(') {
                let tool = s[..idx].to_string();
                let spec = s[idx + 1..s.len() - 1].to_string(); // strip parens
                Ok(Rule {
                    raw,
                    tool,
                    specifier: spec,
                    is_prefix: true,
                })
            } else {
                Ok(Rule {
                    raw,
                    tool: s.to_string(),
                    specifier: String::new(),
                    is_prefix: true,
                })
            }
        } else if let Some(idx) = s.find('(') {
            if !s.ends_with(')') {
                return Err(format!("invalid rule: {}", s));
            }
            let tool = s[..idx].to_string();
            let spec = s[idx + 1..s.len() - 1].to_string();
            Ok(Rule {
                raw,
                tool,
                specifier: spec,
                is_prefix: false,
            })
        } else {
            Ok(Rule {
                raw,
                tool: s.to_string(),
                specifier: String::new(),
                is_prefix: false,
            })
        }
    }
}

/// A permission policy built from config.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    /// Fallback mode when no rule matches.
    pub mode: Decision,
    /// Always-allowed rules.
    pub allow: Vec<Rule>,
    /// Ask-first rules.
    pub ask: Vec<Rule>,
    /// Always-denied rules.
    pub deny: Vec<Rule>,
}

impl Policy {
    /// Decide whether to allow/ask/deny a tool call.
    /// Priority: deny > ask > allow > fallback.
    pub fn decide(
        &self,
        tool_name: &str,
        read_only: bool,
        subject: &str,
    ) -> Decision {
        // Check deny first (highest priority).
        if self.matches(&self.deny, tool_name, subject) {
            return Decision::Deny;
        }
        // Then ask.
        if self.matches(&self.ask, tool_name, subject) {
            return Decision::Ask;
        }
        // Then allow.
        if self.matches(&self.allow, tool_name, subject) {
            return Decision::Allow;
        }
        // Fallback: read-only tools default to Allow.
        if read_only {
            return Decision::Allow;
        }
        self.mode
    }

    /// Check if any rule in the list matches.
    fn matches(&self, rules: &[Rule], tool_name: &str, subject: &str) -> bool {
        for rule in rules {
            if rule.matches(tool_name, subject) {
                return true;
            }
        }
        false
    }
}

impl Rule {
    /// Check if this rule matches a tool call.
    pub fn matches(&self, tool_name: &str, subject: &str) -> bool {
        // Tool name must match (case-insensitive).
        if !self.tool.eq_ignore_ascii_case(tool_name) {
            return false;
        }
        // No specifier = match any call in the family.
        if self.specifier.is_empty() {
            return true;
        }
        if self.is_prefix {
            // Prefix match: "go test:*" matches "go test ./..."
            let prefix = self.specifier.trim_end_matches(":*");
            subject.starts_with(prefix)
        } else {
            // Glob-style match: "docs/**" matches any path under docs/.
            if self.specifier.contains('*') || self.specifier.contains('?') {
                glob_match(&self.specifier, subject)
            } else {
                subject == self.specifier
            }
        }
    }
}

/// Simple glob matching for permission rules.
fn glob_match(pattern: &str, subject: &str) -> bool {
    if let Ok(re) = glob::Pattern::new(pattern) {
        re.matches(subject)
    } else {
        subject == pattern
    }
}

/// Build a Policy from config strings.
pub fn policy_from_config(
    mode: &str,
    deny: &[String],
    allow: &[String],
    ask: &[String],
) -> Policy {
    let mode = match mode {
        "allow" => Decision::Allow,
        "deny" => Decision::Deny,
        _ => Decision::Ask,
    };

    Policy {
        mode,
        allow: allow.iter().filter_map(|s| Rule::from_str(s).ok()).collect(),
        ask: ask.iter().filter_map(|s| Rule::from_str(s).ok()).collect(),
        deny: deny.iter().filter_map(|s| Rule::from_str(s).ok()).collect(),
    }
}
