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

        if let Some(open) = s.find('(') {
            // "Tool(spec)" form. The whole string must end in ')' so the
            // parens are balanced; otherwise it's malformed (e.g.
            // "Bash(go test:*" with a missing close paren). The previous code
            // had a dead branch (`rest.strip_suffix("(")` that was always
            // `None` because `:` `*` had already been stripped) in its place
            // and silently accepted these.
            if !s.ends_with(')') {
                return Err(format!("invalid rule '{s}': missing closing parenthesis"));
            }
            let tool = s[..open].to_string();
            let inner = &s[open + 1..s.len() - 1];

            // A prefix rule is one whose spec ends in ":*", i.e. the rule has
            // the canonical form "Tool(prefix:*)". Detect it on the *inner*
            // spec, not on the whole string (the whole string ends in ')').
            if let Some(prefix) = inner.strip_suffix(":*") {
                // Empty prefix "Tool(:*)" is meaningless — reject it.
                if prefix.is_empty() {
                    return Err(format!("invalid rule '{s}': empty prefix"));
                }
                // Keep the ":*" suffix in the specifier to match the
                // historical/serialized Rule shape; the matcher trims it off.
                Ok(Rule {
                    raw,
                    tool,
                    specifier: format!("{prefix}:*"),
                    is_prefix: true,
                })
            } else {
                // Exact / glob rule ("Edit(docs/**)").
                Ok(Rule {
                    raw,
                    tool,
                    specifier: inner.to_string(),
                    is_prefix: false,
                })
            }
        } else {
            // No parens: a bare family rule ("Bash"). A bare prefix marker
            // without parens ("go test:*") is ambiguous — there's no tool
            // family — so reject it rather than silently treating it as a
            // family rule named "go test:*".
            if s.ends_with(":*") {
                return Err(format!(
                    "invalid rule '{s}': prefix rule must be of the form Tool(prefix:*)"
                ));
            }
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
    #[must_use]
    pub fn decide(&self, tool_name: &str, read_only: bool, subject: &str) -> Decision {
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
    #[must_use]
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
#[must_use]
pub fn policy_from_config(mode: &str, deny: &[String], allow: &[String], ask: &[String]) -> Policy {
    let mode = match mode {
        "allow" => Decision::Allow,
        "deny" => Decision::Deny,
        _ => Decision::Ask,
    };

    Policy {
        mode,
        allow: allow
            .iter()
            .filter_map(|s| Rule::from_str(s).ok())
            .collect(),
        ask: ask.iter().filter_map(|s| Rule::from_str(s).ok()).collect(),
        deny: deny.iter().filter_map(|s| Rule::from_str(s).ok()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_rule_valid() {
        // Canonical prefix rule: must parse to tool="Bash", spec="go test:*".
        // The specifier keeps its ":*" suffix (historical Rule shape; the
        // matcher trims it off at match time).
        let r = Rule::from_str("Bash(go test:*)").expect("valid prefix rule");
        assert_eq!(r.tool, "Bash");
        assert_eq!(r.specifier, "go test:*");
        assert!(r.is_prefix);
        // And it actually matches.
        assert!(r.matches("Bash", "go test ./..."));
        assert!(!r.matches("Bash", "cargo test"));
    }

    #[test]
    fn prefix_rule_missing_close_paren_rejected() {
        // "Bash(go test:*" is missing the closing paren — previously this was
        // silently misparsed; now it must be an error.
        let res = Rule::from_str("Bash(go test:*");
        assert!(
            res.is_err(),
            "missing close paren must be rejected: {res:?}"
        );
    }

    #[test]
    fn prefix_rule_no_parens_rejected() {
        // "go test:*" has no parens at all — a bare prefix rule is ambiguous
        // (no tool family) and must be rejected, not treated as a family rule.
        let res = Rule::from_str("go test:*");
        assert!(
            res.is_err(),
            "bare prefix rule without parens must be rejected: {res:?}"
        );
    }

    #[test]
    fn family_rule_and_glob_rule_still_parse() {
        // Non-prefix forms must keep working.
        let family = Rule::from_str("Bash").unwrap();
        assert_eq!(family.tool, "Bash");
        assert!(family.specifier.is_empty());
        assert!(!family.is_prefix);

        let glob = Rule::from_str("Edit(docs/**)").unwrap();
        assert_eq!(glob.tool, "Edit");
        assert_eq!(glob.specifier, "docs/**");
        assert!(!glob.is_prefix);
    }

    #[test]
    fn empty_rule_creates_empty_tool() {
        let r = Rule::from_str("").unwrap();
        assert_eq!(r.tool, "");
        assert!(r.specifier.is_empty());
    }

    #[test]
    fn empty_parens_creates_family_rule() {
        // "Tool()" is a family rule with empty specifier = matches any call
        let r = Rule::from_str("Tool()").unwrap();
        assert_eq!(r.tool, "Tool");
        assert!(r.specifier.is_empty());
        assert!(r.matches("Tool", "anything"));
    }

    #[test]
    fn empty_prefix_rejected() {
        let res = Rule::from_str("Bash(:*)");
        assert!(res.is_err(), "empty prefix must be rejected: {res:?}");
    }

    #[test]
    fn matches_case_insensitive() {
        let r = Rule::from_str("bash(ls)").unwrap();
        assert!(r.matches("Bash", "ls"));
        assert!(r.matches("bash", "ls"));
        assert!(!r.matches("Edit", "ls"));
    }

    #[test]
    fn matches_no_specifier() {
        let r = Rule::from_str("Bash").unwrap();
        assert!(r.matches("Bash", "anything"));
        assert!(r.matches("Bash", ""));
    }

    #[test]
    fn matches_exact_specifier() {
        let r = Rule::from_str("Edit(src/main.rs)").unwrap();
        assert!(r.matches("Edit", "src/main.rs"));
        assert!(!r.matches("Edit", "src/other.rs"));
    }

    #[test]
    fn matches_glob_specifier() {
        let r = Rule::from_str("Edit(src/**)").unwrap();
        assert!(r.matches("Edit", "src/main.rs"));
        assert!(r.matches("Edit", "src/lib/mod.rs"));
        assert!(!r.matches("Edit", "other/file.rs"));
    }

    #[test]
    fn decide_deny_overrides_ask() {
        let deny_rule = Rule::from_str("Bash(rm:*)").expect("valid prefix rule");
        let policy = Policy {
            mode: Decision::Allow,
            allow: vec![],
            ask: vec![Rule::from_str("Bash(ls)").unwrap()],
            deny: vec![deny_rule],
        };
        assert_eq!(policy.decide("Bash", false, "rm -rf /"), Decision::Deny);
        assert_eq!(policy.decide("Bash", false, "ls"), Decision::Ask);
        assert_eq!(policy.decide("Bash", false, "cargo test"), Decision::Allow);
    }

    #[test]
    fn decide_read_only_fallback() {
        let policy = Policy {
            mode: Decision::Deny,
            allow: vec![],
            ask: vec![],
            deny: vec![],
        };
        // Read-only tools default to Allow even when mode is Deny
        assert_eq!(policy.decide("read_file", true, ""), Decision::Allow);
        // Write tools use the fallback mode
        assert_eq!(policy.decide("write_file", false, ""), Decision::Deny);
    }

    #[test]
    fn policy_from_config_modes() {
        let p = policy_from_config("allow", &[], &[], &[]);
        assert_eq!(p.mode, Decision::Allow);
        let p = policy_from_config("deny", &[], &[], &[]);
        assert_eq!(p.mode, Decision::Deny);
        let p = policy_from_config("ask", &[], &[], &[]);
        assert_eq!(p.mode, Decision::Ask);
        let p = policy_from_config("unknown", &[], &[], &[]);
        assert_eq!(p.mode, Decision::Ask);
    }

    #[test]
    fn glob_match_invalid_pattern_falls_back() {
        // Invalid glob pattern like "[invalid" falls back to exact match
        assert!(glob_match("[invalid", "[invalid"));
        assert!(!glob_match("[invalid", "something"));
    }
}
