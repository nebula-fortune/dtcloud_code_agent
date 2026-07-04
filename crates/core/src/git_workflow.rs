//! Git-centric workflow: the only source of truth for file change history.
//!
//! Aider route: every write-tool call is auto-committed; `/undo` is
//! `git reset --hard HEAD^`; `/diff` is `git diff`. The old in-process
//! snapshot stack (`undo.rs`) is gone — git owns the state machine.
//!
//! All git access goes through the system `git` binary (same as Aider's
//! `GitRepo`). We deliberately do **not** link `git2`/`gix`: it avoids a
//! native-dep footprint and keeps behavior identical to what the user
//! sees on the command line.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Outcome of an auto-commit attempt.
#[derive(Debug, Clone)]
pub enum CommitResult {
    /// A commit was created.
    Committed { sha: String, subject: String },
    /// Nothing to commit (working tree clean).
    Clean,
    /// Git is unavailable or the repo is broken; auto-commit skipped silently.
    Skipped(String),
}

/// A one-line entry in the auto-commit history.
#[derive(Debug, Clone)]
pub struct LogEntry {
    /// Short SHA (7 chars).
    pub sha: String,
    /// Commit subject line.
    pub subject: String,
}

/// Git workflow driver bound to a working directory.
///
/// Created once per session (see `Agent::with_git_workflow`) and reused
/// for the lifetime of that agent. Thread-safe enough for our usage: the
/// agent loop is single-threaded per turn, and the slash-command handlers
/// run while the agent mutex is held.
#[derive(Debug, Clone)]
pub struct GitWorkflow {
    cwd: PathBuf,
    /// Whether auto-commit is on. Toggled by the user or disabled when the
    /// repo is not in a state we can commit to (e.g. mid-merge).
    auto_commit: bool,
}

impl GitWorkflow {
    /// Open or initialize a git workflow rooted at `cwd`.
    ///
    /// If `cwd` is already inside a git work tree, the existing repo is
    /// reused (we never re-init). If it is not, we run `git init` so the
    /// Aider invariant holds — every session has a history source.
    #[must_use]
    pub fn open(cwd: &Path) -> Self {
        let wf = Self {
            cwd: cwd.to_path_buf(),
            auto_commit: true,
        };
        wf.ensure_repo();
        wf
    }

    /// Build a workflow that is *disabled* (no auto-commit, /undo //diff
    /// report "git not configured"). Used when the caller explicitly wants
    /// to opt out (e.g. a sub-agent with `session_id == ""`).
    #[must_use]
    pub fn disabled(cwd: &Path) -> Self {
        Self {
            cwd: cwd.to_path_buf(),
            auto_commit: false,
        }
    }

    /// Whether auto-commit is currently active.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.auto_commit
    }

    /// Idempotently make `cwd` a git work tree. Errors are swallowed: the
    /// workflow just degrades to disabled if git is missing.
    fn ensure_repo(&self) {
        if !self.in_work_tree() {
            // `git init` is quiet and never fatal to our flow.
            let _ = self.git(&["init", "--quiet"]);
            // An initial identity is required for commits to succeed in a
            // fresh repo where the user hasn't configured git yet. We only
            // set it locally (no global side effects).
            let _ = self.git(&["config", "user.name", "dtcloud-code"]);
            let _ = self.git(&["config", "user.email", "agent@dtcloud-code.local"]);
        } else if !self.has_identity() {
            // Existing repo, but no identity configured — patch locally.
            let _ = self.git(&["config", "user.name", "dtcloud-code"]);
            let _ = self.git(&["config", "user.email", "agent@dtcloud-code.local"]);
        }
    }

    /// Stage and commit the given paths with a tool-attributed message.
    ///
    /// Called by `Agent::execute_tool` *after* a write tool succeeds. The
    /// paths are the same set the old `UndoManager` snapshotted before
    /// writes — now we add/commit them after. Empty `paths` is a no-op
    /// `Clean` (e.g. `bash` that happened to touch no tracked file).
    ///
    /// Subject precedence (Aider-style, model-generated summary preferred):
    ///   1. `summary` if non-empty after [`summarize_from`] extraction
    ///      (the model's explanation of what the tool call did)
    ///   2. `<tool>: <relative paths>` fallback (mechanical, always available)
    ///
    /// The body always carries the Aider-style co-authorship trailer.
    pub fn commit_auto(&self, tool: &str, paths: &[PathBuf], summary: Option<&str>) -> CommitResult {
        if !self.auto_commit {
            return CommitResult::Skipped("auto-commit disabled".into());
        }
        if !self.in_work_tree() {
            return CommitResult::Skipped("not a git work tree".into());
        }

        // Stage exactly the files the tool touched. This keeps the auto-commit
        // surgical even when the user has unrelated WIP in the tree — Aider
        // commits the whole tree, but per-path is safer when the agent and a
        // human share a working directory.
        let rel_paths = self.relativize_all(paths);
        if rel_paths.is_empty() {
            // Fall back to `git add -A` so e.g. a `bash` deletion still gets
            // captured. If even that yields no changes, we report Clean.
            if self.git(&["add", "-A"]).is_err() {
                return CommitResult::Skipped("git add -A failed".into());
            }
        } else {
            let mut add_args = vec!["add".to_string()];
            for p in &rel_paths {
                add_args.push(p.clone());
            }
            let add_refs: Vec<&str> = add_args.iter().map(String::as_str).collect();
            // Best-effort stage; a missing path (e.g. already-deleted) should
            // not abort the commit, so we ignore failures here and let the
            // commit step decide.
            let _ = self.git(&add_refs);
        }

        // Subject: prefer the model-generated summary (first sentence, capped);
        // fall back to the mechanical "tool: file1, file2" template when the
        // model gave no usable text (Aider does the same — summary is best
        // effort, the fallback always exists).
        let subject = match summary.map(summarize_from) {
            Some(s) if !s.is_empty() => s,
            _ => {
                let listed = rel_paths.join(", ");
                if listed.is_empty() {
                    format!("{tool}: changes")
                } else {
                    format!("{tool}: {listed}")
                }
            }
        };

        let body =
            "\n\nAuto-committed by dtcloud-code agent.\n\n\
             Co-Authored-By: dtcloud-code (agent) <agent@dtcloud-code.local>";
        let message = format!("{subject}{body}");

        // `--allow-empty` is intentionally NOT set: if the tool made no net
        // change (idempotent edit), we want Clean, not a noise commit.
        let out = self.git(&["commit", "-q", "-m", &message]);
        let out = match out {
            Ok(o) => o,
            Err(e) => {
                // `git commit` returns non-zero when there is nothing staged
                // (code 1) — that is the Clean case, not an error.
                let msg = e.to_string();
                if msg.contains("nothing to commit")
                    || msg.contains("no changes added")
                    || msg.contains("nothing added")
                {
                    return CommitResult::Clean;
                }
                return CommitResult::Skipped(msg);
            }
        };

        // `git commit` with `-q` is silent on success; capture the new SHA.
        let sha = self
            .rev_parse_short()
            .unwrap_or_else(|| "HEAD".to_string());

        let _ = &out; // out is the (empty) stdout buffer
        CommitResult::Committed { sha, subject }
    }

    /// `/undo`: roll back the most recent auto-commit. Equivalent to
    /// Aider's `/undo` which is `git reset --hard HEAD^`.
    ///
    /// Returns `None` if there is no prior commit to undo (already at the
    /// root) or git failed. The returned string is a human description
    /// naming the SHA + subject that was discarded.
    pub fn undo(&self) -> Option<String> {
        if !self.in_work_tree() {
            return None;
        }
        // No HEAD = repo has no commits yet → nothing to undo.
        if self.git(&["rev-parse", "--verify", "--quiet", "HEAD"]).is_err() {
            return None;
        }
        // Capture what we are about to drop for the user-facing message.
        let head_subject = self.head_subject().unwrap_or_default();
        let head_short = self.rev_parse_short().unwrap_or_else(|| "HEAD".into());

        let has_parent = self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD^"])
            .is_ok();

        if has_parent {
            // Common case: roll back one commit, restoring the parent's tree.
            if self.git(&["reset", "--hard", "-q", "HEAD^"]).is_err() {
                return None;
            }
        } else {
            // Root commit: there is no parent to reset to. Drop the ref and
            // remove the files this commit introduced so the worktree returns
            // to its pre-commit (empty) state.
            let files = self
                .git(&["ls-tree", "-r", "--name-only", "HEAD"])
                .unwrap_or_default();
            let _ = self.git(&["update-ref", "-d", "HEAD"]);
            let _ = self.git(&["read-tree", "--empty"]);
            for line in files.lines() {
                let _ = std::fs::remove_file(self.cwd.join(line));
            }
        }
        Some(format!("Undid {head_short}: {head_subject}"))
    }

    /// `/diff`: working-tree diff vs HEAD. Returns the raw `git diff`
    /// output (the Aider contract). After a successful auto-commit the
    /// tree is clean so this is usually empty — it becomes interesting
    /// when the user (or an external process) hand-edits a file between
    /// agent turns, exactly the case Aider surfaces.
    pub fn diff(&self) -> String {
        if !self.in_work_tree() {
            return "(not a git repository)\n".into();
        }
        // Also surface untracked files as additions, matching what a user
        // expects from `/diff` (plain `git diff` hides untracked files).
        self.git(&["add", "-A"]).ok();
        let out = self.git(&["diff", "--cached", "HEAD"]).unwrap_or_default();
        // Re-unstage so we don't surprise the user with a staged tree.
        let _ = self.git(&["reset", "-q"]);
        out
    }

    /// `/changes`: recent auto-commit history, newest first. Caps at
    /// `max` entries so the TUI changes panel stays bounded.
    pub fn log(&self, max: usize) -> Vec<LogEntry> {
        if !self.in_work_tree() {
            return Vec::new();
        }
        let n = max.max(1);
        let out = self.git(&["log", "--format=%h%x09%s", &format!("-n{n}")]);
        match out {
            Ok(text) => text
                .lines()
                .filter_map(|line| {
                    let mut it = line.splitn(2, '\t');
                    let sha = it.next()?.to_string();
                    let subject = it.next()?.to_string();
                    Some(LogEntry { sha, subject })
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }

    // ----- internals -----

    /// Run `git` in `cwd`, capturing combined stdout. Returns the stdout
    /// string on success (exit 0) or an error message containing stderr
    /// otherwise. Stderr is folded into the error so callers can pattern
    /// match on it (e.g. "nothing to commit").
    fn git(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("git")
            .args(["-C"])
            .arg(&self.cwd)
            .args(args)
            .output()
            .map_err(|e| format!("git spawn failed: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let mut msg = String::new();
            if !stderr.is_empty() {
                msg.push_str(stderr.as_ref());
            }
            if !stdout.is_empty() {
                if !msg.is_empty() {
                    msg.push('\n');
                }
                msg.push_str(stdout.as_ref());
            }
            if msg.trim().is_empty() {
                msg = format!("git {:?} failed (exit {:?})", args, out.status.code());
            }
            Err(msg)
        }
    }

    fn in_work_tree(&self) -> bool {
        self.git(&["rev-parse", "--is-inside-work-tree"])
            .map(|s| s.trim() == "true")
            .unwrap_or(false)
    }

    fn has_identity(&self) -> bool {
        self.git(&["config", "user.name"]).is_ok()
            && self.git(&["config", "user.email"]).is_ok()
    }

    fn rev_parse_short(&self) -> Option<String> {
        self.git(&["rev-parse", "--short", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
    }

    fn head_subject(&self) -> Option<String> {
        self.git(&["log", "-1", "--format=%s"])
            .ok()
            .map(|s| s.trim().to_string())
    }

    /// Convert an absolute (or already-relative) path to one relative to
    /// `cwd`, the form `git add` expects. Paths outside the repo or that
    /// cannot be relativized are dropped.
    fn relativize_all(&self, paths: &[PathBuf]) -> Vec<String> {
        let mut out = Vec::with_capacity(paths.len());
        for p in paths {
            let s = p.to_string_lossy();
            if s.is_empty() {
                continue;
            }
            // If absolute, try to strip the cwd prefix; otherwise keep as-is.
            let rel = if p.is_absolute() {
                p.strip_prefix(&self.cwd)
                    .map(|r| r.to_path_buf())
                    .unwrap_or_else(|_| p.clone())
            } else {
                p.clone()
            };
            let r = rel.to_string_lossy().to_string();
            if !r.is_empty() {
                out.push(r);
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Extract a one-line commit subject from the model's free-form tool-call
/// explanation (the assistant text preceding the tool_call). Mirrors Aider's
/// heuristic: take the first sentence, trim it, collapse internal newlines,
/// cap at 72 chars (git's conventional subject width). Returns empty string
/// when there is nothing usable, so the caller falls back to the mechanical
/// `tool: paths` template.
///
/// This is a free function (no `&self`) so it can be unit-tested in isolation
/// and reused by callers that don't hold a `GitWorkflow`.
#[must_use]
pub fn summarize_from(model_text: &str) -> String {
    // Take the first line, then the first sentence within it. The model often
    // explains the edit across multiple sentences; the first is the "what".
    let first_line = model_text.lines().next().unwrap_or("").trim();
    if first_line.is_empty() {
        return String::new();
    }
    // Find the first *real* sentence terminator. Not every `.`/`!`/`?` ends a
    // sentence — the model's narration naturally contains file names
    // (`hello.txt`), numbers (`3.14`), URLs (`example.com`), versions (`v1.2.3`).
    // Heuristic (same family as Aider's): a terminator cluster is a boundary
    // only when followed by whitespace or end-of-line. `split` would both
    // consume the terminator AND treat every dot as a boundary, so we scan
    // char-by-char instead. Known limitation (shared with Aider): genuine
    // abbreviations like "Dr. Smith" still terminate — fixing that needs a
    // dictionary and is out of scope for a commit-subject heuristic.
    let first_sentence: String = {
        let mut chars = first_line.char_indices().peekable();
        let mut boundary_end: Option<usize> = None;
        while let Some((idx, c)) = chars.next() {
            if matches!(c, '.' | '!' | '?') {
                // Consume any consecutive terminators (cluster: "!!!", "?!", "...").
                let mut end = idx + c.len_utf8();
                while let Some(&(_, cc)) = chars.peek() {
                    if matches!(cc, '.' | '!' | '?') {
                        end += cc.len_utf8();
                        chars.next();
                    } else {
                        break;
                    }
                }
                // Boundary iff the cluster is followed by whitespace or EOL.
                let after = first_line[end..].chars().next();
                let is_boundary = match after {
                    None => true,
                    Some(ch) => ch.is_whitespace(),
                };
                if is_boundary {
                    boundary_end = Some(end);
                    break;
                }
                // Otherwise (e.g. "hello.txt") keep scanning.
            }
        }
        match boundary_end {
            Some(end) => first_line[..end].to_string(),
            None => first_line.to_string(),
        }
    };
    let trimmed = first_sentence.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    // Append a period if the extracted sentence has no terminator of its own
    // (i.e. the whole line had none). Sentences that already end in . ! ?
    // are left verbatim.
    let ends_with_punct = trimmed
        .chars()
        .next_back()
        .is_some_and(|c| matches!(c, '.' | '!' | '?'));
    let with_punct = if ends_with_punct {
        trimmed.to_string()
    } else {
        format!("{trimmed}.")
    };
    // Cap at 72 chars on a char boundary (avoid splitting multi-byte glyphs).
    let cap = 72;
    let mut out: String = with_punct.chars().take(cap).collect();
    if with_punct.chars().count() > cap {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build an isolated repo in a fresh temp dir.
    fn fresh_repo() -> (TempDir, GitWorkflow) {
        let dir = std::env::temp_dir().join(format!(
            "gitwf-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let wf = GitWorkflow::open(&dir);
        (TempDir(dir), wf)
    }

    // RAII temp dir so tests clean up.
    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn open_initializes_repo() {
        let (_d, wf) = fresh_repo();
        assert!(wf.in_work_tree());
        assert!(wf.is_enabled());
    }

    #[test]
    fn commit_then_undo_roundtrip() {
        let (_d, wf) = fresh_repo();
        let file = _d.0.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();

        match wf.commit_auto("write_file", std::slice::from_ref(&file), None) {
            CommitResult::Committed { sha, .. } => assert!(!sha.is_empty()),
            other => panic!("expected Committed, got {other:?}"),
        }
        // One commit on the log.
        assert_eq!(wf.log(10).len(), 1);

        // Undo rolls it back AND deletes the file's committed content.
        let msg = wf.undo().expect("undo should succeed");
        assert!(msg.contains("Undid"));
        assert_eq!(wf.log(10).len(), 0);
    }

    #[test]
    fn clean_commit_when_nothing_changed() {
        let (_d, wf) = fresh_repo();
        // Commit once to create HEAD.
        let f = _d.0.join("x.txt");
        std::fs::write(&f, b"v1").unwrap();
        wf.commit_auto("write_file", std::slice::from_ref(&f), None);
        // Re-commit the same content → Clean.
        match wf.commit_auto("write_file", std::slice::from_ref(&f), None) {
            CommitResult::Clean => {}
            other => panic!("expected Clean, got {other:?}"),
        }
    }

    #[test]
    fn diff_shows_uncommitted_change() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("d.txt");
        std::fs::write(&f, b"one").unwrap();
        wf.commit_auto("write_file", std::slice::from_ref(&f), None);
        // Hand-edit after commit.
        std::fs::write(&f, b"two").unwrap();
        let diff = wf.diff();
        assert!(diff.contains("+two"), "diff was: {diff}");
        assert!(diff.contains("-one"));
    }

    #[test]
    fn undo_at_root_returns_none() {
        let (_d, wf) = fresh_repo();
        assert!(wf.undo().is_none(), "undo at empty repo must be None");
    }

    #[test]
    fn disabled_workflow_skips_commit() {
        let dir = std::env::temp_dir().join("gitwf-disabled-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wf = GitWorkflow::disabled(&dir);
        let f = dir.join("z.txt");
        std::fs::write(&f, b"x").unwrap();
        match wf.commit_auto("write_file", &[f], None) {
            CommitResult::Skipped(_) => {}
            other => panic!("expected Skipped, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_caps_to_max() {
        let (_d, wf) = fresh_repo();
        for i in 0..5 {
            let f = _d.0.join(format!("f{i}.txt"));
            std::fs::write(&f, format!("v{i}")).unwrap();
            wf.commit_auto("write_file", &[f], None);
        }
        assert_eq!(wf.log(3).len(), 3, "log should be capped at max");
        assert_eq!(wf.log(100).len(), 5);
    }

    // ---- summarize_from unit tests (pure function, model text → subject) ----

    #[test]
    fn summarize_takes_first_sentence() {
        assert_eq!(summarize_from("Add foo. Then bar."), "Add foo.");
    }

    #[test]
    fn summarize_handles_no_trailing_punct() {
        // No sentence terminator → keep whole (single) line + add period.
        assert_eq!(summarize_from("Refactor the module"), "Refactor the module.");
    }

    #[test]
    fn summarize_takes_first_line_only() {
        // Multi-line model explanation: only the first line matters.
        assert_eq!(
            summarize_from("Fix bug in parser.\nThe bug was caused by …"),
            "Fix bug in parser."
        );
    }

    #[test]
    fn summarize_empty_returns_empty() {
        assert_eq!(summarize_from(""), "");
        assert_eq!(summarize_from("   \n  "), "");
    }

    #[test]
    fn summarize_caps_long_subject() {
        let long = "X".repeat(200);
        let out = summarize_from(&long);
        // 72 chars + ellipsis, on a char boundary (ASCII here so trivial).
        assert_eq!(out.chars().count(), 73);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn summarize_preserves_multibyte_boundary() {
        // 80 Chinese chars: the cap must not split a multi-byte glyph.
        let s = "修".repeat(80);
        let out = summarize_from(&s);
        assert!(out.chars().count() <= 73, "got {} chars", out.chars().count());
        // Each taken char is a whole 修, never a truncated byte sequence.
        assert!(out.chars().all(|c| c == '修' || c == '…'), "got: {out}");
    }

    #[test]
    fn summarize_exclamation_and_question_terminators() {
        assert_eq!(summarize_from("Done! Next."), "Done!");
        assert_eq!(summarize_from("Why? Because."), "Why?");
    }

    #[test]
    fn summarize_ignores_dots_inside_filenames_numbers_urls() {
        // The model's narration naturally mentions the file it is editing,
        // version numbers, URLs, etc. None of those dots end a sentence —
        // so the first sentence must run to the real terminator.
        // Regression for the e2e-discovered bug where "hello.txt" cut the
        // subject at "hello.".
        assert_eq!(
            summarize_from("Create hello.txt with a greeting. More detail."),
            "Create hello.txt with a greeting."
        );
        // Version-like.
        assert_eq!(
            summarize_from("Bump dep from 1.2.3 to 2.0.0. Done."),
            "Bump dep from 1.2.3 to 2.0.0."
        );
        // URL-like.
        assert_eq!(
            summarize_from("Fetch example.com/path. Then parse."),
            "Fetch example.com/path."
        );
        // No real terminator at all (all dots are internal) → whole line + period.
        assert_eq!(summarize_from("Edit src/main.rs"), "Edit src/main.rs.");
    }

    #[test]
    fn commit_auto_uses_model_summary_when_present() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("a.txt");
        std::fs::write(&f, b"v1").unwrap();
        match wf.commit_auto(
            "edit_file",
            std::slice::from_ref(&f),
            Some("Rename foo to bar for clarity. More detail."),
        ) {
            CommitResult::Committed { subject, .. } => {
                assert_eq!(subject, "Rename foo to bar for clarity.");
            }
            other => panic!("expected Committed, got {other:?}"),
        }
        // Verify the summary actually landed in the git log subject.
        assert_eq!(wf.head_subject().as_deref(), Some("Rename foo to bar for clarity."));
    }

    #[test]
    fn commit_auto_falls_back_when_summary_empty() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("b.txt");
        std::fs::write(&f, b"x").unwrap();
        match wf.commit_auto("write_file", std::slice::from_ref(&f), Some("   ")) {
            CommitResult::Committed { subject, .. } => {
                assert!(subject.starts_with("write_file:"), "got: {subject}");
            }
            other => panic!("expected Committed, got {other:?}"),
        }
    }
}
