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

/// 获取 Git 信息（当前分支 + 最近提交）。
#[tauri::command]
pub async fn git_info() -> Result<serde_json::Value, String> {
    let branch = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    let log = std::process::Command::new("git")
        .args(["log", "--oneline", "--format=%H|%s|%an|%cr", "-20"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).to_string())
            } else {
                None
            }
        })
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
    let output = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .output()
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

    let diff = std::process::Command::new("git")
        .args(["diff"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).to_string())
            } else {
                None
            }
        })
        .unwrap_or_default();

    Ok(GitStatus {
        files,
        current_diff: diff,
    })
}

/// 获取指定文件的 diff。
#[tauri::command]
pub async fn git_diff(path: String) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .args(["diff", "--", &path])
        .output()
        .map_err(|e| format!("git diff 失败: {e}"))?;

    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Git 提交。
#[tauri::command]
pub async fn git_commit(message: String) -> Result<(), String> {
    // 先 stage all
    let add = std::process::Command::new("git")
        .args(["add", "-A"])
        .status()
        .map_err(|e| format!("git add 失败: {e}"))?;

    if !add.success() {
        return Err("git add 失败".into());
    }

    let commit = std::process::Command::new("git")
        .args(["commit", "-m", &message])
        .status()
        .map_err(|e| format!("git commit 失败: {e}"))?;

    if !commit.success() {
        return Err("git commit 失败（可能没有变更）".into());
    }

    Ok(())
}
