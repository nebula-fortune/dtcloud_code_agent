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
    /// Generic fallback mode when no rule matches and no axis override applies.
    pub mode: Decision,
    /// Per-axis override for file-editing tools (family `edit`). When set,
    /// this takes precedence over [`Policy::mode`] for edits. This is the
    /// ZCode "Auto Edit" axis: edit auto + command still ask.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_mode: Option<Decision>,
    /// Per-axis override for shell commands (family `bash`). When set, this
    /// takes precedence over [`Policy::mode`] for bash calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bash_mode: Option<Decision>,
    /// Always-allowed rules.
    pub allow: Vec<Rule>,
    /// Ask-first rules.
    pub ask: Vec<Rule>,
    /// Always-denied rules.
    pub deny: Vec<Rule>,
}

impl Policy {
    /// Decide whether to allow/ask/deny a tool call.
    /// Priority: deny > ask > allow > axis-fallback > mode-fallback.
    ///
    /// `tool_name` here is the *canonical family* (see `gate::canonical_family`):
    /// `edit` for write/edit tools, `bash` for shell, `read` for read-only
    /// tools, or a raw lowercased name otherwise. The per-axis overrides
    /// (`edit_mode` / `bash_mode`) apply only to those two families; everything
    /// else falls back to [`Policy::mode`].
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
        // Per-axis override (the ZCode/Codex dual axis): if the policy carries
        // an explicit decision for this family, use it instead of the generic
        // fallback mode. This is what lets `--ask-for-approval on-request`
        // mean "auto-apply edits, still ask before bash".
        let lower = tool_name.to_ascii_lowercase();
        if lower == "edit" {
            if let Some(d) = self.edit_mode {
                return d;
            }
        } else if lower == "bash" {
            if let Some(d) = self.bash_mode {
                return d;
            }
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

    /// Whether an *exact* (non-prefix) allow rule matches this family+subject.
    /// Used by the gate to distinguish a prior exact AllowAlways on a compound
    /// bash command (safe to honor) from a prefix rule (must still downgrade to
    /// Ask). Prefix rules and globs are intentionally excluded here.
    #[must_use]
    pub fn exact_allow_match(&self, tool_name: &str, subject: &str) -> bool {
        self.allow
            .iter()
            .any(|r| !r.is_prefix && r.matches(tool_name, subject))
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
        // For bash, the subject is arity-normalized by `extract_subject`
        // (e.g. `rm -rf /` → `rm`, dropping flags). The rule's specifier must
        // be normalized the same way, or a deny rule like `Bash(rm -rf:*)`
        // would never match the flag-stripped subject `rm` — silently
        // defeating the rule. If normalization yields empty (specifier was
        // all flags, e.g. `Bash(-rf:*)`), fall back to the raw specifier to
        // avoid matching every bash call.
        let is_bash = self.tool.eq_ignore_ascii_case("bash");
        let norm_spec = |s: &str| -> String {
            if is_bash {
                // Compound bash specifiers/subjects (含 `&&`/`|`/`;` 等) 绝对不能
                // 走 arity 归一化——归一化会把 `a && b` 塌缩成首个 token `a`，
                // 于是精确规则 `Bash(a && b)` 会错误匹配 `a && evil`，构成
                // prompt-injection 逃逸。compound 必须逐字符精确比较。
                if crate::bash_safety::has_command_separator(s) {
                    return s.to_string();
                }
                let n = crate::arity::normalize_bash_command(s);
                if n.is_empty() {
                    s.to_string()
                } else {
                    n
                }
            } else {
                s.to_string()
            }
        };
        if self.is_prefix {
            // Prefix match: "go test:*" matches "go test ./..."
            let prefix = self.specifier.trim_end_matches(":*");
            subject.starts_with(&norm_spec(prefix))
        } else {
            // Glob-style match: "docs/**" matches any path under docs/.
            if self.specifier.contains('*') || self.specifier.contains('?') {
                glob_match(&self.specifier, subject)
            } else {
                subject == norm_spec(&self.specifier)
            }
        }
    }
}

/// Simple glob matching for permission rules.
pub(crate) fn glob_match(pattern: &str, subject: &str) -> bool {
    if let Ok(re) = glob::Pattern::new(pattern) {
        re.matches(subject)
    } else {
        subject == pattern
    }
}

/// Parse a slice of rule strings into [`Rule`]s, logging and dropping any
/// that fail to parse instead of silently discarding them.
fn parse_rules(rules: &[String]) -> Vec<Rule> {
    rules
        .iter()
        .filter_map(|s| match Rule::from_str(s) {
            Ok(rule) => Some(rule),
            Err(e) => {
                tracing::warn!(rule = %s, err = %e, "dropping invalid permission rule");
                None
            }
        })
        .collect()
}

/// Build a Policy from config strings.
#[must_use]
pub fn policy_from_config(mode: &str, deny: &[String], allow: &[String], ask: &[String]) -> Policy {
    let mode = decision_from_mode_str(mode);

    Policy {
        mode,
        edit_mode: None,
        bash_mode: None,
        allow: parse_rules(allow),
        ask: parse_rules(ask),
        deny: parse_rules(deny),
    }
}

/// Build a dual-axis policy (Tier 5A): generic fallback `mode` plus optional
/// per-family overrides for `edit` and `bash`. Either override may be `None`
/// to inherit the generic mode. This is what `ApprovalPolicy::OnRequest`
/// (ZCode "Auto Edit") maps onto: edit auto + command still ask.
#[must_use]
pub fn policy_from_config_dual(
    mode: &str,
    edit_mode: Option<&str>,
    bash_mode: Option<&str>,
    deny: &[String],
    allow: &[String],
    ask: &[String],
) -> Policy {
    Policy {
        mode: decision_from_mode_str(mode),
        edit_mode: edit_mode.map(decision_from_mode_str),
        bash_mode: bash_mode.map(decision_from_mode_str),
        allow: parse_rules(allow),
        ask: parse_rules(ask),
        deny: parse_rules(deny),
    }
}

/// Map a config mode string to a [`Decision`]. "allow"→Allow, "deny"→Deny,
/// anything else (incl. "ask" and unknown)→Ask.
fn decision_from_mode_str(mode: &str) -> Decision {
    match mode {
        "allow" => Decision::Allow,
        "deny" => Decision::Deny,
        _ => Decision::Ask,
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
    fn bash_prefix_specifier_is_normalized_like_subject() {
        // 回归: bash 的 subject 被 arity 归一化去掉 flag（`rm -rf /` → `rm`），
        // 规则 specifier 必须同样归一化，否则 `Bash(rm -rf:*)` 永远匹配不上 `rm`，
        // deny 规则静默失效。
        let r = Rule::from_str("Bash(rm -rf:*)").unwrap();
        assert!(
            r.matches("Bash", "rm"),
            "rm -rf:* should match normalized rm"
        );
        assert!(
            !r.matches("Bash", "ls"),
            "should not match unrelated command"
        );
        // `git push:*` 仍正常匹配 `git push`（无 flag 时归一化保持原样）。
        let r2 = Rule::from_str("Bash(git push:*)").unwrap();
        assert!(r2.matches("Bash", "git push"));
        assert!(!r2.matches("Bash", "git"));
    }

    #[test]
    fn bash_exact_specifier_is_normalized_like_subject() {
        // 精确形式同样要对齐归一化。
        let r = Rule::from_str("Bash(rm -rf)").unwrap();
        assert!(r.matches("Bash", "rm"));
        assert!(!r.matches("Bash", "rmdir"));
    }

    #[test]
    fn decide_deny_overrides_ask() {
        let deny_rule = Rule::from_str("Bash(rm:*)").expect("valid prefix rule");
        let policy = Policy {
            mode: Decision::Allow,
            edit_mode: None,
            bash_mode: None,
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
            edit_mode: None,
            bash_mode: None,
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

    #[test]
    fn policy_from_config_single_axis_has_no_overrides() {
        // The legacy single-axis ctor must not set axis overrides, otherwise
        // upgrading existing call sites would silently change behaviour.
        let p = policy_from_config("ask", &[], &[], &[]);
        assert_eq!(p.mode, Decision::Ask);
        assert!(
            p.edit_mode.is_none(),
            "single-axis ctor must leave edit_mode unset"
        );
        assert!(
            p.bash_mode.is_none(),
            "single-axis ctor must leave bash_mode unset"
        );
    }

    #[test]
    fn policy_from_config_dual_sets_axes() {
        // Tier 5A: edit auto + command still ask (ZCode "Auto Edit").
        let p = policy_from_config_dual("ask", Some("allow"), Some("ask"), &[], &[], &[]);
        assert_eq!(p.mode, Decision::Ask);
        assert_eq!(p.edit_mode, Some(Decision::Allow));
        assert_eq!(p.bash_mode, Some(Decision::Ask));
        // Edit tools fall through to the edit override, not the generic mode.
        assert_eq!(p.decide("edit", false, ""), Decision::Allow);
        // Bash falls through to the bash override.
        assert_eq!(p.decide("bash", false, ""), Decision::Ask);
    }

    #[test]
    fn dual_axis_override_only_affects_its_family() {
        // edit=allow, bash unset → bash uses the generic mode (deny here).
        let p = policy_from_config_dual("deny", Some("allow"), None, &[], &[], &[]);
        assert_eq!(p.decide("edit", false, ""), Decision::Allow);
        assert_eq!(p.decide("bash", false, ""), Decision::Deny);
        // An unknown family always uses the generic mode regardless of axes.
        assert_eq!(p.decide("webfetch", false, ""), Decision::Deny);
    }

    #[test]
    fn dual_axis_deny_rule_still_overrides_axis_allow() {
        // The deny list always wins, even over an edit=allow axis override.
        let deny = vec!["Edit(secrets/**)".to_string()];
        let p = policy_from_config_dual("ask", Some("allow"), None, &deny, &[], &[]);
        assert_eq!(p.decide("edit", false, "secrets/key.pem"), Decision::Deny);
        // An edit outside the deny path still auto-applies.
        assert_eq!(p.decide("edit", false, "src/main.rs"), Decision::Allow);
    }
}
