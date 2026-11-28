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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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

/// [`GitWorkflow::push_auto`] 的结果（autopilot 每轮 turn 后推送）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// 推送成功，带「分支 → (N commits)」摘要。
    Pushed(String),
    /// 没有待推送的提交。
    UpToDate,
    /// 当前在 master / main：**拒绝自动推送**（提交不受影响）。
    RefusedDefaultBranch(String),
    /// 环境原因没法推（非 work tree、detached HEAD…），带原因。
    Skipped(String),
    /// 推送失败（远端不可达 / 被拒…），带 stderr 首行；链继续。
    Failed(String),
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
    /// Whether auto-commit is on. Toggled by the user, disabled when the
    /// repo is not in a state we can commit to (e.g. mid-merge), and
    /// auto-disabled when `git add` starts failing (staging errors make
    /// auto-commit untrustworthy). Interior-mutable because `commit_auto`
    /// runs through a shared `Arc<GitWorkflow>` (`&self`).
    auto_commit: Arc<AtomicBool>,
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
            auto_commit: Arc::new(AtomicBool::new(true)),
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
            auto_commit: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether auto-commit is currently active.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        self.auto_commit.load(Ordering::Relaxed)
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
    /// Commit subject format mirrors Aider's convention:
    /// `<tool>: <relative paths>`. The body carries the full Aider-style
    /// co-authorship trailer.
    pub fn commit_auto(
        &self,
        tool: &str,
        paths: &[PathBuf],
        summary: Option<&str>,
    ) -> CommitResult {
        if !self.is_enabled() {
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
            if let Err(e) = self.git(&["add", "-A"]) {
                tracing::warn!(tool, error = %e, "auto-commit: git add -A failed");
                return CommitResult::Skipped(format!("git add -A failed: {e}"));
            }
        } else {
            let mut add_args = vec!["add".to_string()];
            for p in &rel_paths {
                add_args.push(p.clone());
            }
            let add_refs: Vec<&str> = add_args.iter().map(String::as_str).collect();
            // A staging failure means the index no longer reflects what the
            // tool wrote, so any commit we make now would be silently
            // incomplete. Surface it (warn + Skipped) and degrade auto-commit
            // to disabled — a repo whose `git add` is failing (corrupt index,
            // mid-merge, …) will keep failing, and quiet half-commits are
            // worse than none.
            if let Err(e) = self.git(&add_refs) {
                tracing::warn!(
                    tool,
                    error = %e,
                    "auto-commit: git add failed; disabling auto-commit"
                );
                self.auto_commit.store(false, Ordering::Relaxed);
                return CommitResult::Skipped(format!("git add failed: {e}; auto-commit disabled"));
            }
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

        let body = "\n\nAuto-committed by dtcloud-code agent.\n\n\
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
                    || msg.contains("无文件要提交")
                    || msg.contains("没有文件要提交")
                    || msg.contains("没有更改可提交")
                {
                    return CommitResult::Clean;
                }
                return CommitResult::Skipped(msg);
            }
        };

        // `git commit` with `-q` is silent on success; capture the new SHA.
        let sha = self.rev_parse_short().unwrap_or_else(|| "HEAD".to_string());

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
        if self
            .git(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .is_err()
        {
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
            // If the ref deletion failed the undo did not happen — reporting
            // "Undid ..." would be a lie. Warn and bail like the other
            // failure branches.
            if let Err(e) = self.git(&["update-ref", "-d", "HEAD"]) {
                tracing::warn!(error = %e, "undo: failed to delete HEAD ref");
                return None;
            }
            if let Err(e) = self.git(&["read-tree", "--empty"]) {
                tracing::warn!(error = %e, "undo: failed to empty the index");
            }
            for line in files.lines() {
                let path = self.cwd.join(line);
                if let Err(e) = std::fs::remove_file(&path) {
                    tracing::warn!(
                        error = %e,
                        path = %path.display(),
                        "undo: failed to remove committed file"
                    );
                }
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

    /// `/discard <path>` (and the TUI Files view's discard action): roll a
    /// single file back to its HEAD content, dropping any working-tree change.
    ///
    /// This is the per-file counterpart of `/undo` (which rolls back an entire
    /// commit). It covers both ZCode's "Edit History → discard" UX and the
    /// common case of the user hand-editing a file mid-session and wanting to
    /// revert just that one file without losing the rest of the agent's work.
    ///
    /// Returns `Ok(description)` on success, `Err(reason)` when git failed or
    /// the path is not inside the repo. The `description` names the file and
    /// what was restored (tracked → HEAD content; untracked → deleted).
    pub fn discard_file(&self, path: &Path) -> Result<String, String> {
        if !self.in_work_tree() {
            return Err("not a git work tree".into());
        }
        // Reject paths outside the repo outright — we never want to touch a
        // file the user didn't mean just because of a relative-path quirk.
        if path.is_absolute() && path.strip_prefix(&self.cwd).is_err() {
            return Err("path is outside the repository".into());
        }
        let rel = match self.relativize_one(path) {
            Some(r) => r,
            None => return Err("path is empty or cannot be relativized".into()),
        };

        let is_tracked = self.git(&["ls-files", "--error-unmatch", &rel]).is_ok();
        if is_tracked {
            // `git checkout HEAD -- <path>` restores the file's HEAD blob into
            // the working tree AND the index, discarding both staged and
            // unstaged changes. This matches what users expect from "discard".
            self.git(&["checkout", "-q", "HEAD", "--", &rel])?;
            Ok(format!("Discarded changes to {rel} (restored to HEAD)"))
        } else {
            // Untracked file: "discard" means remove it entirely, since there
            // is no HEAD version to restore — it never existed in history.
            match std::fs::remove_file(self.cwd.join(&rel)) {
                Ok(()) => Ok(format!("Discarded untracked file {rel} (deleted)")),
                Err(e) => Err(format!("could not remove {rel}: {e}")),
            }
        }
    }

    /// List files that differ between the working tree and HEAD, for the TUI
    /// Files view. Each entry names one path relative to the repo root.
    ///
    /// Tracked-but-modified files come from `git diff --name-only HEAD`.
    /// Untracked files come from `git ls-files --others --exclude-standard`.
    /// Deleted-but-staged files appear in the diff list already; files the
    /// user deleted from the working tree without staging surface via
    /// `git status --porcelain`. We fold all three so the list is complete.
    pub fn changed_files(&self) -> Vec<String> {
        if !self.in_work_tree() {
            return Vec::new();
        }
        // `git status --porcelain` yields one line per changed path prefixed
        // with a two-char XY status. Column 1 = staged, column 2 = unstaged.
        // We strip the prefix and keep unique paths. This captures modified,
        // added, deleted, renamed, and untracked files in one query.
        let out = self
            .git(&["status", "--porcelain", "--untracked-files=all"])
            .unwrap_or_default();
        let mut paths: Vec<String> = out
            .lines()
            .filter_map(|line| {
                // Lines are "XY path" or "XY orig -> dst" for renames.
                if line.len() < 4 {
                    return None;
                }
                let status = &line[..2];
                let rest = &line[3..];
                // Rename: take the destination (after " -> ").
                if let Some(dst) = rest.split(" -> ").nth(1) {
                    return Some(dst.trim().to_string());
                }
                // Ignore ignored-only entries (shouldn't appear here, but be
                // defensive). Empty status means clean — skip.
                if status.trim().is_empty() {
                    return None;
                }
                Some(rest.trim().to_string())
            })
            .filter(|p| !p.is_empty())
            .collect();
        paths.sort();
        paths.dedup();
        paths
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

    /// Push the current branch to its upstream (autopilot 用：每轮 turn 结束
    /// 后把本轮自动提交推上去）。
    ///
    /// 安全护栏：
    /// - **master / main 拒推**——自动推送直达主干越过评审，是 autopilot 唯一
    ///   绝对不做的动作（与本仓 AGENTS.md 的分支纪律同源）。提交照常，push
    ///   由用户手动完成。
    /// - 无上游时首次推送用 `push -u origin <branch>` 建立跟踪（新分支的
    ///   常见形态）；此后走普通 `git push`。
    /// - 远端不可达 / 被拒等失败**静默降级**为带原因的通知，绝不打断
    ///   autopilot 链——push 失败不应吞掉已完成的 turn。
    pub fn push_auto(&self) -> Result<PushOutcome, String> {
        if !self.in_work_tree() {
            return Ok(PushOutcome::Skipped("not a git work tree".into()));
        }
        let Some(branch) = self.current_branch() else {
            return Ok(PushOutcome::Skipped(
                "no current branch (detached HEAD?)".into(),
            ));
        };
        if branch == "master" || branch == "main" {
            return Ok(PushOutcome::RefusedDefaultBranch(branch));
        }
        let upstream = self
            .git(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
            .is_ok();
        let ahead = self
            .git(&[
                "rev-list",
                "--count",
                if upstream { "@{u}..HEAD" } else { "HEAD" },
            ])
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        if ahead == 0 {
            return Ok(PushOutcome::UpToDate);
        }
        let push_result = if upstream {
            self.git(&["push", "--quiet"])
        } else {
            self.git(&["push", "--quiet", "--set-upstream", "origin", &branch])
        };
        match push_result {
            Ok(_) => Ok(PushOutcome::Pushed(format!(
                "{branch} → ({} commit{})",
                ahead,
                if ahead == 1 { "" } else { "s" }
            ))),
            Err(e) => Ok(PushOutcome::Failed(
                e.lines().next().unwrap_or("push failed").to_string(),
            )),
        }
    }

    /// 当前分支名（`symbolic-ref` 失败 = detached HEAD，返回 None）。
    fn current_branch(&self) -> Option<String> {
        self.git(&["rev-parse", "--abbrev-ref", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s != "HEAD")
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
        self.git(&["config", "user.name"]).is_ok() && self.git(&["config", "user.email"]).is_ok()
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
            if let Some(r) = self.relativize_one(p) {
                out.push(r);
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Relativize a single path against `cwd`. Returns `None` only for empty
    /// paths. Absolute paths outside the repo are kept as-is (preserving the
    /// original `relativize_all` lenient behavior); `discard_file` rejects
    /// external paths itself before calling this.
    fn relativize_one(&self, p: &Path) -> Option<String> {
        let s = p.to_string_lossy();
        if s.is_empty() {
            return None;
        }
        let rel = if p.is_absolute() {
            p.strip_prefix(&self.cwd)
                .map(|r| r.to_path_buf())
                .unwrap_or_else(|_| p.to_path_buf())
        } else {
            p.to_path_buf()
        };
        let r = rel.to_string_lossy().to_string();
        if r.is_empty() {
            None
        } else {
            Some(r)
        }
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
            // 全角终止符（。！？）遇到即是句子边界：中文句子之间不加空格，
            // 下面「后面必须是空白」的规则对它永远不成立；不单独处理的话，
            // 整个首行都会被当成标题，再被补一个 ASCII 句点（「……文件。.」）。
            if matches!(c, '。' | '！' | '？') {
                boundary_end = Some(idx + c.len_utf8());
                break;
            }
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
        .is_some_and(|c| matches!(c, '.' | '!' | '?') || matches!(c, '。' | '！' | '？'));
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
    fn add_failure_disables_auto_commit() {
        let (_d, wf) = fresh_repo();
        // Staging a path that does not exist makes `git add` fail
        // ("pathspec did not match"); the failure must surface as Skipped
        // and degrade auto-commit to disabled instead of silently producing
        // incomplete commits.
        let missing = _d.0.join("never-created.txt");
        match wf.commit_auto("write_file", std::slice::from_ref(&missing), None) {
            CommitResult::Skipped(msg) => assert!(msg.contains("git add failed")),
            other => panic!("expected Skipped, got {other:?}"),
        }
        assert!(
            !wf.is_enabled(),
            "auto-commit must be disabled after add failure"
        );
        // Subsequent attempts short-circuit as disabled.
        match wf.commit_auto("write_file", std::slice::from_ref(&missing), None) {
            CommitResult::Skipped(msg) => assert!(msg.contains("disabled")),
            other => panic!("expected Skipped, got {other:?}"),
        }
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

    // ----- discard_file + changed_files (Edit History 档A) -----

    #[test]
    fn discard_file_restores_tracked_to_head() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("tracked.txt");
        std::fs::write(&f, b"original").unwrap();
        wf.commit_auto("write_file", std::slice::from_ref(&f), None);
        // Hand-edit after commit.
        std::fs::write(&f, b"modified").unwrap();
        assert!(wf.changed_files().contains(&"tracked.txt".to_string()));
        let msg = wf.discard_file(&f).expect("discard tracked should succeed");
        assert!(msg.contains("Discarded"), "msg was: {msg}");
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "original",
            "discard should restore HEAD content"
        );
        // Working tree clean again for this file.
        assert!(
            !wf.changed_files().contains(&"tracked.txt".to_string()),
            "file should no longer differ from HEAD"
        );
    }

    #[test]
    fn discard_file_deletes_untracked() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("new.txt");
        std::fs::write(&f, b"never committed").unwrap();
        let list = wf.changed_files();
        assert!(list.contains(&"new.txt".to_string()), "list was: {list:?}");
        let msg = wf
            .discard_file(&f)
            .expect("discard untracked should succeed");
        assert!(msg.contains("deleted"), "msg was: {msg}");
        assert!(!f.exists(), "untracked file should be removed");
        assert!(
            !wf.changed_files().contains(&"new.txt".to_string()),
            "file should be gone from changed list"
        );
    }

    #[test]
    fn discard_file_rejects_path_outside_repo() {
        let (_d, wf) = fresh_repo();
        let outside = std::env::temp_dir().join("dtcloud-test-outside-discard.txt");
        std::fs::write(&outside, b"x").unwrap();
        let err = wf
            .discard_file(&outside)
            .expect_err("external path must be rejected");
        assert!(err.contains("outside"), "err was: {err}");
        // File untouched.
        assert!(outside.exists());
        let _ = std::fs::remove_file(&outside);
    }

    #[test]
    fn discard_file_errors_when_not_a_repo() {
        let dir = std::env::temp_dir().join("dtcloud-test-norepo-discard");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wf = GitWorkflow::disabled(&dir);
        let err = wf
            .discard_file(&dir.join("any.txt"))
            .expect_err("disabled workflow should refuse");
        assert!(err.contains("not a git work tree"), "err was: {err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changed_files_lists_modified_and_untracked() {
        let (_d, wf) = fresh_repo();
        let a = _d.0.join("a.txt");
        std::fs::write(&a, b"v1").unwrap();
        wf.commit_auto("write_file", std::slice::from_ref(&a), None);
        // Modified tracked file.
        std::fs::write(&a, b"v2").unwrap();
        // New untracked file.
        std::fs::write(_d.0.join("b.txt"), b"new").unwrap();
        let list = wf.changed_files();
        assert!(list.contains(&"a.txt".to_string()), "list: {list:?}");
        assert!(list.contains(&"b.txt".to_string()), "list: {list:?}");
        assert_eq!(
            list.len(),
            2,
            "list should have exactly 2 entries: {list:?}"
        );
    }

    #[test]
    fn changed_files_empty_when_clean() {
        let (_d, wf) = fresh_repo();
        let f = _d.0.join("clean.txt");
        std::fs::write(&f, b"x").unwrap();
        wf.commit_auto("write_file", &[f], None);
        assert!(
            wf.changed_files().is_empty(),
            "clean tree should yield empty list"
        );
    }

    #[test]
    fn changed_files_dedupes_and_sorts() {
        let (_d, wf) = fresh_repo();
        let z = _d.0.join("z.txt");
        std::fs::write(&z, b"z").unwrap();
        wf.commit_auto("write_file", std::slice::from_ref(&z), None);
        std::fs::write(&z, b"zz").unwrap();
        std::fs::write(_d.0.join("a.txt"), b"a").unwrap();
        let list = wf.changed_files();
        assert_eq!(list, vec!["a.txt".to_string(), "z.txt".to_string()]);
    }
}

#[cfg(test)]
mod push_auto_tests {
    use super::*;

    /// 独立 tempdir（本模块自包含，不复用 tests 模块的私有 helper）。
    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fresh_repo() -> (TempDir, GitWorkflow) {
        let dir = std::env::temp_dir().join(format!(
            "gitwf-push-test-{}-{}",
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

    /// fresh_repo + 一次真实提交（让 HEAD 存在）。
    fn repo_with_commit() -> (TempDir, GitWorkflow) {
        let (dir, wf) = fresh_repo();
        let file = dir.0.join("a.txt");
        std::fs::write(&file, b"hello").unwrap();
        match wf.commit_auto("write_file", std::slice::from_ref(&file), None) {
            CommitResult::Committed { .. } => {}
            other => panic!("expected a commit, got {other:?}"),
        }
        (dir, wf)
    }

    /// master/main 拒推：`git init` 的默认分支名随 git 版本而异，直接以
    /// 初始分支为准断言 RefusedDefaultBranch。
    #[test]
    fn refuses_to_auto_push_the_default_branch() {
        let (_d, wf) = repo_with_commit();
        let branch = wf.current_branch().expect("initial branch after a commit");
        assert!(
            branch == "master" || branch == "main",
            "unexpected initial branch: {branch}"
        );
        match wf.push_auto() {
            Ok(PushOutcome::RefusedDefaultBranch(name)) => assert_eq!(name, branch),
            other => panic!("expected RefusedDefaultBranch, got {other:?}"),
        }
    }

    /// bare origin 全链路：无上游首推建立跟踪 → 再无新提交时 UpToDate →
    /// 新提交后推送成功。这是 autopilot 每轮的真实路径。
    #[test]
    fn pushes_to_a_bare_origin_and_reports_uptodate_when_clean() {
        let (work, wf) = repo_with_commit();
        let remote_dir = work.0.parent().unwrap().join(format!(
            "remote-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let run = |args: &[&str], cwd: &Path| {
            let out = Command::new("git")
                .args(["-C"])
                .arg(cwd)
                .args(args)
                .output()
                .expect("git spawn");
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        std::fs::create_dir_all(&remote_dir).unwrap();
        run(&["init", "--bare", "--quiet"], &remote_dir);
        let remote = remote_dir.to_string_lossy().into_owned();
        run(&["remote", "add", "origin", &remote], &work.0);
        // autopilot 拒推 master/main（git init 默认分支随版本而异）——
        // 切到工作分支再走推送链。
        run(&["checkout", "--quiet", "-b", "autopilot"], &work.0);

        // 无上游 → 首推建立跟踪。
        match wf.push_auto() {
            Ok(PushOutcome::Pushed(note)) => assert!(note.contains("commit"), "{note}"),
            other => panic!("expected Pushed, got {other:?}"),
        }
        // 没有新提交 → UpToDate（不发网络调用语义上的推送）。
        match wf.push_auto() {
            Ok(PushOutcome::UpToDate) => {}
            other => panic!("expected UpToDate, got {other:?}"),
        }
        // 新提交 → 再推成功。
        let file = work.0.join("b.txt");
        std::fs::write(&file, b"world").unwrap();
        match wf.commit_auto("write_file", std::slice::from_ref(&file), None) {
            CommitResult::Committed { .. } => {}
            other => panic!("expected a commit, got {other:?}"),
        }
        match wf.push_auto() {
            Ok(PushOutcome::Pushed(_)) => {}
            other => panic!("expected Pushed, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&remote_dir);
    }

    /// 没有任何 remote：首推失败 → Failed 带原因（链不中断，由调用方展示）。
    #[test]
    fn missing_remote_reports_a_failure_without_panicking() {
        let (_d, wf) = repo_with_commit();
        // 仓库初始分支在 master/main 上会被拒推——先把分支挪到工作分支。
        let _ = wf.git(&["checkout", "--quiet", "-b", "autopilot"]);
        match wf.push_auto() {
            Ok(PushOutcome::Failed(msg)) => assert!(!msg.is_empty()),
            other => panic!("expected Failed, got {other:?}"),
        }
    }
}

/// 提交摘要对中文的识别（`summarize_from`）。
#[cfg(test)]
mod summarize_tests {
    use super::summarize_from;

    #[test]
    fn cjk_full_width_terminators_end_the_sentence() {
        // 以前只认 ASCII 的 . ! ?：中文句子既切不出第一句，又会在句尾再补
        // 一个「.」（「……问候文件。.」）。
        assert_eq!(
            summarize_from("我来创建一个问候文件。"),
            "我来创建一个问候文件。"
        );
        assert_eq!(
            summarize_from("我创建了文件。接下来运行测试。"),
            "我创建了文件。"
        );
        assert_eq!(summarize_from("搞定了！后面还有话"), "搞定了！");
        assert_eq!(summarize_from("要不要重启？随便"), "要不要重启？");
    }

    #[test]
    fn ascii_rules_are_unchanged() {
        assert_eq!(
            summarize_from("Add the greeting file. Then test it."),
            "Add the greeting file."
        );
        assert_eq!(
            summarize_from("touch hello.txt and stop"),
            "touch hello.txt and stop."
        );
        assert_eq!(summarize_from("   "), "");
    }
}
