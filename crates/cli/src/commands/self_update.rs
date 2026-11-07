//! `dtcode check-self` / `dtcode update-self` 子命令：CLI 自身自更新。
//!
//! 更新元数据来自固定的 AtomGit raw 清单，安装包来自不可变的版本 Release。
//! 下载完成后先校验 SHA-256，再解压并通过 `self_replace` 原子替换当前程序。

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

const DEFAULT_MANIFEST_URL: &str =
    "https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/updates/latest.json";
const DEFAULT_DOWNLOAD_BASE: &str =
    "https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/";
const MANIFEST_MAX_BYTES: u64 = 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
struct CliArtifact {
    url: String,
    sha256: String,
}

#[derive(Debug, Deserialize)]
struct UpdateManifest {
    version: String,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    cli: HashMap<String, CliArtifact>,
}

#[derive(Clone, Debug)]
struct ReleaseInfo {
    version: String,
    date: Option<String>,
    artifact: CliArtifact,
}

/// `dtcode check-self`
///
/// 仅查询，不下载不安装。返回 10 表示发现新版本，方便 shell 脚本触发更新。
pub async fn check_only() -> Result<()> {
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   更新源:   AtomGit");

    let lookup_current = current.clone();
    let release = tokio::task::spawn_blocking(move || fetch_latest_release(&lookup_current))
        .await
        .context("自更新查询任务异常终止")?
        .context("查询更新清单失败")?;

    match release {
        Some(release) => {
            eprintln!(
                "📦 最新版本: {} ({})",
                release.version,
                release.date.unwrap_or_default()
            );
            eprintln!("🆕 发现新版本: {current} → {}", release.version);
            eprintln!("   运行 `dtcode update-self` 立即更新");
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
/// 检查、下载、校验并原子替换当前可执行文件。
pub async fn apply_update(yes: bool) -> Result<()> {
    let current = current_version();
    eprintln!("🔍 当前版本: {current}");
    eprintln!("   更新源:   AtomGit");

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
    let status = tokio::task::spawn_blocking(move || run_update(&update_current, true))
        .await
        .context("自更新任务异常终止")?
        .context("更新失败（当前程序未被替换）")?;

    match status {
        self_update::VersionStatus::UpToDate(_) => eprintln!("✅ 已是最新版本"),
        self_update::VersionStatus::Updated(version) => {
            eprintln!("🎉 已更新至 {version}");
            eprintln!("   新版本将在下次 `dtcode ...` 调用时生效");
        }
        // VersionStatus 标记 #[non_exhaustive]：上游可能新增变体，兜底不 panic。
        other => eprintln!("ℹ️ 更新状态: {}", other.version()),
    }
    Ok(())
}

fn current_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

fn is_newer_version(current: &str, remote: &str) -> Result<bool> {
    self_update::version::bump_is_greater(current, remote)
        .with_context(|| format!("更新清单版本格式无效: {remote}"))
}

fn manifest_url() -> String {
    std::env::var("DTCODE_UPDATE_MANIFEST_URL")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string())
}

fn download_base() -> String {
    std::env::var("DTCODE_UPDATE_DOWNLOAD_BASE")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_DOWNLOAD_BASE.to_string())
}

fn validate_artifact(artifact: &CliArtifact) -> Result<()> {
    let url = reqwest::Url::parse(&artifact.url).context("CLI 更新包 URL 无效")?;
    if url.scheme() != "https" {
        bail!("CLI 更新包必须使用 HTTPS");
    }
    let expected_base = download_base();
    if !artifact
        .url
        .starts_with(&format!("{}/", expected_base.trim_end_matches('/')))
    {
        bail!("CLI 更新包不属于受信任的 AtomGit Release 下载路径");
    }
    if artifact.sha256.len() != 64 || !artifact.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        bail!("CLI 更新包 SHA-256 格式无效");
    }
    Ok(())
}

fn fetch_manifest() -> Result<UpdateManifest> {
    let url = manifest_url();
    let parsed = reqwest::Url::parse(&url).context("更新清单 URL 无效")?;
    if parsed.scheme() != "https" {
        bail!("更新清单必须使用 HTTPS");
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .context("创建更新检查客户端失败")?;
    let mut response = client
        .get(parsed)
        .header(
            reqwest::header::USER_AGENT,
            concat!("dtcode/", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .with_context(|| format!("下载更新清单失败: {url}"))?;
    if response
        .content_length()
        .is_some_and(|length| length > MANIFEST_MAX_BYTES)
    {
        bail!("更新清单超过大小限制");
    }
    let mut bytes = Vec::new();
    response
        .by_ref()
        .take(MANIFEST_MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .context("读取更新清单失败")?;
    if bytes.len() as u64 > MANIFEST_MAX_BYTES {
        bail!("更新清单超过大小限制");
    }
    serde_json::from_slice(&bytes).context("更新清单 JSON 无效")
}

fn release_from_manifest(manifest: UpdateManifest, target: &str) -> Result<ReleaseInfo> {
    let artifact = manifest
        .cli
        .get(target)
        .cloned()
        .with_context(|| format!("更新清单不包含当前平台: {target}"))?;
    validate_artifact(&artifact)?;
    Ok(ReleaseInfo {
        version: manifest.version,
        date: manifest.pub_date,
        artifact,
    })
}

fn fetch_latest_release(current: &str) -> Result<Option<ReleaseInfo>> {
    let release = release_from_manifest(fetch_manifest()?, self_update::get_target())?;
    if !is_newer_version(current, &release.version)? {
        return Ok(None);
    }
    Ok(Some(release))
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).context("打开已下载更新包失败")?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).context("读取已下载更新包失败")?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn archive_name(url: &str) -> Result<String> {
    reqwest::Url::parse(url)
        .context("CLI 更新包 URL 无效")?
        .path_segments()
        .and_then(Iterator::last)
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .context("CLI 更新包 URL 缺少文件名")
}

fn run_update(current: &str, show_progress: bool) -> Result<self_update::VersionStatus> {
    let Some(release) = fetch_latest_release(current)? else {
        return Ok(self_update::VersionStatus::UpToDate(current.to_string()));
    };
    let temp_dir = tempfile::tempdir().context("创建更新临时目录失败")?;
    let archive_path = temp_dir.path().join(archive_name(&release.artifact.url)?);
    let archive_file = File::create(&archive_path).context("创建更新包临时文件失败")?;
    self_update::Download::from_url(&release.artifact.url)
        .show_download_progress(show_progress)
        .download_to(archive_file)
        .context("下载 CLI 更新包失败")?;

    let actual_hash = sha256_file(&archive_path)?;
    if !actual_hash.eq_ignore_ascii_case(&release.artifact.sha256) {
        bail!(
            "CLI 更新包 SHA-256 校验失败：期望 {}，实际 {}",
            release.artifact.sha256,
            actual_hash
        );
    }

    let binary_name = if cfg!(windows) {
        "dtcode.exe"
    } else {
        "dtcode"
    };
    self_update::Extract::from_source(&archive_path)
        .extract_file(temp_dir.path(), binary_name)
        .context("解压 CLI 更新包失败")?;
    self_replace::self_replace(temp_dir.path().join(binary_name))
        .context("替换当前 dtcode 可执行文件失败")?;
    Ok(self_update::VersionStatus::Updated(release.version))
}

/// 启动时静默检查；只提示，不自动下载，以免打断当前命令。
pub fn auto_check_in_background() {
    let current = current_version();
    if let Ok(Some(release)) = fetch_latest_release(&current) {
        eprintln!(
            "🆕 发现新版本: {current} → {}（运行 `dtcode update-self` 更新）",
            release.version
        );
    }
}

#[allow(dead_code)]
pub fn print_exe_path() {
    if let Ok(path) = std::env::current_exe() {
        eprintln!("exe path: {}", path.display());
        eprintln!("exe exists: {}", path.exists());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact() -> CliArtifact {
        CliArtifact {
            url: format!("{DEFAULT_DOWNLOAD_BASE}v0.7.0/dtcode-x86_64-unknown-linux-gnu.tar.gz"),
            sha256: "a".repeat(64),
        }
    }

    #[test]
    fn version_comparison_never_offers_a_downgrade() {
        assert!(is_newer_version("0.5.0", "0.6.0").unwrap());
        assert!(!is_newer_version("0.6.0", "0.5.0").unwrap());
        assert!(!is_newer_version("0.6.0", "0.6.0").unwrap());
    }

    #[test]
    fn selects_the_current_target_from_manifest() {
        let target = "x86_64-unknown-linux-gnu";
        let release = release_from_manifest(
            UpdateManifest {
                version: "0.7.0".into(),
                pub_date: Some("2026-08-13T00:00:00Z".into()),
                cli: HashMap::from([(target.into(), artifact())]),
            },
            target,
        )
        .unwrap();
        assert_eq!(release.version, "0.7.0");
        assert_eq!(release.artifact.sha256, "a".repeat(64));
    }

    #[test]
    fn rejects_untrusted_download_urls_and_bad_hashes() {
        let mut candidate = artifact();
        candidate.url = "https://example.com/dtcode.tar.gz".into();
        assert!(validate_artifact(&candidate).is_err());
        candidate = artifact();
        candidate.sha256 = "not-a-hash".into();
        assert!(validate_artifact(&candidate).is_err());
    }

    #[test]
    fn archive_name_ignores_query_parameters() {
        assert_eq!(
            archive_name("https://example.com/releases/dtcode.tar.gz?download=1").unwrap(),
            "dtcode.tar.gz".to_string()
        );
    }
}
