//! MCP Server 管理命令。

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone)]
pub struct McpServer {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: std::collections::HashMap<String, String>,
    pub source: String,
}

/// 列出已安装的 MCP 插件。
#[tauri::command]
pub async fn list_mcp_servers() -> Result<Vec<McpServer>, String> {
    let mut servers = Vec::new();
    let home = std::env::var("HOME").unwrap_or_default();

    let plugin_dirs = [
        (format!("{home}/.dtcloud-code/plugins"), "global"),
        (".dtcloud-code/plugins".to_string(), "project"),
    ];

    for (dir, source) in &plugin_dirs {
        let dir_path = Path::new(dir);
        if !dir_path.is_dir() {
            continue;
        }
        if let Ok(entries) = std::fs::read_dir(dir_path) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                // 检查是否有 manifest.json 或 plugin.json
                let manifest = path.join("manifest.json");
                let plugin_json = path.join("plugin.json");
                let config_file = if manifest.exists() {
                    manifest
                } else if plugin_json.exists() {
                    plugin_json
                } else {
                    continue;
                };

                if let Ok(content) = std::fs::read_to_string(&config_file) {
                    if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                        let command = json
                            .get("command")
                            .and_then(|c| c.as_str())
                            .unwrap_or("")
                            .to_string();
                        let args: Vec<String> = json
                            .get("args")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(String::from))
                                    .collect()
                            })
                            .unwrap_or_default();
                        servers.push(McpServer {
                            name,
                            command,
                            args,
                            env: std::collections::HashMap::new(),
                            source: source.to_string(),
                        });
                    }
                }
            }
        }
    }

    Ok(servers)
}

/// 安装 MCP 插件（从 git 仓库克隆）。
#[tauri::command]
pub async fn install_mcp_server(git_url: String, name: Option<String>) -> Result<(), String> {
    let plugin_name = name.unwrap_or_else(|| {
        git_url
            .trim_end_matches(".git")
            .rsplit('/')
            .next()
            .unwrap_or("plugin")
            .to_string()
    });

    let dir = ".dtcloud-code/plugins";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let target = format!("{dir}/{plugin_name}");
    if Path::new(&target).exists() {
        return Err(format!("插件已存在: {plugin_name}"));
    }

    let status = std::process::Command::new("git")
        .args(["clone", "--depth", "1", &git_url, &target])
        .status()
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        return Err(format!("克隆失败: {git_url}"));
    }

    Ok(())
}

/// 卸载 MCP 插件。
#[tauri::command]
pub async fn uninstall_mcp_server(name: String) -> Result<(), String> {
    let targets = [
        format!(".dtcloud-code/plugins/{name}"),
        format!(
            "{}/.dtcloud-code/plugins/{name}",
            std::env::var("HOME").unwrap_or_default()
        ),
    ];

    for target in &targets {
        if Path::new(target).exists() {
            std::fs::remove_dir_all(target).map_err(|e| format!("删除失败: {e}"))?;
            return Ok(());
        }
    }

    Err(format!("插件不存在: {name}"))
}
