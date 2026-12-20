//! `dtcode plugin install|list|remove|market` — manage plugins without booting the agent.

use clap::Subcommand;

/// Subcommands for `dtcode plugin`.
#[derive(Subcommand, Debug, Clone)]
pub enum PluginAction {
    /// Clone a plugin repo into ~/.dtcloud-code/plugins/ and surface its skills/commands.
    /// 传 git URL（或本地路径）直接安装；传纯名字则先经插件市场索引解析
    /// （需配置 `[plugin_market].index_url`，见 `dtcode plugin market`）。
    Install {
        /// Git URL, local path, or a market index name.
        url: String,
    },
    /// List installed plugins.
    List,
    /// Remove an installed plugin.
    Remove {
        /// Plugin name.
        name: String,
    },
    /// 浏览插件市场索引（`[plugin_market].index_url`）。列出可安装插件与
    /// 安装状态；索引未配置或不可达时报错并说明。
    Market {
        /// 强制绕过缓存重新拉取索引。
        #[arg(long)]
        refresh: bool,
    },
}

/// Run a plugin subcommand. async：market/按名安装要拉索引（main 的
/// tokio runtime 内直接 .await，禁嵌套 runtime）。
pub async fn run(action: PluginAction) -> anyhow::Result<()> {
    match action {
        PluginAction::Install { url } => {
            // 本地路径 / URL（含 scheme）→ 直接安装；纯名字 → 市场索引解析。
            let looks_direct = url.contains("://")
                || url.starts_with('/')
                || url.starts_with('.')
                || std::path::Path::new(&url).exists();
            let resolved = if looks_direct {
                url
            } else {
                resolve_from_market(&url).await.map_err(|e| {
                    anyhow::anyhow!(
                        "{e}\n提示: 按名安装需配置插件市场索引（config `[plugin_market]` 段的 index_url，见 `dtcode plugin market`）；\
                         也可直接 `dtcode plugin install <git-url>`"
                    )
                })?
            };
            // install 内含同步 git clone + 文件操作，放 spawn_blocking。
            tokio::task::spawn_blocking(move || {
                dtcloud_code_core::plugin_install::install(&resolved)
            })
            .await
            .map_err(|e| anyhow::anyhow!("安装任务异常: {e}"))?
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            Ok(())
        }
        PluginAction::List => {
            let plugins =
                tokio::task::spawn_blocking(dtcloud_code_core::plugin_install::list_installed)
                    .await
                    .map_err(|e| anyhow::anyhow!("列出任务异常: {e}"))?
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
            if plugins.is_empty() {
                println!("没有已安装的插件。");
                println!(
                    "试试: dtcode plugin market（浏览目录）或 dtcode plugin install <git-url>"
                );
                return Ok(());
            }
            println!("已安装插件 ({}):", plugins.len());
            for (name, path) in &plugins {
                let mut markers: Vec<&str> = Vec::new();
                if path.join("SKILL.md").exists()
                    || path.join(".dtcloud-code").join("skills").is_dir()
                    || path.join("skills").is_dir()
                {
                    markers.push("skills");
                }
                if path.join(".dtcloud-code").join("commands").is_dir()
                    || path.join("commands").is_dir()
                {
                    markers.push("cmds");
                }
                if path.join("plugin.toml").exists() {
                    markers.push("mcp");
                }
                let m = if markers.is_empty() {
                    "-".to_string()
                } else {
                    markers.join(",")
                };
                println!("  {} [{}] {}", name, m, path.display());
            }
            Ok(())
        }
        PluginAction::Remove { name } => {
            // remove 内含递归删除目录，放 spawn_blocking。
            let display_name = name.clone();
            let removed = tokio::task::spawn_blocking(move || {
                dtcloud_code_core::plugin_install::remove(&name)
            })
            .await
            .map_err(|e| anyhow::anyhow!("移除任务异常: {e}"))?
            .map_err(|e| anyhow::anyhow!("{e}"))?;
            if !removed {
                println!("没有名为 '{display_name}' 的插件。");
            }
            Ok(())
        }
        PluginAction::Market { refresh } => market(refresh).await,
    }
}

/// `plugin market`：拉取（或命中缓存）索引并打印目录，标注安装状态。
async fn market(refresh: bool) -> anyhow::Result<()> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let index_url = config.plugin_market.index_url.trim().to_string();
    if index_url.is_empty() {
        anyhow::bail!(
            "插件市场未配置：在 config.toml 加 `[plugin_market]` 段并填 index_url（返回 \
             {{\"version\":1,\"plugins\":[…]}} JSON 的任意 HTTP 源）"
        );
    }
    let ttl = if refresh {
        0
    } else {
        config.plugin_market.cache_ttl_secs.unwrap_or(3600)
    };
    let (index, from_cache) = dtcloud_code_core::plugin_market::load_index(&index_url, ttl)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let installed: std::collections::HashSet<String> =
        tokio::task::spawn_blocking(dtcloud_code_core::plugin_install::list_installed)
            .await
            .map_err(|e| anyhow::anyhow!("列出任务异常: {e}"))?
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .into_iter()
            .map(|(n, _)| n)
            .collect();
    let source = if from_cache { "缓存" } else { "索引源" };
    println!(
        "插件市场 ({}，来自{}): {}",
        index.plugins.len(),
        source,
        index_url
    );
    for entry in &index.plugins {
        let state = if installed.contains(&entry.name) {
            "已安装"
        } else {
            "可安装"
        };
        let tag = if entry.official { " [官方]" } else { "" };
        println!(
            "  {:<24} {}{} — {}",
            entry.name,
            state,
            tag,
            if entry.description.is_empty() {
                "(无描述)"
            } else {
                &entry.description
            }
        );
    }
    println!("\n安装: dtcode plugin install <名字>");
    Ok(())
}

/// 按名从市场索引解析 git URL（大小写不敏感）。
async fn resolve_from_market(name: &str) -> Result<String, String> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let index_url = config.plugin_market.index_url.trim().to_string();
    if index_url.is_empty() {
        return Err(format!("'{name}' 不是 git URL，且插件市场未配置"));
    }
    let ttl = config.plugin_market.cache_ttl_secs.unwrap_or(3600);
    let (index, _) = dtcloud_code_core::plugin_market::load_index(&index_url, ttl).await?;
    dtcloud_code_core::plugin_market::resolve(&index, name)
        .map(|e| e.url.clone())
        .ok_or_else(|| {
            format!(
                "市场索引中没有名为 '{name}' 的插件（共 {} 条）",
                index.plugins.len()
            )
        })
}
