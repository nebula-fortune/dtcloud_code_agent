//! `dtcode check-self` / `dtcode update-self` 子命令：CLI 自身自更新。
//!
//! 跨平台：Linux / Windows / macOS 都通过 `self_update` crate 实现；
//! in-place 替换当前可执行文件。Windows 上 `self_update` 内部用
//! `self_replace`，先把新二进制写到 `<exe>.new` 再原子 rename；macOS / Linux
//! 用 `rename()` 原子替换。
//!
//! 唯一后端为 AtomGit（项目主仓）。
//! 用户环境若有 `HTTPS_PROXY`，`self_update` 通过 `reqwest` 透传。

use anyhow::{Context, Result};
use self_update::backends::gitea::Update as ArchiveUpdate;
use self_update::update::{Release, ReleaseAsset, ReleaseUpdate};
use self_update::Status;
use std::io::Write;
use std::path::{Path, PathBuf};

const REPO_OWNER: &str = "zyfsz";
const REPO_NAME: &str = "dtcloud_code_agent";
const ATOMGIT_API_URL: &str = "https://api.atomgit.com/api/v5";
/// Asset 命名规范（必须与 CI release workflow 一致）：
/// `dtcode-{TARGET_TRIPLE}.{tar.gz | zip}`
/// TARGET_TRIPLE 取 `self_update` 的编译期 target（linux、darwin、windows）。
const BIN_NAME: &str = "dtcode";

/// AtomGit Release 中 Windows 资产的 target triple。
///
/// Windows 资产继续使用 mingw 构建，命名为
/// `dtcode-x86_64-pc-windows-gnu.zip`。
const ATOMGIT_WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";

struct AtomGitUpdate {
    inner: Box<dyn ReleaseUpdate>,
}

impl AtomGitUpdate {
    fn fetch(&self, path: &str) -> self_update::errors::Result<serde_json::Value> {
        let url = format!("{ATOMGIT_API_URL}/repos/{REPO_OWNER}/{REPO_NAME}/{path}");
        let client = reqwest::blocking::Client::new();
        let mut request = client.get(&url);
        if let Ok(token) = std::env::var("ATOMGIT_TOKEN") {
            let token = token.trim();
            if !token.is_empty() {
                request = request.header("private-token", token);
            }
        }
        request
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|error| self_update::errors::Error::Network(format!("{url}: {error}")))?
            .json()
            .map_err(|error| self_update::errors::Error::Release(error.to_string()))
    }
}

impl ReleaseUpdate for AtomGitUpdate {
    fn get_latest_release(&self) -> self_update::errors::Result<Release> {
        parse_atomgit_release(self.fetch("releases/latest")?)
    }

    fn get_latest_releases(
        &self,
        current_version: &str,
    ) -> self_update::errors::Result<Vec<Release>> {
        let releases = self
            .fetch("releases")?
            .as_array()
            .ok_or_else(|| {
                self_update::errors::Error::Release("AtomGit releases must be an array".into())
            })?
            .iter()
            .cloned()
            .map(parse_atomgit_release)
            .collect::<self_update::errors::Result<Vec<_>>>()?;
        Ok(releases
            .into_iter()
            .filter(|release| is_newer_version(current_version, &release.version).unwrap_or(false))
            .collect())
    }

    fn get_release_version(&self, version: &str) -> self_update::errors::Result<Release> {
        parse_atomgit_release(self.fetch(&format!("releases/tags/{version}"))?)
    }

    fn current_version(&self) -> String {
        self.inner.current_version()
    }
    fn target(&self) -> String {
        self.inner.target()
    }
    fn target_version(&self) -> Option<String> {
        self.inner.target_version()
    }
    fn identifier(&self) -> Option<String> {
        self.inner.identifier()
    }
    fn bin_name(&self) -> String {
        self.inner.bin_name()
    }
    fn bin_install_path(&self) -> PathBuf {
        self.inner.bin_install_path()
    }
    fn bin_path_in_archive(&self) -> String {
        self.inner.bin_path_in_archive()
    }
    fn show_download_progress(&self) -> bool {
        self.inner.show_download_progress()
    }
    fn show_output(&self) -> bool {
        self.inner.show_output()
    }
    fn no_confirm(&self) -> bool {
        self.inner.no_confirm()
    }
    fn progress_template(&self) -> String {
        self.inner.progress_template()
    }
    fn progress_chars(&self) -> String {
        self.inner.progress_chars()
    }
    fn auth_token(&self) -> Option<String> {
        self.inner.auth_token()
    }
}

fn parse_atomgit_release(value: serde_json::Value) -> self_update::errors::Result<Release> {
    let tag = value["tag_name"].as_str().ok_or_else(|| {
        self_update::errors::Error::Release("AtomGit release missing tag_name".into())
    })?;
    let date = value["created_at"].as_str().ok_or_else(|| {
        self_update::errors::Error::Release("AtomGit release missing created_at".into())
    })?;
    let assets = value["assets"]
        .as_array()
        .ok_or_else(|| {
            self_update::errors::Error::Release("AtomGit release missing assets".into())
        })?
        .iter()
        .map(|asset| {
            let name = asset["name"].as_str().ok_or_else(|| {
                self_update::errors::Error::Release("AtomGit asset missing name".into())
            })?;
            let download_url = asset["browser_download_url"].as_str().ok_or_else(|| {
                self_update::errors::Error::Release(
                    "AtomGit asset missing browser_download_url".into(),
                )
            })?;
            Ok(ReleaseAsset {
                name: name.into(),
                download_url: download_url.into(),
            })
        })
        .collect::<self_update::errors::Result<Vec<_>>>()?;
    Ok(Release {
        name: value["name"].as_str().unwrap_or(tag).into(),
        version: tag.trim_start_matches('v').into(),
        date: date.into(),
        body: value["body"].as_str().map(str::to_string),
        assets,
    })
}

/// `dtcode check-self`
///
/// 仅查询，不下载不安装。返回 0 表示已是最新或检查失败（不升级为错误），
/// 返回 10 表示发现新版本（让 shell 脚本可据此触发更新）。
pub async fn check_only() -> Result<()> {
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   后端:     AtomGit");

    let lookup_current = current.clone();
    let release = tokio::task::spawn_blocking(move || fetch_latest_release(&lookup_current))
        .await
        .context("自更新查询任务异常终止")?
        .context("查询最新 release 失败（网络或 API 异常）")?;

    match release {
        Some(r) => {
            eprintln!(
                "📦 最新版本: {} ({})",
                r.version,
                r.date.unwrap_or_default()
            );
            eprintln!("🆕 发现新版本: {current} → {}", r.version);
            eprintln!("   运行 `dtcode update-self` 立即更新");
            // 用退出码 10 让 CI/脚本能 hook
            std::process::exit(10);
        }
        None => {
            eprintln!("✅ 当前已是最新版本（无可用更新）");
            Ok(())
        }
    }
}

/// `dtcode update-self [--yes]`
///
/// 检查 + 下载 + in-place 替换当前可执行文件。
/// `--yes` 跳过确认提示（非交互式）。
pub async fn apply_update(yes: bool) -> Result<()> {
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   后端:     AtomGit");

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

    let update_current = current.clone();
    let status = tokio::task::spawn_blocking(move || run_update(&update_current, yes))
        .await
        .context("自更新任务异常终止")?
        .context("更新失败（详见上方错误）")?;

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

fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn is_newer_version(current: &str, remote: &str) -> Result<bool> {
    self_update::version::bump_is_greater(current, remote)
        .with_context(|| format!("远端 release 版本格式无效: {remote}"))
}

struct ReleaseInfo {
    version: String,
    date: Option<String>,
}

/// Windows 资产使用 mingw 构建，需要覆盖编译期 target。
fn asset_target_override() -> Option<&'static str> {
    if cfg!(target_os = "windows") {
        Some(ATOMGIT_WINDOWS_TARGET)
    } else {
        None
    }
}

/// 构造 AtomGit updater。底层构建器只负责资产匹配、解压与二进制替换；
/// release 查询由 [`AtomGitUpdate`] 全部接管并固定使用 AtomGit API。
fn configure_updater(
    current: &str,
    show_progress: bool,
) -> Result<Box<dyn self_update::update::ReleaseUpdate>> {
    let mut builder = ArchiveUpdate::configure();
    builder
        .with_host("https://atomgit.com")
        .repo_owner(REPO_OWNER)
        .repo_name(REPO_NAME)
        .bin_name(BIN_NAME)
        .bin_path_in_archive("{{ bin }}")
        .show_download_progress(show_progress)
        .show_output(show_progress)
        .current_version(current);
    if let Some(target) = asset_target_override() {
        builder.target(target);
    }
    let updater = builder.build().context("AtomGit updater 构建失败")?;
    Ok(Box::new(AtomGitUpdate { inner: updater }))
}

/// 仅查询最新 release 版本（不下载）。返回 None 表示「已是最新」或「无 release」。
///
/// self_update 0.44 的 `get_latest_release()` 直接返回 `Result<Release>`：
///   - `Ok(release)`：远端有 release，且 `release.version` 是「最新」
///   - `Ok(release)` 且 `release.version == current`：已是最新（无需更新）
///   - `Err(_)`：API 调用失败（网络/认证/解析）— 上层决定是否升级为错误
fn fetch_latest_release(current: &str) -> Result<Option<ReleaseInfo>> {
    let release = configure_updater(current, false)?
        .get_latest_release()
        .context("AtomGit API 请求失败；若 API 要求认证，请设置 ATOMGIT_TOKEN")?;
    if !is_newer_version(current, &release.version)? {
        return Ok(None);
    }
    Ok(Some(ReleaseInfo {
        version: release.version,
        date: Some(release.date),
    }))
}

fn run_update(current: &str, show_progress: bool) -> Result<Status> {
    configure_updater(current, show_progress)?
        .update()
        .context("AtomGit 更新失败")
}

/// 在后台自动检查更新（启动 hook 调用，非阻塞）。
///
/// 仅做 check，不下载。发现新版本时 eprintln 一行提示并返回 Ok(())，
/// 让用户自己跑 `dtcode update-self`。
pub fn auto_check_in_background() {
    let current = current_version();
    let result = fetch_latest_release(&current);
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
    fn atomgit_windows_target_matches_release_contract() {
        assert_eq!(ATOMGIT_WINDOWS_TARGET, "x86_64-pc-windows-gnu");
    }

    #[test]
    fn asset_target_override_matches_atomgit_release() {
        let atomgit = if cfg!(target_os = "windows") {
            Some(ATOMGIT_WINDOWS_TARGET)
        } else {
            None
        };
        assert_eq!(asset_target_override(), atomgit);
    }

    #[test]
    fn version_comparison_never_offers_a_downgrade() {
        assert!(is_newer_version("0.5.0", "0.6.0").unwrap());
        assert!(!is_newer_version("0.6.0", "0.5.0").unwrap());
        assert!(!is_newer_version("0.6.0", "0.6.0").unwrap());
    }

    #[test]
    fn parses_atomgit_browser_download_assets() {
        let release = parse_atomgit_release(serde_json::json!({
            "tag_name": "v0.6.0",
            "created_at": "2026-08-11T00:00:00Z",
            "name": "Release",
            "body": "notes",
            "assets": [{
                "name": "dtcode-x86_64-unknown-linux-gnu.tar.gz",
                "browser_download_url": "https://atomgit.example/download"
            }]
        }))
        .unwrap();
        assert_eq!(release.version, "0.6.0");
        assert_eq!(
            release.assets[0].download_url,
            "https://atomgit.example/download"
        );
    }
}
