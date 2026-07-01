//! MCP client: manages the lifecycle of an MCP server connection.

use crate::transport::Transport;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::Mutex;

/// An MCP client connected to a single server.
pub struct McpClient {
    name: String,
    transport: Arc<dyn Transport>,
    initialized: Mutex<bool>,
}

impl McpClient {
    /// Create a new MCP client with the given transport.
    pub fn new(name: &str, transport: Arc<dyn Transport>) -> Self {
        Self {
            name: name.to_string(),
            transport,
            initialized: Mutex::new(false),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Initialize the MCP connection (handshake).
    pub async fn initialize(&self) -> Result<(), String> {
        let params = serde_json::json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {
                "name": "dtcloud-code",
                "version": env!("CARGO_PKG_VERSION")
            }
        });

        let result = self.transport.call("initialize", params).await?;

        // Send initialized notification.
        self.transport
            .notify(
                "notifications/initialized",
                Value::Object(serde_json::Map::new()),
            )
            .await?;

        *self.initialized.lock().await = true;
        tracing::info!(server = %self.name, "MCP server initialized: {:?}", result);

        Ok(())
    }

    /// List tools provided by the server.
    pub async fn list_tools(&self) -> Result<Vec<McpToolInfo>, String> {
        let result = self
            .transport
            .call("tools/list", Value::Object(serde_json::Map::new()))
            .await?;

        let tools = result
            .get("tools")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "tools/list response missing 'tools' array".to_string())?;

        let mut tool_infos = Vec::new();
        for tool_val in tools {
            let name = tool_val
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let description = tool_val
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let schema = tool_val
                .get("inputSchema")
                .cloned()
                .unwrap_or(Value::Object(serde_json::Map::new()));
            let read_only = tool_val
                .get("annotations")
                .and_then(|a| a.get("readOnlyHint"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);

            tool_infos.push(McpToolInfo {
                name,
                description,
                schema,
                read_only,
            });
        }

        tracing::info!(server = %self.name, count = tool_infos.len(), "listed MCP tools");
        Ok(tool_infos)
    }

    /// Call a tool on the server.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<String, String> {
        let params = serde_json::json!({
            "name": name,
            "arguments": arguments
        });

        let result = self.transport.call("tools/call", params).await?;

        // Extract text content from the result.
        if let Some(content) = result.get("content").and_then(|c| c.as_array()) {
            let texts: Vec<String> = content
                .iter()
                .filter_map(|item| {
                    if item.get("type")?.as_str()? == "text" {
                        item.get("text")?
                            .as_str()
                            .map(std::string::ToString::to_string)
                    } else {
                        None
                    }
                })
                .collect();
            if !texts.is_empty() {
                return Ok(texts.join("\n"));
            }
        }

        // Fallback: return the raw result.
        Ok(serde_json::to_string_pretty(&result).unwrap_or_else(|_| format!("{result:?}")))
    }

    /// List prompts provided by the server.
    pub async fn list_prompts(&self) -> Result<Vec<McpPromptInfo>, String> {
        let result = self
            .transport
            .call("prompts/list", Value::Object(serde_json::Map::new()))
            .await?;

        let prompts = result
            .get("prompts")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "prompts/list response missing 'prompts' array".to_string())?;

        Ok(prompts
            .iter()
            .filter_map(|p| {
                Some(McpPromptInfo {
                    name: p.get("name")?.as_str()?.to_string(),
                    description: p
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                })
            })
            .collect())
    }

    /// Shut down the connection.
    pub async fn close(&self) -> Result<(), String> {
        self.transport.close().await
    }
}

/// Info about an MCP tool (from tools/list).
#[derive(Debug, Clone)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub read_only: bool,
}

/// Info about an MCP prompt (from prompts/list).
#[derive(Debug, Clone)]
pub struct McpPromptInfo {
    pub name: String,
    pub description: String,
}
