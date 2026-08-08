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
/// `dtcode-{TARGET_TRIPLE}.{tar.gz | zip}`
/// TARGET_TRIPLE 取 `self_update` 的编译期 target（linux、darwin、windows）。
const BIN_NAME: &str = "dtcode";

/// Gitee 侧 Windows 资产的 target triple。
///
/// 双仓发布的 Windows CLI 由两条流水线产出，工具链不同，资产名必须如实区分：
/// - Gitee 流水线（`.gitee/pipeline.yml` build_cli_windows_gnu）在 Linux 上用
///   mingw 交叉编译，产出 `dtcode-x86_64-pc-windows-gnu.zip`；
/// - GitHub release workflow 在 windows-latest 上原生编译，产出 msvc 资产。
/// Gitee 是自更新默认后端，Windows 用户走 Gitee 时必须按 gnu 名查询，
/// 否则资产匹配失败（不能用 gnu 产物冒充 msvc 命名）。
const GITEE_WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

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

/// 仅 Windows + Gitee 后端需要覆盖资产 target（见 GITEE_WINDOWS_TARGET 注释）。
/// GitHub 后端及其它平台保持 `self_update` 编译期默认 target 不变。
fn asset_target_override(backend: Backend) -> Option<&'static str> {
    if cfg!(target_os = "windows") && backend == Backend::Gitee {
        Some(GITEE_WINDOWS_TARGET)
    } else {
        None
    }
}

/// 构造两个后端共用的 updater 配置（仅 target 覆盖策略不同，见上）。
fn configure_updater(
    backend: Backend,
    current: &str,
    show_progress: bool,
) -> Result<Box<dyn self_update::update::ReleaseUpdate>> {
    let mut builder = GithubUpdate::configure();
    builder
        .repo_owner(REPO_OWNER)
        .repo_name(REPO_NAME)
        .bin_name(BIN_NAME)
        .show_download_progress(show_progress)
        .show_output(show_progress)
        .current_version(current);
    if let Some(target) = asset_target_override(backend) {
        builder.target(target);
    }
    builder
        .build()
        .with_context(|| format!("{} updater 构建失败", backend_label(backend)))
}

/// 仅查询最新 release 版本（不下载）。返回 None 表示「已是最新」或「无 release」。
///
/// self_update 0.44 的 `get_latest_release()` 直接返回 `Result<Release>`：
///   - `Ok(release)`：远端有 release，且 `release.version` 是「最新」
///   - `Ok(release)` 且 `release.version == current`：已是最新（无需更新）
///   - `Err(_)`：API 调用失败（网络/认证/解析）— 上层决定是否升级为错误
fn fetch_latest_release(backend: Backend, current: &str) -> Result<Option<ReleaseInfo>> {
    // Gitee API 与 GitHub v3 兼容；直接复用 github backend（自 update 0.44 起
    // backends 目录只有 github/gitea/gitlab/s3，gitee 已合并到 github 兼容层）。
    let release = configure_updater(backend, current, false)?
        .get_latest_release()
        .with_context(|| format!("{} API 请求失败", backend_label(backend)))?;
    Ok(Some(ReleaseInfo {
        version: release.version,
        date: Some(release.date),
    }))
}

fn run_update(backend: Backend, current: &str, show_progress: bool) -> Result<Status> {
    Ok(configure_updater(backend, current, show_progress)?
        .update()
        .with_context(|| format!("{} 更新失败", backend_label(backend)))?)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gitee_windows_target_matches_pipeline() {
        // 与 .gitee/pipeline.yml build_cli_windows_gnu 产出的
        // dtcode-x86_64-pc-windows-gnu.zip 保持一致
        assert_eq!(GITEE_WINDOWS_TARGET, "x86_64-pc-windows-gnu");
    }

    #[test]
    fn asset_target_override_only_for_gitee_on_windows() {
        let gitee = if cfg!(target_os = "windows") {
            Some(GITEE_WINDOWS_TARGET)
        } else {
            None
        };
        assert_eq!(asset_target_override(Backend::Gitee), gitee);
        // GitHub 侧永远不覆盖，保持编译期 target（GitHub release 产物为 msvc）
        assert_eq!(asset_target_override(Backend::Github), None);
    }
}
