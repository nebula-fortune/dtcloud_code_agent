//! Git worktree isolation (Qwen pattern).
//!
//! Each agent invocation can run inside a dedicated git worktree branched from
//! the current `HEAD`. Writes land on a throwaway branch (`dtcloud/<id>`) and
//! never touch the user's working tree or current branch — so a task that goes
//! off the rails is one `git worktree remove` away from a clean slate, with no
//! manual `git stash`/`git reset` gymnastics.
//!
//! Lifecycle:
//! - [`Worktree::create`] runs `git worktree add -b <branch> <path> HEAD`,
//!   i.e. the new worktree starts as an exact, clean snapshot of the source
//!   repo's `HEAD`. Uncommitted changes in the source worktree are **not**
//!   carried over — that is the isolation property. Users who want the agent
//!   to see in-flight work should `git commit` first.
//! - The guard is RAII: dropped at end of process. By default the worktree and
//!   its branch are **kept** (the agent's auto-commits live on the branch, so
//!   dropping them silently would lose work — see档2's `GitWorkflow`).
//!   [`Worktree::discard_on_drop`] opts into full cleanup for one-shot/CI use.
//! - When kept, the caller should print the merge/discard recipe (see
//!   [`Worktree::kept_notice`]) so the user knows how to promote or remove
//!   the branch.
//!
//! Implementation mirrors `git_workflow.rs`: shells out to the system `git`
//! binary (zero new dependencies, behaviour identical to the command line).

use std::path::{Path, PathBuf};
use std::process::Command;

/// A git worktree owned by this process. Dropping it optionally removes the
/// worktree and its branch (see [`Worktree::discard_on_drop`]).
#[derive(Debug)]
pub struct Worktree {
    /// Absolute path to the worktree's working directory.
    path: PathBuf,
    /// Branch name the worktree is checked out on (`dtcloud/<id>`).
    branch: String,
    /// Absolute path to the *main* repo that owns this worktree. `git -C` is
    /// run here for `worktree remove` / `branch -D` during cleanup.
    main_repo: PathBuf,
    /// Whether Drop should remove the worktree + branch. Default `false`
    /// (keep); set `true` via `discard_on_drop`.
    discard: bool,
}

/// Errors surfaced by worktree operations.
#[derive(Debug, thiserror::Error)]
pub enum WorktreeError {
    /// `cwd` is not inside a git work tree. Worktree isolation only makes
    /// sense on top of an existing repo — we never auto-`git init` here
    /// (unlike `GitWorkflow`, which does).
    #[error("not a git repository (run `git init` first, or drop --worktree)")]
    NotARepo,
    /// `git` binary could not be spawned.
    #[error("git spawn failed: {0}")]
    Spawn(String),
    /// A `git` command exited non-zero. The captured stderr is included.
    #[error("git {command} failed: {message}")]
    Git { command: String, message: String },
    /// The requested branch name already exists. Caller should regenerate.
    #[error("branch '{0}' already exists")]
    BranchExists(String),
}

impl Worktree {
    /// Create a new isolated worktree from `source_repo`'s `HEAD`.
    ///
    /// `branch` must be unique (we refuse to clobber an existing branch — see
    /// [`WorktreeError::BranchExists`]). Conventionally `dtcloud/<id>`; use
    /// [`unique_branch_name`] to mint one.
    ///
    /// The worktree is created under `~/.dtcloud-code/worktrees/<branch-basename>/`.
    /// We deliberately do **not** create it inside the source repo (git forbids
    /// nested worktrees anyway and it would pollute the user's tree).
    ///
    /// # Errors
    ///
    /// Returns [`WorktreeError`] if the repository cannot be resolved, the
    /// branch already exists, or git worktree creation fails.
    pub fn create(source_repo: &Path, branch: &str) -> Result<Self, WorktreeError> {
        // Resolve the main repo root from wherever the user is. `git rev-parse
        // --show-toplevel` returns the canonical top-level for both the main
        // worktree and any linked worktree.
        let main_repo = rev_parse_toplevel(source_repo)?;

        // Refuse duplicate branch — git would also reject it, but we surface a
        // typed error so the caller can retry with a fresh name.
        if branch_exists(&main_repo, branch)? {
            return Err(WorktreeError::BranchExists(branch.to_string()));
        }

        // Place the worktree under ~/.dtcloud-code/worktrees/<basename>. Using
        // the branch basename (after the last `/`) keeps paths short while
        // staying unique because branch names are unique.
        let basename = branch.rsplit('/').next().unwrap_or(branch).to_string();
        let parent = worktree_root_dir();
        std::fs::create_dir_all(&parent).ok();
        let path = parent.join(basename);

        // `git worktree add -b <branch> <path> HEAD`: create branch at HEAD
        // and check it out in the new worktree.
        Self::git_in(
            &main_repo,
            &[
                "worktree",
                "add",
                "-b",
                branch,
                &path.to_string_lossy(),
                "HEAD",
            ],
        )?;

        Ok(Self {
            path,
            branch: branch.to_string(),
            main_repo,
            discard: false,
        })
    }

    /// The working directory of this worktree. Pass to `set_current_dir`,
    /// `GitWorkflow::open`, sandbox `workspace_root`, etc.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The branch the worktree is checked out on.
    #[must_use]
    pub fn branch(&self) -> &str {
        &self.branch
    }

    /// Mark the worktree + branch for removal when this guard is dropped
    /// (ephemeral / one-shot mode). Default behaviour is to **keep**.
    #[must_use]
    pub fn discard_on_drop(mut self) -> Self {
        self.discard = true;
        self
    }

    /// A human-readable notice printed when the worktree is *kept* at end of
    /// run, so the user knows how to promote or discard the work.
    ///
    /// Only call this when the worktree is being kept (not discarded).
    #[must_use]
    pub fn kept_notice(&self) -> String {
        format!(
            "🧪 Worktree kept: {path}\n   branch: {branch}\n   promote: git -C {main} merge {branch}\n   discard: git -C {main} worktree remove --force {path} && git -C {main} branch -D {branch}",
            path = self.path.display(),
            branch = self.branch,
            main = self.main_repo.display(),
        )
    }

    // ---- internals ----

    /// Run `git -C <dir> <args>`, returning the combined stdout on success or
    /// a typed error on failure. Mirrors `GitWorkflow::git` but produces
    /// structured errors.
    fn git_in(dir: &Path, args: &[&str]) -> Result<String, WorktreeError> {
        let command_str = args.first().copied().unwrap_or("").to_string();
        let out = Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(args)
            .output()
            .map_err(|e| WorktreeError::Spawn(e.to_string()))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let mut msg = String::new();
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            if !stderr.trim().is_empty() {
                msg.push_str(stderr.as_ref());
            }
            if !stdout.trim().is_empty() {
                if !msg.is_empty() {
                    msg.push('\n');
                }
                msg.push_str(stdout.as_ref());
            }
            if msg.trim().is_empty() {
                msg = format!("exit code {:?}", out.status.code());
            }
            Err(WorktreeError::Git {
                command: command_str,
                message: msg,
            })
        }
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        if !self.discard {
            return;
        }
        // Best-effort cleanup: never panic in Drop. Remove the worktree first
        // (frees the branch ref), then delete the branch.
        let _ = Self::git_in(
            &self.main_repo,
            &[
                "worktree",
                "remove",
                "--force",
                &self.path.to_string_lossy(),
            ],
        );
        let _ = Self::git_in(&self.main_repo, &["branch", "-D", &self.branch]);
    }
}

// ---- free functions ----

/// Resolve the top-level of the git repo containing `dir`, or `NotARepo`.
fn rev_parse_toplevel(dir: &Path) -> Result<PathBuf, WorktreeError> {
    let out = Command::new("git")
        .args(["-C"])
        .arg(dir)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| WorktreeError::Spawn(e.to_string()))?;
    if out.status.success() {
        let s = String::from_utf8_lossy(&out.stdout);
        let trimmed = s.trim();
        if trimmed.is_empty() {
            Err(WorktreeError::NotARepo)
        } else {
            Ok(PathBuf::from(trimmed))
        }
    } else {
        Err(WorktreeError::NotARepo)
    }
}

/// Does `branch` already exist in `repo`? (local refs only.)
fn branch_exists(repo: &Path, branch: &str) -> Result<bool, WorktreeError> {
    let out = Command::new("git")
        .args(["-C"])
        .arg(repo)
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .output()
        .map_err(|e| WorktreeError::Spawn(e.to_string()))?;
    // git exits 0 if the ref exists, non-zero otherwise.
    Ok(out.status.success())
}

/// `~/.dtcloud-code/worktrees/`。HOME 无法解析时退到带用户名隔离的临时
/// 目录（`$TMPDIR/dtcloud-code-<user>/worktrees/`），不回退 cwd——把
/// worktree 建进 agent 启动时的任意项目目录比报错更糟。
fn worktree_root_dir() -> PathBuf {
    #[cfg(test)]
    {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        ROOT.get_or_init(|| {
            tempfile::TempDir::new()
                .expect("create test worktree root")
                .keep()
        })
        .clone()
    }
    #[cfg(not(test))]
    crate::util::dtcloud_data_dir_or_temp().join("worktrees")
}

/// Mint a unique branch name `dtcloud/<secs>-<counter>`, mirroring
/// `session_store::new_session_id`'s format. The counter is process-global and
/// monotonic, guaranteeing uniqueness even within the same nanosecond.
pub fn unique_branch_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    // Include a per-process randomish suffix to avoid collisions across
    // processes started in the same second.
    format!("dtcloud/{secs}-{n:04x}")
}

/// 一个**受管** worktree：分支以 [`unique_branch_name`] 的 `dtcloud/` 前缀开头。
///
/// 主工作区（分支不以此开头）不会出现在这里——它不属于本工具的产物。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedWorktree {
    pub path: PathBuf,
    pub branch: String,
}

/// 列出本仓库里所有受管 worktree。
///
/// 用于回收**孤儿**：进程崩溃/被 kill 后，注册表里的记录没了，但 worktree 目录与
/// 分支还留在磁盘上。调用方拿这份列表与自己的记录对差集即可。
pub fn list_managed(source_repo: &Path) -> Result<Vec<ManagedWorktree>, WorktreeError> {
    let out = Worktree::git_in(source_repo, &["worktree", "list", "--porcelain"])?;
    let mut items = Vec::new();
    let mut current_path: Option<PathBuf> = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("worktree ") {
            current_path = Some(PathBuf::from(rest.trim()));
            continue;
        }
        if let Some(rest) = line.strip_prefix("branch ") {
            // 分支行形如 `branch refs/heads/dtcloud/1739-0001`：按 refs 前缀剥，
            // 不能按最后一个 `/` 切（会把 `dtcloud/` 本身切掉）。
            let name = rest.trim().trim_start_matches("refs/heads/").to_string();
            if name.starts_with("dtcloud/") {
                if let Some(path) = current_path.take() {
                    items.push(ManagedWorktree { path, branch: name });
                }
            }
            current_path = None;
        }
    }
    Ok(items)
}

/// 删除一个受管 worktree 及其分支。
///
/// 顺序不能反：worktree 还挂着时 `git branch -D` 会拒绝（分支被 checkout）。
/// 分支删除失败不算致命——worktree 移除本身已回收了磁盘占用。
pub fn remove(source_repo: &Path, worktree_path: &Path, branch: &str) -> Result<(), WorktreeError> {
    let path_arg = worktree_path.to_string_lossy().into_owned();
    Worktree::git_in(source_repo, &["worktree", "remove", "--force", &path_arg])?;
    let _ = Worktree::git_in(source_repo, &["branch", "-D", branch]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- test helpers (mirror git_workflow.rs's TempDir) ----

    /// A temp dir that removes itself on drop. We avoid depending on the
    /// `tempfile` crate to keep `dtcloud-code-core` lean — git_workflow.rs
    /// uses the same hand-rolled guard.
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let mut p = std::env::temp_dir();
            // Unique-ish: pid + counter + prefix.
            static C: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = C.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            p.push(format!(
                "dtcloud-wt-test-{prefix}-{}-{}",
                std::process::id(),
                n
            ));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Initialise a throwaway git repo at `dir` with one commit on `main`,
    /// so it has a HEAD to branch worktrees from.
    fn init_repo(dir: &Path) {
        let _ = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["init", "--quiet"])
            .status();
        let _ = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["config", "user.email", "t@t.test"])
            .status();
        let _ = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["config", "user.name", "Test"])
            .status();
        std::fs::write(dir.join("README.md"), "init\n").unwrap();
        let _ = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["add", "."])
            .status();
        let _ = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(["commit", "--quiet", "-m", "init"])
            .status();
    }

    fn run_git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .args(["-C"])
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    // ---- tests ----

    /// 回收孤儿 worktree 的前提：能列举「磁盘上有、申请方没记」的那些。
    #[test]
    fn list_managed_reports_only_dtcloud_branches_and_remove_cleans_up() {
        let repo = TempDir::new("managed-list");
        init_repo(&repo.0);

        let branch = format!("dtcloud/test-managed-{}", std::process::id());
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
        let wt = Worktree::create(&repo.0, &branch).unwrap();
        let wt_path = wt.path().to_path_buf();
        drop(wt); // discard=false → 保留，便于枚举

        let items = list_managed(&repo.0).expect("list managed");
        assert_eq!(items.len(), 1, "应只列出受管分支: {items:?}");
        assert_eq!(items[0].branch, branch);
        assert_eq!(items[0].path, wt_path);
        assert!(
            items.iter().all(|item| item.branch.starts_with("dtcloud/")),
            "主工作区不该被当成受管 worktree: {items:?}"
        );

        remove(&repo.0, &wt_path, &branch).expect("remove managed");
        assert!(
            list_managed(&repo.0).unwrap().is_empty(),
            "删除后不应再列出"
        );
        assert!(!wt_path.exists(), "目录应已移除");
    }

    #[test]
    fn create_from_repo_succeeds_and_is_isolated() {
        let repo = TempDir::new("src");
        init_repo(&repo.0);
        // Add an uncommitted change in the source — it must NOT appear in the
        // worktree (isolation property).
        std::fs::write(repo.0.join("uncommitted.txt"), "dirty\n").unwrap();

        let branch = format!("dtcloud/test-create-{}", std::process::id());
        // Ensure a clean branch name for re-runs.
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
        let wt = Worktree::create(&repo.0, &branch).unwrap();

        assert!(wt.path().is_dir());
        assert_eq!(wt.branch(), branch);
        // Worktree has the committed file…
        assert!(wt.path().join("README.md").exists());
        // …but NOT the uncommitted one.
        assert!(
            !wt.path().join("uncommitted.txt").exists(),
            "worktree must not inherit uncommitted changes"
        );
        // The worktree shows up in `git worktree list`.
        // Windows 下 git 输出正斜杠路径，统一分隔符后再比较。
        let list = run_git(&repo.0, &["worktree", "list"]);
        let list_norm = list.replace('\\', "/").to_lowercase();
        let wt_path = wt
            .path()
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        assert!(
            list_norm.contains(&wt_path),
            "worktree list must contain {wt_path}, got: {list}"
        );
        // Clean up explicitly so the TempDir drop doesn't race with git locks.
        let _ = run_git(
            &repo.0,
            &[
                "worktree",
                "remove",
                "--force",
                &wt.path().to_string_lossy(),
            ],
        );
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
    }

    #[test]
    fn create_from_non_repo_errors_not_a_repo() {
        let dir = TempDir::new("norepo");
        // No git init.
        let err = Worktree::create(&dir.0, "dtcloud/x").unwrap_err();
        assert!(matches!(err, WorktreeError::NotARepo), "got: {err:?}");
    }

    #[test]
    fn duplicate_branch_name_errors() {
        let repo = TempDir::new("dup");
        init_repo(&repo.0);
        let branch = format!("dtcloud/test-dup-{}", std::process::id());
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
        let wt = Worktree::create(&repo.0, &branch).unwrap();
        let err = Worktree::create(&repo.0, &branch).unwrap_err();
        assert!(
            matches!(err, WorktreeError::BranchExists(_)),
            "got: {err:?}"
        );
        let _ = run_git(
            &repo.0,
            &[
                "worktree",
                "remove",
                "--force",
                &wt.path().to_string_lossy(),
            ],
        );
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
    }

    #[test]
    fn keep_on_drop_preserves_worktree_and_branch() {
        let repo = TempDir::new("keep");
        init_repo(&repo.0);
        let branch = format!("dtcloud/test-keep-{}", std::process::id());
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);

        let path: PathBuf;
        {
            let wt = Worktree::create(&repo.0, &branch).unwrap();
            path = wt.path().to_path_buf();
            // Default: discard == false → no cleanup on drop.
        } // wt dropped here.

        assert!(path.exists(), "kept worktree must still exist");
        assert!(
            branch_exists(&repo.0, &branch).unwrap(),
            "kept branch must still exist"
        );
        // Manual cleanup.
        let _ = run_git(
            &repo.0,
            &["worktree", "remove", "--force", &path.to_string_lossy()],
        );
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
    }

    #[test]
    fn discard_on_drop_removes_worktree_and_branch() {
        let repo = TempDir::new("discard");
        init_repo(&repo.0);
        let branch = format!("dtcloud/test-discard-{}", std::process::id());
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);

        let path: PathBuf;
        {
            let wt = Worktree::create(&repo.0, &branch)
                .unwrap()
                .discard_on_drop();
            path = wt.path().to_path_buf();
        } // wt dropped here → cleanup runs.

        assert!(!path.exists(), "discarded worktree must be gone");
        assert!(
            !branch_exists(&repo.0, &branch).unwrap(),
            "discarded branch must be gone"
        );
    }

    #[test]
    fn kept_notice_contains_merge_and_discard_recipe() {
        let repo = TempDir::new("notice");
        init_repo(&repo.0);
        let branch = format!("dtcloud/test-notice-{}", std::process::id());
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
        let wt = Worktree::create(&repo.0, &branch).unwrap();
        let notice = wt.kept_notice();
        assert!(notice.contains("Worktree kept"), "got: {notice}");
        assert!(notice.contains("merge"), "got: {notice}");
        assert!(notice.contains("worktree remove"), "got: {notice}");
        assert!(notice.contains(&branch), "got: {notice}");
        let _ = run_git(
            &repo.0,
            &[
                "worktree",
                "remove",
                "--force",
                &wt.path().to_string_lossy(),
            ],
        );
        let _ = run_git(&repo.0, &["branch", "-D", &branch]);
    }

    #[test]
    fn unique_branch_name_is_namespaced_and_unique() {
        let a = unique_branch_name();
        let b = unique_branch_name();
        assert!(a.starts_with("dtcloud/"), "got: {a}");
        assert!(b.starts_with("dtcloud/"), "got: {b}");
        assert_ne!(a, b, "two consecutive names must differ");
    }
}
