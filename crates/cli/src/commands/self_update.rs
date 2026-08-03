//! `dtcode check-self` / `dtcode update-self` 子命令：CLI 自身自更新。
//!
//! 跨平台：Linux / Windows / macOS 都通过 `self_update` crate 实现；
//! in-place 替换当前可执行文件。Windows 上 `self_update` 内部用
//! `self_replace`，先把新二进制写到 `<exe>.new` 再原子 rename；macOS / Linux
//! 用 `rename()` 原子替换。
//!
//! 默认后端：Gitee（项目主仓）。可通过 `--github` 切到 GitHub 镜像。
//! 用户环境若有 `HTTPS_PROXY`，`self_update` 通过 `reqwest` 透传。

use anyhow::{Context, Result};
use self_update::backends::github::Update as GithubUpdate;
use self_update::Status;
use std::io::Write;
use std::path::Path;

const REPO_OWNER: &str = "dtcloud360";
const REPO_NAME: &str = "dtcloud_code_agent";
/// 默认后端：Gitee（国内访问快）。GitHub 用于镜像 / 海外用户。
const DEFAULT_BACKEND: Backend = Backend::Gitee;

/// Asset 命名规范（必须与 CI release workflow 一致）：
/// `dtcode-{OS}-{ARCH}.{tar.gz | zip}`
/// OS / ARCH 取 `self_update` 的命名助手，保证三个平台（linux、darwin、
/// windows-msvc）的资产能匹配上。
const BIN_NAME: &str = "dtcode";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    Gitee,
    Github,
}

impl Backend {
    fn from_flag(flag: bool) -> Self {
        if flag {
            Backend::Github
        } else {
            DEFAULT_BACKEND
        }
    }
}

/// `dtcode check-self [--github]`
///
/// 仅查询，不下载不安装。返回 0 表示已是最新或检查失败（不升级为错误），
/// 返回 10 表示发现新版本（让 shell 脚本可据此触发更新）。
pub async fn check_only(github: bool) -> Result<()> {
    let backend = Backend::from_flag(github);
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   后端:     {}", backend_label(backend));

    let release = fetch_latest_release(backend, &current)
        .context("查询最新 release 失败（网络或 API 异常）")?;

    match release {
        Some(r) => {
            eprintln!(
                "📦 最新版本: {} ({})",
                r.version,
                r.date.unwrap_or_default()
            );
            if r.version == current {
                eprintln!("✅ 已是最新版本");
                Ok(())
            } else {
                eprintln!("🆕 发现新版本: {current} → {}", r.version);
                eprintln!("   运行 `dtcode update-self` 立即更新");
                // 用退出码 10 让 CI/脚本能 hook
                std::process::exit(10);
            }
        }
        None => {
            eprintln!("✅ 当前已是最新版本（无可用更新）");
            Ok(())
        }
    }
}

/// `dtcode update-self [--github] [--yes]`
///
/// 检查 + 下载 + in-place 替换当前可执行文件。
/// `--yes` 跳过确认提示（非交互式）。
pub async fn apply_update(github: bool, yes: bool) -> Result<()> {
    let backend = Backend::from_flag(github);
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   后端:     {}", backend_label(backend));

    if !yes {
        eprint!("⚠  即将下载并替换当前可执行文件。继续？[y/N] ");
        std::io::stderr().flush().ok();
        let mut input = String::new();
        std::io::stdin().read_line(&mut input).ok();
        if !input.trim().eq_ignore_ascii_case("y") {
            eprintln!("已取消");
            return Ok(());
        }
    }

    let status = run_update(backend, &current, yes).context("更新失败（详见上方错误）")?;

    match status {
        Status::UpToDate(_) => {
            eprintln!("✅ 已是最新版本");
        }
        Status::Updated(v) => {
            eprintln!("🎉 已更新至 {v}");
            eprintln!("   新版本将在下次 `dtcode ...` 调用时生效（PATH 缓存刷新）");
        }
    }
    Ok(())
}

fn backend_label(b: Backend) -> &'static str {
    match b {
        Backend::Gitee => "Gitee",
        Backend::Github => "GitHub",
    }
}

fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

struct ReleaseInfo {
    version: String,
    date: Option<String>,
}

/// 仅查询最新 release 版本（不下载）。返回 None 表示「已是最新」或「无 release」。
///
/// self_update 0.44 的 `get_latest_release()` 直接返回 `Result<Release>`：
///   - `Ok(release)`：远端有 release，且 `release.version` 是「最新」
///   - `Ok(release)` 且 `release.version == current`：已是最新（无需更新）
///   - `Err(_)`：API 调用失败（网络/认证/解析）— 上层决定是否升级为错误
fn fetch_latest_release(backend: Backend, current: &str) -> Result<Option<ReleaseInfo>> {
    match backend {
        Backend::Gitee => {
            // Gitee API 与 GitHub v3 兼容；直接复用 github backend（自 update 0.44 起
            // backends 目录只有 github/gitea/gitlab/s3，gitee 已合并到 github 兼容层）。
            let release = GithubUpdate::configure()
                .repo_owner(REPO_OWNER)
                .repo_name(REPO_NAME)
                .bin_name(BIN_NAME)
                .current_version(current)
                .build()
                .context("Gitee updater 构建失败")?
                .get_latest_release()
                .context("Gitee API 请求失败")?;
            Ok(Some(ReleaseInfo {
                version: release.version,
                date: Some(release.date),
            }))
        }
        Backend::Github => {
            let release = GithubUpdate::configure()
                .repo_owner(REPO_OWNER)
                .repo_name(REPO_NAME)
                .bin_name(BIN_NAME)
                .current_version(current)
                .build()
                .context("GitHub updater 构建失败")?
                .get_latest_release()
                .context("GitHub API 请求失败")?;
            Ok(Some(ReleaseInfo {
                version: release.version,
                date: Some(release.date),
            }))
        }
    }
}

fn run_update(backend: Backend, current: &str, show_progress: bool) -> Result<Status> {
    match backend {
        Backend::Gitee => Ok(GithubUpdate::configure()
            .repo_owner(REPO_OWNER)
            .repo_name(REPO_NAME)
            .bin_name(BIN_NAME)
            .show_download_progress(show_progress)
            .show_output(show_progress)
            .current_version(current)
            .build()
            .context("Gitee updater 构建失败")?
            .update()
            .context("Gitee 更新失败")?),
        Backend::Github => Ok(GithubUpdate::configure()
            .repo_owner(REPO_OWNER)
            .repo_name(REPO_NAME)
            .bin_name(BIN_NAME)
            .show_download_progress(show_progress)
            .show_output(show_progress)
            .current_version(current)
            .build()
            .context("GitHub updater 构建失败")?
            .update()
            .context("GitHub 更新失败")?),
    }
}

/// 在后台自动检查更新（启动 hook 调用，非阻塞）。
///
/// 仅做 check，不下载。发现新版本时 eprintln 一行提示并返回 Ok(())，
/// 让用户自己跑 `dtcode update-self`。
pub async fn auto_check_in_background(github: bool) {
    let backend = Backend::from_flag(github);
    let current = current_version();
    let result = fetch_latest_release(backend, &current);
    match result {
        Ok(Some(r)) if r.version != current => {
            eprintln!(
                "🆕 发现新版本: {current} → {}（运行 `dtcode update-self` 更新）",
                r.version
            );
        }
        Ok(_) => {
            // 已是最新 / 无 release — 静默
        }
        Err(_) => {
            // 网络异常 / API 限流 — 静默失败，不打扰用户
        }
    }
}

/// 工具：把当前可执行文件路径打印到 stderr（诊断用）。
#[allow(dead_code)]
pub fn print_exe_path() {
    if let Ok(p) = std::env::current_exe() {
        eprintln!("exe path: {}", p.display());
        eprintln!("exe exists: {}", Path::new(&p).exists());
    }
}
