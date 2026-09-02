pub(super) async fn handle_plugin_args(rest: &str) {
    let mut parts = rest.split_whitespace();
    let sub = parts.next().unwrap_or("");
    match sub {
        "" => eprintln!(
            "\x1b[33m用法:\x1b[0m /plugin install <git-url> | /plugin list | /plugin remove <name>"
        ),
        "install" => match parts.next() {
            Some(url) => handle_plugin_install(url).await,
            None => eprintln!("\x1b[33m用法:\x1b[0m /plugin install <git-url>"),
        },
        "list" => handle_plugin_list(),
        "remove" => match parts.next() {
            Some(name) => handle_plugin_remove(name),
            None => eprintln!("\x1b[33m用法:\x1b[0m /plugin remove <name>"),
        },
        other => {
            eprintln!("\x1b[33mUnknown /plugin subcommand:\x1b[0m {other}  (install|list|remove)")
        }
    }
}

pub(super) async fn handle_plugin_install(url: &str) {
    // install 内含同步 git clone + fs 操作，放 spawn_blocking 避免阻塞 executor。
    let url = url.to_string();
    let install_result =
        match tokio::task::spawn_blocking(move || dtcloud_code_core::plugin_install::install(&url))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                eprintln!("\x1b[31mInstall task failed:\x1b[0m {e}");
                return;
            }
        };
    match install_result {
        Ok(_) => {
            eprintln!("技能和命令已加载到 ~/.dtcloud-code/，下次会话生效。");
            // HOME 无法解析时不拼路径（`unwrap_or_default` 会得到根路径
            // `/.dtcloud-code/plugins`），跳过这次探测即可——读取结果本就被丢弃。
            if let Some(data_dir) = dtcloud_code_core::util::dtcloud_data_dir() {
                let _ = tokio::fs::read_to_string(data_dir.join("plugins")).await;
            }
            eprintln!(
                "\x1b[90mNote: restart `dtcode chat` for new MCP servers to register.\x1b[0m"
            );
        }
        Err(e) => eprintln!("\x1b[31mInstall failed:\x1b[0m {e}"),
    }
}

pub(super) fn handle_plugin_list() {
    match dtcloud_code_core::plugin_install::list_installed() {
        Ok(plugins) if plugins.is_empty() => {
            eprintln!("没有已安装的插件。试试: /plugin install <git-url>");
        }
        Ok(plugins) => {
            eprintln!("\n\x1b[1mInstalled plugins ({}):\x1b[0m", plugins.len());
            for (name, path) in &plugins {
                let skill_marker = if path.join("SKILL.md").exists()
                    || path.join(".dtcloud-code").join("skills").is_dir()
                    || path.join("skills").is_dir()
                {
                    "skills"
                } else {
                    ""
                };
                let cmd_marker = if path.join(".dtcloud-code").join("commands").is_dir()
                    || path.join("commands").is_dir()
                {
                    "cmds"
                } else {
                    ""
                };
                let mcp_marker = if path.join("plugin.toml").exists() {
                    "mcp"
                } else {
                    ""
                };
                let markers = [skill_marker, cmd_marker, mcp_marker]
                    .iter()
                    .filter(|marker| !marker.is_empty())
                    .copied()
                    .collect::<Vec<_>>()
                    .join(",");
                let markers = if markers.is_empty() {
                    "-".to_string()
                } else {
                    markers
                };
                eprintln!("  \x1b[36m{}\x1b[0m [{}] {}", name, markers, path.display());
            }
            eprintln!();
        }
        Err(e) => eprintln!("\x1b[31mList failed:\x1b[0m {e}"),
    }
}

pub(super) fn handle_plugin_remove(name: &str) {
    match dtcloud_code_core::plugin_install::remove(name) {
        Ok(true) => {}
        Ok(false) => eprintln!("\x1b[33mNo plugin named '{name}' is installed.\x1b[0m"),
        Err(e) => eprintln!("\x1b[31mRemove failed:\x1b[0m {e}"),
    }
}
