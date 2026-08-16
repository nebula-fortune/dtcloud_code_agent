//! MCP Server 管理命令。

use super::config::home_str;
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

/// 插件目录只接受单层安全名称，防止安装或卸载时发生路径穿越。
fn validate_plugin_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains(['/', '\\'])
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err("插件名称只能包含字母、数字、下划线、连字符和点".to_string());
    }
    Ok(())
}

/// 列出已安装的 MCP 插件。
#[tauri::command]
pub async fn list_mcp_servers() -> Result<Vec<McpServer>, String> {
    let mut servers = Vec::new();
    let home = home_str();

    let plugin_dirs = [
        (format!("{home}/.dtcloud-code/plugins"), "global"),
        (".dtcloud-code/plugins".to_string(), "project"),
    ];

    for (dir, source) in &plugin_dirs {
        let dir_path = Path::new(dir);
        if tokio::fs::try_exists(dir_path).await.unwrap_or(false) {
            if let Ok(mut entries) = tokio::fs::read_dir(dir_path).await {
                while let Ok(Some(entry)) = entries.next_entry().await {
                    let path = entry.path();
                    if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    // 检查是否有 manifest.json 或 plugin.json
                    let manifest = path.join("manifest.json");
                    let plugin_json = path.join("plugin.json");
                    let config_file = if tokio::fs::try_exists(&manifest).await.unwrap_or(false) {
                        manifest
                    } else if tokio::fs::try_exists(&plugin_json).await.unwrap_or(false) {
                        plugin_json
                    } else {
                        continue;
                    };

                    if let Ok(content) = tokio::fs::read_to_string(&config_file).await {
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
    validate_plugin_name(&plugin_name)?;

    let dir = ".dtcloud-code/plugins";
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("创建目录失败: {e}"))?;

    let target = format!("{dir}/{plugin_name}");
    if tokio::fs::try_exists(&target).await.unwrap_or(false) {
        return Err(format!("插件已存在: {plugin_name}"));
    }

    let status = tokio::process::Command::new("git")
        .args(["clone", "--depth", "1", &git_url, &target])
        .status()
        .await
        .map_err(|e| format!("git clone 失败: {e}"))?;

    if !status.success() {
        return Err(format!("克隆失败: {git_url}"));
    }

    Ok(())
}

/// 卸载 MCP 插件。
#[tauri::command]
pub async fn uninstall_mcp_server(name: String) -> Result<(), String> {
    validate_plugin_name(&name)?;
    let targets = [
        format!(".dtcloud-code/plugins/{name}"),
        format!("{}/.dtcloud-code/plugins/{name}", home_str()),
    ];

    for target in &targets {
        if tokio::fs::try_exists(target).await.unwrap_or(false) {
            tokio::fs::remove_dir_all(target)
                .await
                .map_err(|e| format!("删除失败: {e}"))?;
            return Ok(());
        }
    }

    Err(format!("插件不存在: {name}"))
}

#[cfg(test)]
mod tests {
    use super::validate_plugin_name;

    #[test]
    fn plugin_name_rejects_path_traversal() {
        assert!(validate_plugin_name("github-mcp").is_ok());
        assert!(validate_plugin_name("../outside").is_err());
        assert!(validate_plugin_name("nested/plugin").is_err());
    }
}
