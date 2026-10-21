//! `dtcode trust add [path]` / `dtcode trust list` — 管理用户级工作区受信列表。
//!
//! 受信判定（`dtcloud_code_config::trust`）只认 `~/.dtcloud-code/config.toml`
//! 的 `[workspace].trusted_paths`；本命令是其唯一写入入口（`add` 幂等且保留
//! 文件其余内容）。不受信工作区会停用项目级 hooks / MCP（各过滤点共用一条
//! 一次性提示）。

use clap::Subcommand;

/// Subcommands for `dtcode trust`.
#[derive(Subcommand, Debug, Clone)]
pub enum TrustAction {
    /// 把目录加入受信列表（默认当前目录）；已被覆盖时幂等跳过。
    Add {
        /// 要信任的工作区目录，支持 `~` 前缀。
        path: Option<std::path::PathBuf>,
    },
    /// 列出用户级受信路径。
    List,
}

/// Run a trust subcommand.
pub fn run(action: TrustAction) -> anyhow::Result<()> {
    match action {
        TrustAction::Add { path } => {
            let raw = match path {
                Some(p) => p,
                None => {
                    std::env::current_dir().map_err(|e| anyhow::anyhow!("cannot read cwd: {e}"))?
                }
            };
            let target = dtcloud_code_config::trust::expand_tilde(raw.to_string_lossy().as_ref());
            match dtcloud_code_config::trust::add_trusted_path(&target) {
                Ok(outcome) => match outcome {
                    dtcloud_code_config::trust::TrustAddOutcome::Added => {
                        println!("已加入受信列表: {}", target.display());
                    }
                    dtcloud_code_config::trust::TrustAddOutcome::AlreadyTrusted => {
                        println!("已在受信列表，跳过: {}", target.display());
                    }
                },
                Err(e) => anyhow::bail!("写入受信列表失败: {e}"),
            }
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
                println!("  {entry}");
            }
            Ok(())
        }
    }
}
