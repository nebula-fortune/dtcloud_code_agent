//! Git 命令。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone)]
pub struct GitCommit {
    pub hash: String,
    pub message: String,
    pub author: String,
    pub date: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct GitFile {
    pub path: String,
    pub status: String,
    pub additions: usize,
    pub deletions: usize,
    pub staged: bool,
    pub has_unstaged: bool,
    pub untracked: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GitDiscardResult {
    pub restored: Vec<String>,
    pub deleted_untracked: Vec<String>,
}

#[derive(Debug)]
struct RepoPath {
    relative: String,
    absolute: PathBuf,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct GitStatus {
    pub files: Vec<GitFile>,
    pub current_diff: String,
}

/// 构造只读 git 命令：设 GIT_OPTIONAL_LOCKS=0，让 status/log/diff 等
/// 只读操作不抢 index.lock（git 2.15+），避免每 5 秒轮询与交互式
/// git add/commit 并发时撞锁、或进程被打断留下残留锁。
pub(crate) fn git_readonly() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("git");
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    // 关闭 quotepath：中文等非 ASCII 路径原样输出，porcelain/diff 不再出现八进制转义。
    cmd.args(["-c", "core.quotepath=false"]);
    cmd
}

/// 跑 git 子进程并返回 stdout（失败/非零退出返回 None）。
/// 用 tokio::process 避免阻塞 async worker（git_info 每 5 秒轮询一次）。
async fn git_output(args: &[&str]) -> Option<String> {
    let o = git_readonly().args(args).output().await.ok()?;
    if o.status.success() {
        Some(String::from_utf8_lossy(&o.stdout).to_string())
    } else {
        None
    }
}

/// 获取 Git 信息（当前分支 + 最近提交）。
#[tauri::command]
pub async fn git_info() -> Result<serde_json::Value, String> {
    let branch = git_output(&["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let log = git_output(&["log", "--oneline", "--format=%H|%s|%an|%cr", "-20"])
        .await
        .unwrap_or_default();

    let commits: Vec<GitCommit> = log
        .lines()
        .filter_map(|line| {
            let parts: Vec<&str> = line.splitn(4, '|').collect();
            if parts.len() == 4 {
                Some(GitCommit {
                    hash: parts[0].to_string(),
                    message: parts[1].to_string(),
                    author: parts[2].to_string(),
                    date: parts[3].to_string(),
                })
            } else {
                None
            }
        })
        .collect();

    Ok(serde_json::json!({ "branch": branch, "commits": commits }))
}

/// 获取 Git 变更状态。
#[tauri::command]
pub async fn git_status() -> Result<GitStatus, String> {
    let output = git_readonly()
        .args(["status", "--porcelain"])
        .output()
        .await
        .map_err(|e| format!("git status 失败: {e}"))?;

    if !output.status.success() {
        return Ok(GitStatus {
            files: Vec::new(),
            current_diff: String::new(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let files: Vec<GitFile> = stdout.lines().filter_map(parse_porcelain_line).collect();

    let diff = git_output(&["diff"]).await.unwrap_or_default();

    Ok(GitStatus {
        files,
        current_diff: diff,
    })
}

fn parse_porcelain_line(line: &str) -> Option<GitFile> {
    if line.len() < 3 {
        return None;
    }
    let index_status = line.as_bytes()[0] as char;
    let worktree_status = line.as_bytes()[1] as char;
    let untracked = index_status == '?' && worktree_status == '?';
    let staged = !matches!(index_status, ' ' | '?');
    let has_unstaged = !matches!(worktree_status, ' ' | '?');
    let status = if untracked {
        '?'
    } else if has_unstaged {
        worktree_status
    } else {
        index_status
    };
    // porcelain v1（非 -z）对 rename/copy 条目输出 "XY orig -> dest"：
    // 取箭头右侧的当前路径；路径自身含 " -> " 时无法消歧，是该格式的已知限制。
    let raw_path = line[3..].trim();
    let path = match raw_path.rsplit_once(" -> ") {
        Some((_, dest)) => dest.trim(),
        None => raw_path,
    };
    Some(GitFile {
        path: path.to_string(),
        status: status.to_string(),
        additions: 0,
        deletions: 0,
        staged,
        has_unstaged,
        untracked,
    })
}

/// 获取指定文件的 diff。
#[tauri::command]
pub async fn git_diff(path: String) -> Result<String, String> {
    let repo_path = resolve_repo_path(&path).await?;
    let path = repo_path.relative;
    let unstaged = git_readonly()
        .args(["diff", "--", &path])
        .output()
        .await
        .map_err(|e| format!("git diff 失败: {e}"))?;
    if !unstaged.status.success() {
        return Err(String::from_utf8_lossy(&unstaged.stderr).to_string());
    }

    let staged = git_readonly()
        .args(["diff", "--cached", "--", &path])
        .output()
        .await
        .map_err(|e| format!("git staged diff 失败: {e}"))?;
    if !staged.status.success() {
        return Err(String::from_utf8_lossy(&staged.stderr).to_string());
    }

    let unstaged_text = String::from_utf8_lossy(&unstaged.stdout);
    let staged_text = String::from_utf8_lossy(&staged.stdout);
    if !unstaged_text.is_empty() || !staged_text.is_empty() {
        return Ok(join_file_diffs(&unstaged_text, &staged_text));
    }

    // `git diff` 不展示未跟踪文件；用 no-index 生成与 /dev/null 的新增文件差异。
    // no-index 在“存在差异”时退出码为 1，这是成功结果而不是错误。
    let tracked = git_readonly()
        .args(["ls-files", "--error-unmatch", "--", &path])
        .output()
        .await
        .map_err(|e| format!("git ls-files 失败: {e}"))?;
    if !tracked.status.success() && repo_path.absolute.is_file() {
        let untracked = git_readonly()
            .args(["diff", "--no-index", "--", "/dev/null"])
            .arg(&repo_path.absolute)
            .output()
            .await
            .map_err(|e| format!("git untracked diff 失败: {e}"))?;
        if matches!(untracked.status.code(), Some(0 | 1)) {
            return Ok(String::from_utf8_lossy(&untracked.stdout).to_string());
        }
        return Err(String::from_utf8_lossy(&untracked.stderr).to_string());
    }

    Ok(String::new())
}

async fn resolve_repo_path(path: &str) -> Result<RepoPath, String> {
    if path.trim().is_empty() {
        return Err("Git 路径不能为空".into());
    }
    let root = git_output(&["rev-parse", "--show-toplevel"])
        .await
        .ok_or("当前目录不在 Git 仓库中")?;
    let root =
        std::fs::canonicalize(root.trim()).map_err(|e| format!("解析 Git 仓库根目录失败: {e}"))?;
    let requested = std::path::Path::new(path);
    let candidate = if requested.is_absolute() {
        requested.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("读取当前目录失败: {e}"))?
            .join(requested)
    };
    let resolved = if candidate.exists() {
        std::fs::canonicalize(&candidate).map_err(|e| format!("解析文件路径失败: {e}"))?
    } else {
        let parent = candidate.parent().ok_or("文件路径没有父目录")?;
        let parent =
            std::fs::canonicalize(parent).map_err(|e| format!("解析文件父目录失败: {e}"))?;
        parent.join(candidate.file_name().ok_or("文件路径无效")?)
    };
    let relative = resolved
        .strip_prefix(&root)
        .map_err(|_| "拒绝读取 Git 仓库外的文件".to_string())?;
    if relative.as_os_str().is_empty() {
        return Err("Git 路径不能指向仓库根目录".into());
    }
    let relative = relative
        .to_str()
        .ok_or("Git 路径不是有效的 UTF-8")?
        .replace('\\', "/");
    Ok(RepoPath {
        relative,
        absolute: resolved,
    })
}

fn join_file_diffs(unstaged: &str, staged: &str) -> String {
    match (unstaged.is_empty(), staged.is_empty()) {
        (false, false) => format!("## 未暂存变更\n{unstaged}\n## 已暂存变更\n{staged}"),
        (false, true) => unstaged.to_string(),
        (true, false) => staged.to_string(),
        (true, true) => String::new(),
    }
}

/// 接受指定文件的当前改动：将新增、修改和删除统一暂存到 Git index。
#[tauri::command]
pub async fn git_stage(paths: Vec<String>) -> Result<(), String> {
    let paths = resolve_git_paths(&paths).await?;
    let mut command = tokio::process::Command::new("git");
    command.args(["add", "-A", "--"]);
    command.args(paths.iter().map(|path| &path.relative));
    let output = command
        .output()
        .await
        .map_err(|e| format!("git add 失败: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(())
}

/// 取消暂存：把已进 index 的改动退回工作区（文件内容不动，
/// 只重置 index 到 HEAD），新暂存的文件回到未跟踪/未暂存状态。
#[tauri::command]
pub async fn git_unstage(paths: Vec<String>) -> Result<(), String> {
    let paths = resolve_git_paths(&paths).await?;
    let mut command = tokio::process::Command::new("git");
    command.args(["restore", "--staged", "--"]);
    command.args(paths.iter().map(|path| &path.relative));
    let output = command
        .output()
        .await
        .map_err(|e| format!("git restore --staged 失败: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(())
}

/// 丢弃指定文件的全部未提交改动。未跟踪/新暂存文件会从磁盘删除。
#[tauri::command]
pub async fn git_discard(paths: Vec<String>) -> Result<GitDiscardResult, String> {
    let paths = resolve_git_paths(&paths).await?;
    let mut states = Vec::with_capacity(paths.len());
    for path in paths {
        let status = file_porcelain_status(&path.relative).await?;
        states.push((path, status));
    }

    let mut result = GitDiscardResult {
        restored: Vec::new(),
        deleted_untracked: Vec::new(),
    };
    for (path, status) in states {
        let relative = path.relative;
        if status.starts_with("??") || status.starts_with('A') {
            if path.absolute.is_dir() {
                return Err(format!("不支持递归丢弃目录: {relative}"));
            }
            if status.starts_with('A') {
                let output = tokio::process::Command::new("git")
                    .args(["rm", "--cached", "-f", "--", &relative])
                    .output()
                    .await
                    .map_err(|e| format!("git rm --cached 失败 {relative}: {e}"))?;
                if !output.status.success() {
                    return Err(String::from_utf8_lossy(&output.stderr).to_string());
                }
            }
            if path.absolute.is_file() {
                std::fs::remove_file(&path.absolute)
                    .map_err(|e| format!("删除未跟踪文件失败 {relative}: {e}"))?;
            }
            result.deleted_untracked.push(relative);
            continue;
        }
        if status.trim().is_empty() {
            continue;
        }
        let output = tokio::process::Command::new("git")
            .args([
                "restore",
                "--source=HEAD",
                "--staged",
                "--worktree",
                "--",
                &relative,
            ])
            .output()
            .await
            .map_err(|e| format!("git restore 失败 {relative}: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).to_string());
        }
        result.restored.push(relative);
    }
    Ok(result)
}

async fn resolve_git_paths(paths: &[String]) -> Result<Vec<RepoPath>, String> {
    if paths.is_empty() {
        return Err("至少选择一个文件".into());
    }
    let mut resolved = Vec::with_capacity(paths.len());
    let mut seen = std::collections::HashSet::with_capacity(paths.len());
    for path in paths {
        let path = resolve_repo_path(path).await?;
        if !seen.insert(path.relative.clone()) {
            return Err(format!("重复的 Git 文件路径: {}", path.relative));
        }
        resolved.push(path);
    }
    Ok(resolved)
}

async fn file_porcelain_status(path: &str) -> Result<String, String> {
    let output = git_readonly()
        .args([
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--",
            path,
        ])
        .output()
        .await
        .map_err(|e| format!("git status 失败 {path}: {e}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Git 提交（只提交已暂存的内容，不替用户 `git add`）。
#[tauri::command]
pub async fn git_commit(message: String) -> Result<(), String> {
    // 检查暂存区：`git diff --cached --quiet` 无 staged 改动时退出码为 0。
    let staged = tokio::process::Command::new("git")
        .args(["diff", "--cached", "--quiet"])
        .status()
        .await
        .map_err(|e| format!("git 检查暂存区失败: {e}"))?;

    if staged.success() {
        return Err("没有已暂存的改动，请先用 git add 暂存要提交的文件".into());
    }

    let commit = tokio::process::Command::new("git")
        .args(["commit", "-m", &message])
        .status()
        .await
        .map_err(|e| format!("git commit 失败: {e}"))?;

    if !commit.success() {
        return Err("git commit 失败".into());
    }

    Ok(())
}

/// 合并 git 子进程的 stdout/stderr 作为给用户看的摘要。
/// git push/pull 把进度写到 stderr，只有两者合并才是完整信息。
fn summarize_git_output(
    success: bool,
    stdout: &[u8],
    stderr: &[u8],
    label: &str,
) -> Result<String, String> {
    let out = String::from_utf8_lossy(stdout).trim().to_string();
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    let mut summary = out;
    if !err.is_empty() {
        if !summary.is_empty() {
            summary.push('\n');
        }
        summary.push_str(&err);
    }
    if summary.is_empty() {
        summary = format!("{label} 完成");
    }
    if success {
        Ok(summary)
    } else {
        Err(format!("{label} 失败: {summary}"))
    }
}

/// 推送当前分支到远端。凭证走 git 自身的 credential helper。
#[tauri::command]
pub async fn git_push() -> Result<String, String> {
    let output = tokio::process::Command::new("git")
        .args(["push"])
        .output()
        .await
        .map_err(|e| format!("git push 失败: {e}"))?;
    summarize_git_output(
        output.status.success(),
        &output.stdout,
        &output.stderr,
        "git push",
    )
}

/// 拉取远端并合并到当前分支（--stat 附带变更文件摘要）。
#[tauri::command]
pub async fn git_pull() -> Result<String, String> {
    let output = tokio::process::Command::new("git")
        .args(["pull", "--stat"])
        .output()
        .await
        .map_err(|e| format!("git pull 失败: {e}"))?;
    summarize_git_output(
        output.status.success(),
        &output.stdout,
        &output.stderr,
        "git pull",
    )
}

#[cfg(test)]
mod tests {
    use super::{join_file_diffs, parse_porcelain_line, resolve_git_paths, resolve_repo_path};

    #[test]
    fn file_diff_combines_staged_and_unstaged_sections() {
        let combined = join_file_diffs("unstaged\n", "staged\n");
        assert!(combined.contains("## 未暂存变更\nunstaged"));
        assert!(combined.contains("## 已暂存变更\nstaged"));
        assert_eq!(join_file_diffs("only\n", ""), "only\n");
        assert_eq!(join_file_diffs("", "only\n"), "only\n");
    }

    #[test]
    fn porcelain_status_distinguishes_index_and_worktree_changes() {
        let staged = parse_porcelain_line("M  staged.rs").unwrap();
        assert!(staged.staged);
        assert!(!staged.has_unstaged);
        assert!(!staged.untracked);

        let mixed = parse_porcelain_line("MM mixed.rs").unwrap();
        assert!(mixed.staged);
        assert!(mixed.has_unstaged);

        let untracked = parse_porcelain_line("?? new.rs").unwrap();
        assert!(!untracked.staged);
        assert!(untracked.untracked);
        assert_eq!(untracked.status, "?");
    }

    #[test]
    fn porcelain_rename_takes_destination_path() {
        let renamed = parse_porcelain_line("R  old.rs -> new.rs").unwrap();
        assert_eq!(renamed.path, "new.rs");
        assert!(renamed.staged);
        assert!(!renamed.has_unstaged);

        let copied = parse_porcelain_line("C  src/a.rs -> src/b.rs").unwrap();
        assert_eq!(copied.path, "src/b.rs");
        assert!(copied.staged);
    }

    #[tokio::test]
    async fn file_diff_rejects_paths_outside_the_repository() {
        let error = resolve_repo_path("/tmp/dtcloud-code-outside-does-not-exist")
            .await
            .unwrap_err();
        assert!(error.contains("仓库外"));
    }

    #[tokio::test]
    async fn git_paths_normalize_absolute_inputs_and_reject_duplicates() {
        let absolute = std::env::current_dir().unwrap().join("Cargo.toml");
        let resolved = resolve_repo_path(absolute.to_str().unwrap()).await.unwrap();
        assert!(!resolved.relative.starts_with('/'));

        let error = resolve_git_paths(&[
            "Cargo.toml".to_string(),
            absolute.to_string_lossy().to_string(),
        ])
        .await
        .unwrap_err();
        assert!(error.contains("重复"));
    }
}
