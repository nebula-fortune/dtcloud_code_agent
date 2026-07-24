use std::process::Command;

pub(super) fn run_git() -> Command {
    Command::new("git")
}

pub(super) fn current_head(repo: &std::path::Path) -> String {
    run_git()
        .args(["-C", &repo.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "unknown".to_string())
}

pub(super) fn describe_tags(repo: &std::path::Path) -> Vec<String> {
    run_git()
        .args(["-C", &repo.to_string_lossy(), "tag", "--points-at", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// `git rev-list --count HEAD..@{u}`：远端领先本地 HEAD 的 commit 数。
///
/// - 返回 `Some(n)`：上游领先 N 个 commit（n == 0 表示同步或本地领先）；
/// - 返回 `None`：`@{u}` 不可解析、命令失败或 stdout 非数字 —— 视为无法判定。
pub(super) fn rev_count_head_to_upstream(repo: &std::path::Path) -> Option<u64> {
    let out = run_git()
        .args([
            "-C",
            &repo.to_string_lossy(),
            "rev-list",
            "--count",
            "HEAD..@{u}",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<u64>()
        .ok()
}
