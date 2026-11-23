//! dt_frame 参考源码的克隆与 Rust 工具链探测。
//!
//! 参考源码（`~/.dtcloud-code/dtframe/`）只服务 `dtcode init/new/update dtframe`：
//! 供查阅上游实现，并给 `new` 的新检出当 git 对象借用源。它不参与工作区判定。

use std::path::Path;
use std::process::Command;

use serde::Serialize;

use super::{dtframe_base_path, DTFRAME_REPO};

/// 把 dt_frame 参考源码克隆到 `~/.dtcloud-code/dtframe/`；已存在则快进更新。
pub fn clone_dtframe() -> Result<(), String> {
    clone_dtframe_at(&dtframe_base_path(), DTFRAME_REPO)
}

/// [`clone_dtframe`] 的路径参数化版本（单测用本地仓库当 `source`）。
///
/// 不加 `--depth 1`：`dtcode new dtframe` 以它为 `--reference` 给新检出借对象，
/// 浅克隆做不了引用源。失败时清掉半截目录，下次重试不会卡在“目录已存在”。
pub fn clone_dtframe_at(target: &Path, source: &str) -> Result<(), String> {
    if target.join(".git").exists() {
        eprintln!("📦 dt_frame 参考源码已存在于 {}", target.display());
        eprintln!("   正在更新...");
        let status = git()
            .args(["-C", &target.to_string_lossy(), "pull", "--ff-only"])
            .status()
            .map_err(|e| format!("git pull 失败: {e}"))?;
        if !status.success() {
            eprintln!("   ⚠ git pull 未成功完成，将继续使用现有代码。");
        }
        return Ok(());
    }

    eprintln!("📦 正在克隆 dt_frame 参考源码...");
    eprintln!("   来源: {source}");
    eprintln!("   目标: {}", target.display());
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("创建 {} 失败: {e}", parent.display()))?;
    }
    let status = git()
        .args(["clone", source, &target.to_string_lossy()])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;
    if !status.success() {
        let _ = std::fs::remove_dir_all(target);
        return Err(format!(
            "克隆 dt_frame 失败。请检查网络连接与仓库访问权限后重试。\n   git clone {source} {}",
            target.display()
        ));
    }
    eprintln!("✅ dt_frame 参考源码克隆完成");
    Ok(())
}

fn git() -> Command {
    Command::new("git")
}

/// Rust 工具链探测结果（`cargo 1.90.0` 这样的“程序名 + 版本”）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ToolchainStatus {
    /// PATH 上的 cargo 版本；找不到为 `None`。
    pub cargo: Option<String>,
    /// PATH 上的 rustc 版本；找不到为 `None`。
    pub rustc: Option<String>,
}

impl ToolchainStatus {
    /// cargo 与 rustc 都在 PATH 上。
    #[must_use]
    pub fn is_ready(&self) -> bool {
        self.cargo.is_some() && self.rustc.is_some()
    }

    /// 缺工具时的一句话修复提示。
    #[must_use]
    pub fn missing_hint(&self) -> Option<String> {
        let missing = [
            self.cargo.is_none().then_some("cargo"),
            self.rustc.is_none().then_some("rustc"),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        (!missing.is_empty()).then(|| {
            format!(
                "未找到 {}。请用 rustup 安装 Rust 工具链（stable）",
                missing.join("、")
            )
        })
    }
}

/// 探测 PATH 上的 cargo 与 rustc 版本。
pub fn toolchain_status() -> ToolchainStatus {
    ToolchainStatus {
        cargo: version_of("cargo"),
        rustc: version_of("rustc"),
    }
}

/// `程序 --version` 输出的“程序名 + 版本”；程序不在 PATH 上或执行失败返回 `None`。
fn version_of(program: &str) -> Option<String> {
    let output = Command::new(program).arg("--version").output().ok()?;
    output
        .status
        .success()
        .then(|| version_line(&output.stdout))
        .flatten()
}

/// 从 `cargo 1.90.0 (…)` 这样的输出行里取前两个词。
fn version_line(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    let mut words = text.lines().next()?.split_whitespace();
    Some(format!("{} {}", words.next()?, words.next()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn version_line_takes_program_and_version_only() {
        assert_eq!(
            version_line(b"cargo 1.90.0 (1159e78c4 2025-09-14)\n"),
            Some("cargo 1.90.0".to_string())
        );
        assert_eq!(version_line(b"\n"), None);
        assert_eq!(version_line(b"rustc\n"), None);
    }

    #[test]
    fn toolchain_on_this_host_is_reported_accurately() {
        // 测试本身由 cargo 运行：cargo 一定在 PATH 上。
        let status = toolchain_status();
        assert!(status
            .cargo
            .as_deref()
            .is_some_and(|v| v.starts_with("cargo ")));
        assert_eq!(status.is_ready(), status.rustc.is_some());
        assert_eq!(
            ToolchainStatus::default().missing_hint().as_deref(),
            Some("未找到 cargo、rustc。请用 rustup 安装 Rust 工具链（stable）")
        );
        assert_eq!(status.missing_hint().is_none(), status.is_ready());
    }

    fn git_ok_in(repo: &Path, args: &[&str]) -> bool {
        git()
            .current_dir(repo)
            .args(args)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn local_repo(tmp: &Path, readme: &str) -> std::path::PathBuf {
        let repo = tmp.join("remote");
        std::fs::create_dir_all(&repo).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "test@test.com"][..],
            &["config", "user.name", "Test"][..],
        ] {
            assert!(git_ok_in(&repo, args), "git {args:?} failed in fixture");
        }
        std::fs::write(repo.join("README.md"), readme).unwrap();
        assert!(git_ok_in(&repo, &["add", "."]));
        assert!(git_ok_in(&repo, &["commit", "-q", "-m", "v1"]));
        repo
    }

    #[test]
    fn clone_then_update_follows_the_upstream() {
        let tmp = TempDir::new().unwrap();
        let remote = local_repo(tmp.path(), "v1\n");
        let target = tmp.path().join("dtframe");

        // 检出时 git 可能把换行转成 CRLF（core.autocrlf），比较时去掉首尾空白。
        let readme = || std::fs::read_to_string(target.join("README.md")).unwrap();
        clone_dtframe_at(&target, &remote.to_string_lossy()).unwrap();
        assert_eq!(readme().trim(), "v1");

        // 上游前进后，再调一次走 pull 分支。
        std::fs::write(remote.join("README.md"), "v2\n").unwrap();
        assert!(git_ok_in(&remote, &["add", "."]));
        assert!(git_ok_in(&remote, &["commit", "-q", "-m", "v2"]));
        clone_dtframe_at(&target, &remote.to_string_lossy()).unwrap();
        assert_eq!(readme().trim(), "v2");
    }

    #[test]
    fn failed_clone_leaves_no_half_directory() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("dtframe");
        let err = clone_dtframe_at(&target, &tmp.path().join("no-such-repo").to_string_lossy())
            .unwrap_err();
        assert!(err.contains("克隆 dt_frame 失败"), "{err}");
        assert!(!target.exists(), "失败后不应留下半截目录");
    }
}
