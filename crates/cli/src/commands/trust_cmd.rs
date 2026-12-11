//! `dtcode trust add|list|revoke` — 管理用户级工作区受信列表与**内容指纹**。
//!
//! 受信判定（`dtcloud_code_config::trust`）是**路径 + 内容**双判：
//! - `~/.dtcloud-code/config.toml` 的 `[workspace].trusted_paths` 记路径；
//! - `~/.dtcloud-code/trust-fingerprints.json` 记授权时项目可执行内容的指纹
//!   （`.dtcloud-code/hooks.json` + 项目 skills 的 `SKILL.md`）。
//!
//! 只按路径授权不够：`git pull` / 切换分支能在**不换路径**的前提下换掉 hooks
//! 内容，而项目 skills 的 `allowed-tools` 还能替我们授予工具权限。指纹对不上
//! 时项目级 hooks / MCP / skills 一律停用，需重新 `add` 授权。
//!
//! 本命令是这两个存储的唯一写入入口。

use clap::Subcommand;
use dtcloud_code_config::trust::TrustStatus;

/// Subcommands for `dtcode trust`.
#[derive(Subcommand, Debug, Clone)]
pub enum TrustAction {
    /// 把目录加入受信列表并固定当前内容指纹（默认当前目录）；已一致时幂等跳过。
    Add {
        /// 要信任的工作区目录，支持 `~` 前缀。
        path: Option<std::path::PathBuf>,
    },
    /// 列出受信路径及其内容指纹状态。
    List,
    /// 撤销目录信任（同时清除内容指纹）。
    Revoke {
        /// 要撤销的工作区目录，支持 `~` 前缀。
        path: Option<std::path::PathBuf>,
    },
}

fn resolve_target(path: Option<std::path::PathBuf>) -> anyhow::Result<std::path::PathBuf> {
    let raw = match path {
        Some(p) => p,
        None => std::env::current_dir().map_err(|e| anyhow::anyhow!("cannot read cwd: {e}"))?,
    };
    Ok(dtcloud_code_config::trust::expand_tilde(
        raw.to_string_lossy().as_ref(),
    ))
}

fn short_fingerprint(fingerprint: &str) -> &str {
    &fingerprint[..12.min(fingerprint.len())]
}

/// Run a trust subcommand.
pub fn run(action: TrustAction) -> anyhow::Result<()> {
    match action {
        TrustAction::Add { path } => {
            let target = resolve_target(path)?;
            let outcome = dtcloud_code_config::trust::add_trusted_path(&target)
                .map_err(|e| anyhow::anyhow!("写入受信列表失败: {e}"))?;
            let fingerprint = dtcloud_code_config::trust::project_surface_fingerprint(&target);
            match outcome {
                dtcloud_code_config::trust::TrustAddOutcome::Added => {
                    println!("已加入受信列表并固定内容指纹: {}", target.display());
                }
                dtcloud_code_config::trust::TrustAddOutcome::Refreshed => {
                    println!(
                        "已刷新内容指纹（此前未记录或内容已变更）: {}",
                        target.display()
                    );
                }
                dtcloud_code_config::trust::TrustAddOutcome::AlreadyTrusted => {
                    println!("已受信且内容一致，跳过: {}", target.display());
                }
            }
            println!("  内容指纹: {}", short_fingerprint(&fingerprint));
            Ok(())
        }
        TrustAction::List => {
            let entries = dtcloud_code_config::trust::trusted_paths();
            if entries.is_empty() {
                println!("受信列表为空。运行 `dtcode trust add [path]` 信任当前目录。");
                return Ok(());
            }
            println!("受信路径 ({}):", entries.len());
            for entry in &entries {
                let path = dtcloud_code_config::trust::expand_tilde(entry);
                let status = match dtcloud_code_config::trust::trust_status(&path) {
                    TrustStatus::Trusted => "内容一致",
                    TrustStatus::ContentChanged => {
                        "⚠ 内容已变更或未记录指纹（项目 hooks/MCP/skills 已停用）"
                    }
                    TrustStatus::Untrusted => "⚠ 条目未命中当前路径（检查写法）",
                };
                println!("  {entry}  [{status}]");
            }
            Ok(())
        }
        TrustAction::Revoke { path } => {
            let target = resolve_target(path)?;
            match dtcloud_code_config::trust::revoke_trusted_path(&target) {
                Ok(true) => {
                    println!("已撤销信任并清除内容指纹: {}", target.display());
                    Ok(())
                }
                Ok(false) => {
                    println!("未找到受信记录，无需撤销: {}", target.display());
                    Ok(())
                }
                Err(e) => anyhow::bail!("撤销信任失败: {e}"),
            }
        }
    }
}
