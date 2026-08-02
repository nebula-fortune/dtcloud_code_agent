//! Pure helpers for the agent module — no `Agent` struct access, no I/O.
//!
//! Kept separate from `mod.rs` so the agent's pure logic (string parsing,
//! canonicalisation) is unit-testable in isolation and doesn't pull in the
//! full agent dependency tree.

/// Canonical tool family name used for permission / ACL matching.
///
/// Maps every concrete tool name onto a small set of user-facing family names
/// (`edit` / `read` / `bash`) so that skill `allowed-tools` entries like
/// `edit` or `read` cover all concrete variants (`edit_file`, `write_file`,
/// `read_file`, `glob`, …). Mirrors `permission::gate::canonical_family` —
/// `core` cannot depend on `permission` (依赖方向 permission → core 反向),
/// so the two copies are kept manually in sync.
pub(crate) fn canonical_family(tool_name: &str) -> String {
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
    // specific tool (e.g. `web_fetch`), just without case sensitivity.
    lower
}

/// Extract the `<!--skill-acl:tool1,tool2-->` trailer a `use_skill` tool
/// result appends when the skill has non-empty `allowed_tools`. Returns
/// `(clean_content, Some(allowed_tools))` when the trailer is present,
/// `(content unchanged, None)` when it isn't. The trailer is stripped from
/// the content the model sees so the marker doesn't leak into the prompt.
pub(crate) fn extract_skill_acl(content: &str) -> (String, Option<Vec<String>>) {
    const MARKER: &str = "<!--skill-acl:";
    let start = content.rfind(MARKER);
    let Some(start) = start else {
        return (content.to_string(), None);
    };
    let after_open = start + MARKER.len();
    let Some(rel_end) = content[after_open..].find("-->") else {
        // Unclosed marker — leave content untouched, no ACL.
        return (content.to_string(), None);
    };
    let end = after_open + rel_end;
    let tools_str = &content[after_open..end];
    let tools: Vec<String> = tools_str
        .split([' ', ','])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    // Build clean content: everything before the marker + everything after
    // `-->`, trimming the single `\n` that `use_skill` inserts before the
    // trailer so we don't leave a dangling blank line.
    let before = content[..start].trim_end_matches('\n');
    let after = &content[end + 3..];
    let mut clean = String::with_capacity(before.len() + after.len());
    clean.push_str(before);
    clean.push_str(after);
    (clean, Some(tools))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_family_edit_variants() {
        assert_eq!(canonical_family("edit_file"), "edit");
        assert_eq!(canonical_family("write_file"), "edit");
        assert_eq!(canonical_family("apply_patch"), "edit");
        assert_eq!(canonical_family("EDIT_FILE"), "edit"); // case-insensitive
    }

    #[test]
    fn canonical_family_read_variants() {
        assert_eq!(canonical_family("read_file"), "read");
        assert_eq!(canonical_family("read_image"), "read");
        assert_eq!(canonical_family("ls"), "read");
        assert_eq!(canonical_family("grep"), "read");
    }

    #[test]
    fn canonical_family_bash_and_passthrough() {
        assert_eq!(canonical_family("bash"), "bash");
        // Unknown tool — return the lowercased name so the user can still
        // target a specific tool (e.g. `web_fetch`) without case sensitivity.
        assert_eq!(canonical_family("web_fetch"), "web_fetch");
        assert_eq!(canonical_family("WEB_FETCH"), "web_fetch");
    }

    #[test]
    fn extract_skill_acl_present() {
        // The trailer is preceded by a single `\n` (the body line) which the
        // function trims off (`trim_end_matches('\n')`). The trailing `\n`
        // after `-->` is preserved as part of `after`. Net result: the body
        // content with the marker stripped, leaving only the surrounding
        // whitespace intact.
        let (clean, acl) = extract_skill_acl("hello\n<!--skill-acl:read,edit-->\n");
        assert_eq!(clean, "hello\n");
        assert_eq!(acl, Some(vec!["read".to_string(), "edit".to_string()]));
    }

    #[test]
    fn extract_skill_acl_absent() {
        let (clean, acl) = extract_skill_acl("hello world");
        assert_eq!(clean, "hello world");
        assert_eq!(acl, None);
    }

    #[test]
    fn extract_skill_acl_unclosed_leaves_untouched() {
        let (clean, acl) = extract_skill_acl("hello\n<!--skill-acl:read,edit");
        assert_eq!(clean, "hello\n<!--skill-acl:read,edit");
        assert_eq!(acl, None);
    }

    #[test]
    fn extract_skill_acl_handles_spaces_and_commas() {
        let (clean, acl) = extract_skill_acl("body<!--skill-acl:read, edit, bash-->\n");
        // No `\n` between body and marker → no trimming → trailing `\n` kept.
        assert_eq!(clean, "body\n");
        assert_eq!(
            acl,
            Some(vec![
                "read".to_string(),
                "edit".to_string(),
                "bash".to_string()
            ])
        );
    }

    #[test]
    fn extract_skill_acl_trims_trailing_newline() {
        // The body has a `\n` before the marker which gets trimmed; the
        // `\n` after `-->` is preserved verbatim.
        let (clean, _) = extract_skill_acl("body\n<!--skill-acl:read-->\n");
        assert_eq!(clean, "body\n");
    }
}
