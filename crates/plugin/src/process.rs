//! MCP 进程管理器 — 管理 MCP 服务器子进程的生命周期。

use crate::client::McpClient;
use crate::tool_adapter::McpToolAdapter;
use crate::transport::stdio::{StdioConfig, StdioTransport};
use dtcloud_code_core::tool::Tool;
use std::collections::HashMap;
use std::sync::Arc;

/// 单个 MCP 进程的信息（供 UI 查询）。
pub struct McpProcessInfo {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub tools_count: usize,
    pub running: bool,
}

/// MCP 进程管理器 — 负责启动、查询和关闭 MCP 服务器子进程。
pub struct McpProcessManager {
    processes: HashMap<String, McpProcess>,
}

struct McpProcess {
    #[allow(dead_code)]
    client: Arc<McpClient>,
    tools: Vec<Arc<dyn Tool>>,
    command: String,
    args: Vec<String>,
}

impl McpProcessManager {
    pub fn new() -> Self {
        Self {
            processes: HashMap::new(),
        }
    }

    /// 启动一个 MCP 服务器并注册其工具。
    ///
    /// `parent_secrets`：该条目的来源是否可信到可以拿到父进程的敏感变量——
    /// 调用方按工作区信任状态与条目来源算出（`dtcloud_code_config::trust::
    /// gate_mcp_servers`），拿不准就传 `false`。
    pub async fn spawn(
        &mut self,
        name: &str,
        command: &str,
        args: &[String],
        env: &HashMap<String, String>,
        parent_secrets: bool,
    ) -> Result<Vec<Arc<dyn Tool>>, String> {
        let config = StdioConfig {
            command: command.to_string(),
            args: args.to_vec(),
            env: env.clone(),
            call_timeout: std::time::Duration::from_secs(30),
            // 安全默认：不继承父进程完整环境，详见 StdioConfig 字段文档。
            inherit_parent_env: false,
            parent_secrets,
        };

        let transport = StdioTransport::launch(&config)
            .await
            .map_err(|e| format!("启动 MCP 服务器 {name} 失败: {e}"))?;

        let transport = Arc::new(transport) as Arc<dyn crate::transport::Transport>;
        let client = Arc::new(McpClient::new(name, transport));

        client
            .initialize()
            .await
            .map_err(|e| format!("初始化 MCP 服务器 {name} 失败: {e}"))?;

        let tools = McpToolAdapter::from_server(client.clone())
            .await
            .map_err(|e| format!("获取 MCP 服务器 {name} 工具失败: {e}"))?;

        let tools_count = tools.len();
        self.processes.insert(
            name.to_string(),
            McpProcess {
                client,
                tools: tools.clone(),
                command: command.to_string(),
                args: args.to_vec(),
            },
        );

        eprintln!("[mcp] {name}: 已启动，注册 {tools_count} 个工具");
        Ok(tools)
    }

    /// 关闭指定服务器。
    pub async fn shutdown_one(&mut self, name: &str) -> Result<(), String> {
        if let Some(process) = self.processes.remove(name) {
            let _ = process.client.close().await;
            eprintln!("[mcp] {name}: 已关闭");
        }
        Ok(())
    }

    /// 关闭所有服务器。
    pub async fn shutdown_all(&mut self) {
        let names: Vec<String> = self.processes.keys().cloned().collect();
        for name in names {
            let _ = self.shutdown_one(&name).await;
        }
    }

    /// 列出运行中的服务器。
    pub fn list_running(&self) -> Vec<McpProcessInfo> {
        self.processes
            .iter()
            .map(|(name, p)| McpProcessInfo {
                name: name.clone(),
                command: p.command.clone(),
                args: p.args.clone(),
                tools_count: p.tools.len(),
                running: true,
            })
            .collect()
    }
}

impl Default for McpProcessManager {
    fn default() -> Self {
        Self::new()
    }
}
