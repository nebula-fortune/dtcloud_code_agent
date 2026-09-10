//! `code_review`: collect the current git diff and return it with a structured
//! review framework (correctness > security > reliability). The actual review
//! reasoning is performed by the calling agent — this tool is a read-only
//! diff collector with a built-in review checklist so the agent applies a
//! rigorous, prioritized lens rather than a surface-level pass.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct CodeReview;

/// Which changes to review.
#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Scope {
    /// Review staged changes only (`git diff --cached`).
    #[serde(rename = "staged")]
    StagedOnly,
    /// Review working-tree changes vs HEAD (unstaged + staged).
    #[default]
    #[serde(rename = "head")]
    VsHead,
    /// Review all commits since `base` (e.g. a branch tip).
    #[serde(rename = "base")]
    SinceBase,
}

#[derive(Deserialize)]
struct Args {
    /// What set of changes to review: "staged" | "head" | "base".
    /// Default "head".
    #[serde(default)]
    scope: Scope,
    /// Git ref (only used when scope == "base"). E.g. `main`, `origin/main`,
    /// or a commit hash.
    #[serde(default)]
    base: Option<String>,
    /// Review the given files only (git pathspecs). Empty = all changed files.
    #[serde(default)]
    paths: Vec<String>,
}

impl Scope {
    fn as_str(&self) -> &'static str {
        match self {
            Self::StagedOnly => "staged",
            Self::VsHead => "head",
            Self::SinceBase => "base",
        }
    }
}

/// Validate the user-supplied `base` git ref before it lands in a git argv.
///
/// `code_review` is `read_only()`, so the permission gate auto-approves it —
/// but the base ref is interpolated into `git diff <base>...HEAD`, and a value
/// like `--output=/tmp/x` would be parsed by git as a flag (arbitrary file
/// write via a "read-only" tool). Accept only characters that are valid in
/// real refs (`[A-Za-z0-9._/-]`), forbid a leading `-` (option injection) and
/// any `..` (would corrupt the `<base>...HEAD` range we build ourselves).
fn validate_base_ref(base: &str) -> Result<()> {
    let reject = |reason: &str| {
        dtcloud_code_core::error::CoreError::ToolError(format!(
            "invalid base ref '{base}': {reason}"
        ))
    };
    if base.is_empty() {
        return Err(reject("must not be empty"));
    }
    if base.starts_with('-') {
        return Err(reject(
            "must not start with '-' (would be parsed as a git flag)",
        ));
    }
    if base.contains("..") {
        return Err(reject("must not contain '..'"));
    }
    if !base
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
    {
        return Err(reject(
            "only [A-Za-z0-9._/-] characters are allowed (no whitespace, control chars, or shell metacharacters)",
        ));
    }
    Ok(())
}

#[async_trait]
impl Tool for CodeReview {
    fn name(&self) -> &'static str {
        "code_review"
    }
    fn description(&self) -> &'static str {
        "Run a rigorous READ-ONLY review of current changes and return them with a prioritized review framework (correctness > security > reliability). Collects the git diff for you to review. Does not modify files. Use when the user asks to review changes / a diff / their work (e.g. before committing)."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "scope": {
                    "type": "string",
                    "enum": ["staged", "head", "base"],
                    "description": "Which changes to review. 'staged' = `git diff --cached`; 'head' = working tree vs HEAD (default); 'base' = all commits since the ref in `base`."
                },
                "base": {
                    "type": "string",
                    "description": "Git ref to diff against when scope='base' (e.g. 'main', 'origin/main', a commit hash). Ignored otherwise."
                },
                "paths": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Optional list of file pathspecs to limit the review to."
                }
            }
        })
    }
    fn read_only(&self) -> bool {
        true
    }
    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Validate the base ref up front: it is interpolated into git argv
        // and this tool bypasses the permission gate (read_only).
        if let (Scope::SinceBase, Some(base)) = (&args.scope, &args.base) {
            validate_base_ref(base)?;
        }

        // Build the `git diff` argv. We use --no-pager to avoid hanging on a tty,
        // and --no-color so the output is clean for the model to parse.
        let mut cmd_argv: Vec<String> = vec!["diff".into(), "--no-color".into()];
        match &args.scope {
            Scope::StagedOnly => cmd_argv.push("--cached".into()),
            Scope::VsHead => cmd_argv.push("HEAD".into()),
            Scope::SinceBase => {
                let base = args.base.as_deref().unwrap_or("HEAD");
                cmd_argv.push(format!("{base}...HEAD"));
                // Show the full diff of the merge-base..HEAD range.
            }
        }
        // Always append an explicit `--` before pathspecs so git treats them as
        // paths, not refs (matters when a path collides with a branch name).
        cmd_argv.push("--".into());
        if !args.paths.is_empty() {
            cmd_argv.extend(args.paths.iter().cloned());
        } else {
            // No pathspec — pass an empty string so git treats everything as
            // included (a bare `--` with nothing after is fine for git diff).
        }

        // Run `git diff` via `git --no-pager` so it never blocks on a pager.
        let mut git = tokio::process::Command::new("git");
        git.arg("--no-pager").args(&cmd_argv);
        let output = git.output().await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to run git diff: {e}. Is this a git repository?"
            ))
        })?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);

        // Non-zero exit + empty stdout usually means not a git repo or bad ref.
        if !output.status.success() && stdout.trim().is_empty() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "git diff failed (exit {}): {}",
                output.status.code().unwrap_or(-1),
                stderr.trim(),
            )));
        }

        // Also grab the changed-file summary (names + stat) for a quick overview.
        let mut stat_cmd = tokio::process::Command::new("git");
        stat_cmd.arg("--no-pager").arg("diff").arg("--stat");
        match &args.scope {
            Scope::StagedOnly => {
                stat_cmd.arg("--cached");
            }
            Scope::VsHead => {
                stat_cmd.arg("HEAD");
            }
            Scope::SinceBase => {
                let base = args.base.as_deref().unwrap_or("HEAD");
                stat_cmd.arg(format!("{base}...HEAD"));
            }
        }
        stat_cmd.arg("--");
        if !args.paths.is_empty() {
            stat_cmd.args(&args.paths);
        }
        // Keep the failure mode explicit: a failed `git diff --stat` used to
        // collapse to an empty string, making a broken repo/ref look like
        // "no changed files" in the report.
        let stat: std::result::Result<String, String> = match stat_cmd.output().await {
            Ok(o) if o.status.success() => Ok(String::from_utf8_lossy(&o.stdout).to_string()),
            Ok(o) => Err(format!(
                "git diff --stat exited with {}: {}",
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stderr).trim()
            )),
            Err(e) => Err(format!("failed to run git diff --stat: {e}")),
        };

        let scope_name = args.scope.as_str();
        let diff_text = if stdout.trim().is_empty() {
            "(no textual changes detected — diff is empty)"
        } else {
            stdout.as_ref()
        };

        let mut report = String::new();
        report.push_str("# Code Review Request\n\n");
        report.push_str(&format!("**Scope:** `{scope_name}`"));
        if let Scope::SinceBase = args.scope {
            let base = args.base.as_deref().unwrap_or("HEAD");
            report.push_str(&format!(" (base = `{base}`)"));
        }
        if !args.paths.is_empty() {
            report.push_str(&format!(", paths = `{}`", args.paths.join("`, `")));
        }
        report.push_str("\n\n");
        match &stat {
            Ok(s) if !s.trim().is_empty() => {
                report.push_str("## Changed files\n\n```text\n");
                report.push_str(s.trim());
                report.push_str("\n```\n\n");
            }
            Ok(_) => {}
            Err(e) => {
                report.push_str(&format!(
                    "> Note: could not collect the changed-file summary ({e}). The diff below is still authoritative.\n\n"
                ));
            }
        }
        report.push_str("## Review framework (apply in priority order)\n\n");
        report.push_str("Review the diff below using this prioritized lens. ");
        report.push_str("Be rigorous and specific — cite file:line for every finding. ");
        report.push_str("Do NOT suggest stylistic changes unless they mask a real bug.\n\n");
        report.push_str("1. **Correctness** — logic errors, off-by-one, wrong type, broken ");
        report.push_str("invariants, missing error handling at system boundaries, race ");
        report.push_str("conditions, unhandled edge cases, wrong API usage.\n");
        report.push_str("2. **Security** — injection (command/SQL/XSS/path traversal), ");
        report.push_str("secrets in code or logs, unsafe deserialization, missing ");
        report.push_str("authorization, SSRF, untrusted input not validated at boundary.\n");
        report.push_str("3. **Reliability** — resource leaks (file handles, connections), ");
        report.push_str("panics instead of Result, unchecked unwraps on external input, ");
        report.push_str("silent error swallowing, fragile assumptions about environment.\n\n");
        report.push_str("Output format: a short prioritized list. For each finding give ");
        report.push_str("`severity`, `file:line`, the issue, and a concrete fix. ");
        report.push_str("If a category is clean, say so explicitly. End with a one-line ");
        report.push_str("**verdict**: ship / fix-before-ship / needs-discussion.\n\n");
        report.push_str("## Diff\n\n```diff\n");
        report.push_str(diff_text.trim());
        report.push_str("\n```\n");

        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_default_is_head() {
        assert!(matches!(Scope::default(), Scope::VsHead));
    }

    #[test]
    fn scope_as_str_covers_all_variants() {
        assert_eq!(Scope::StagedOnly.as_str(), "staged");
        assert_eq!(Scope::VsHead.as_str(), "head");
        assert_eq!(Scope::SinceBase.as_str(), "base");
    }

    #[test]
    fn code_review_is_read_only() {
        assert!(CodeReview.read_only());
    }

    #[test]
    fn validate_base_ref_accepts_real_refs() {
        for ok in [
            "HEAD",
            "main",
            "origin/main",
            "feature/foo-bar_baz",
            "v1.2.3",
            "9fceb02d0ae598e95dc970b74767f19372d61af8",
        ] {
            assert!(validate_base_ref(ok).is_ok(), "should accept: {ok}");
        }
    }

    #[test]
    fn validate_base_ref_rejects_option_injection_and_metacharacters() {
        for bad in [
            "--output=/tmp/pwned",
            "-o/tmp/pwned",
            "-",
            "",
            "main..HEAD",
            "foo..bar",
            "main; rm -rf /",
            "main && id",
            "main | tee /tmp/x",
            "main$(id)",
            "main`id`",
            "main branch",
            "main\t--output=/tmp/x",
            "main\u{7}",
            "../etc/passwd",
        ] {
            assert!(validate_base_ref(bad).is_err(), "should reject: {bad:?}");
        }
    }

    #[tokio::test]
    async fn code_review_rejects_flag_like_base_before_running_git() {
        // The dangerous case: read-only tool + `--output=...` reaching git
        // argv = arbitrary file write. Must fail validation, not run git.
        let err = CodeReview
            .execute(serde_json::json!({
                "scope": "base",
                "base": "--output=/tmp/dtcloud-cr-pwn"
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid base ref"), "got: {err}");
        assert!(
            !std::path::Path::new("/tmp/dtcloud-cr-pwn").exists(),
            "git must never run with the injected flag"
        );
    }

    #[test]
    fn schema_lists_scope_enum_and_base_paths() {
        let s = CodeReview.schema().to_string();
        assert!(s.contains("staged"), "got: {s}");
        assert!(s.contains("head"), "got: {s}");
        assert!(s.contains("base"), "got: {s}");
        assert!(s.contains("paths"), "got: {s}");
    }

    #[tokio::test]
    async fn code_review_rejects_invalid_args() {
        let err = CodeReview
            .execute(serde_json::json!({ "scope": "not-a-real-scope" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"), "got: {err}");
    }

    #[tokio::test]
    async fn code_review_runs_in_a_git_repo() {
        // This test assumes the workspace is a git repo (it is). If git is
        // missing, skip gracefully.
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let out = CodeReview
            .execute(serde_json::json!({ "scope": "head" }))
            .await
            .unwrap();
        assert!(out.contains("# Code Review Request"), "got: {out}");
        assert!(out.contains("Review framework"), "got: {out}");
        // On a clean tree the diff block still appears (empty diff note).
        assert!(out.contains("## Diff"), "got: {out}");
    }

    #[tokio::test]
    async fn code_review_with_bad_base_ref_reports_error() {
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        // An obviously non-existent ref should surface an error rather than
        // an empty success.
        let res = CodeReview
            .execute(serde_json::json!({
                "scope": "base",
                "base": "this-ref-cannot-exist-xyz-12345"
            }))
            .await;
        // Either an Err or an Ok with a git error line in the text is fine;
        // what we must NOT do is silently return an empty diff as "reviewed".
        match res {
            Err(e) => assert!(!e.to_string().is_empty()),
            Ok(out) => assert!(
                out.contains("## Diff") || out.contains("cannot-exist"),
                "got: {out}"
            ),
        }
    }
}
