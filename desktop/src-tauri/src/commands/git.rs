//! Git 命令。

use serde::{Deserialize, Serialize};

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
    cmd
}

/// 跑 git 子进程并返回 stdout（失败/非零退出返回 None）。
/// 用 tokio::process 避免阻塞 async worker（git_info 每 5 秒轮询一次）。
async fn git_output(args: &[&str]) -> Option<String> {
    let o = git_readonly()
        .args(args)
        .output()
        .await
        .ok()?;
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
    let files: Vec<GitFile> = stdout
        .lines()
        .filter_map(|line| {
            if line.len() < 3 {
                return None;
            }
            let status = line[..2].trim().to_string();
            let path = line[3..].trim().to_string();
            Some(GitFile {
                path,
                status: status.chars().next().unwrap_or('M').to_string(),
                additions: 0,
                deletions: 0,
            })
        })
        .collect();

    let diff = git_output(&["diff"]).await.unwrap_or_default();

    Ok(GitStatus {
        files,
        current_diff: diff,
    })
}

/// 获取指定文件的 diff。
#[tauri::command]
pub async fn git_diff(path: String) -> Result<String, String> {
    let output = git_readonly()
        .args(["diff", "--", &path])
        .output()
        .await
        .map_err(|e| format!("git diff 失败: {e}"))?;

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
