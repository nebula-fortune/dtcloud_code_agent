//! Integration tests for pure CLI helper functions.
//!
//! These don't need async runtime setup or external services — they exercise
//! the small but error-prone string-processing functions used across the CLI.

use dtcloud_code_cli::commands::editor::clean_editor_output;

#[test]
fn clean_editor_strips_lines_starting_with_hash() {
    // The only thing the cleaner does is drop comment lines (those starting
    // with `#`). Anything else — bash prompts, shell comments, trailing
    // spaces — is left as-is.
    let input = "# top comment\nactual line\n# another comment\n";
    assert_eq!(clean_editor_output(input), "actual line");
}

#[test]
fn clean_editor_only_strips_lines_starting_with_hash_at_column_zero() {
    // The cleaner's filter is `!l.starts_with('#')`. So:
    //   - Lines starting with `#` (column 0) are dropped (comment lines).
    //   - Lines with `#` after other content are KEPT (e.g. URL fragments,
    //     "before # inline" notes).
    //   - Lines with whitespace before `#` are also KEPT — this is current
    //     behavior. A future "smarter" comment detector that uses
    //     `l.trim_start().starts_with('#')` would tighten this; the test
    //     below would fail and prompt a deliberate decision.
    let input = "# top comment\nbefore # inline note\n   # indented (kept)\nkept line\n";
    let out = clean_editor_output(input);
    assert!(!out.contains("top comment"), "got: {out:?}");
    assert!(out.contains("before # inline note"), "got: {out:?}");
    assert!(out.contains("   # indented (kept)"), "got: {out:?}");
    assert!(out.contains("kept line"), "got: {out:?}");
}

#[test]
fn clean_editor_preserves_internal_blank_lines() {
    // Blank lines inside the pasted content must NOT be collapsed.
    let input = "alpha\n\nbeta\n";
    let out = clean_editor_output(input);
    // The cleaner drops `#` lines and then `.trim()`s. The leading/trailing
    // whitespace is gone, but internal blank lines survive.
    assert_eq!(out, "alpha\n\nbeta");
}

#[test]
fn clean_editor_keeps_text_without_comments_unchanged() {
    // Sanity: a clean input should round-trip identically except for the
    // surrounding `trim()` which strips leading/trailing whitespace.
    let input = "line one\nline two\n";
    assert_eq!(clean_editor_output(input), "line one\nline two");
}

#[test]
fn clean_editor_handles_empty_input() {
    assert_eq!(clean_editor_output(""), "");
}

#[test]
fn clean_editor_trims_surrounding_whitespace() {
    // Leading/trailing blank lines and whitespace are stripped (via `.trim()`).
    let input = "\n\n  actual content  \n\n";
    assert_eq!(clean_editor_output(input), "actual content");
}

#[test]
fn clean_editor_all_comments_returns_empty_string() {
    let input = "# line 1\n# line 2\n   \n";
    assert_eq!(clean_editor_output(input), "");
}

#[test]
fn clean_editor_trims_last_line_trailing_whitespace() {
    // `.trim()` runs on the whole joined string, not per-line. So the trailing
    // whitespace at the very end of the last line gets stripped too. This is
    // an implementation detail worth pinning so future refactors don't break
    // it accidentally.
    let input = "hello\nworld   \n";
    let out = clean_editor_output(input);
    assert_eq!(out, "hello\nworld", "got: {out:?}");
}

#[test]
fn clean_editor_preserves_internal_trailing_whitespace() {
    // Trailing whitespace on NON-LAST lines is preserved (trim only touches
    // the very ends of the joined string).
    let input = "hello   \nworld\n";
    let out = clean_editor_output(input);
    assert_eq!(out, "hello   \nworld", "got: {out:?}");
}
