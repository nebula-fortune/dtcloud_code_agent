//! MCP tool adapter: wraps remote MCP tools as `dtcloud_code_core::Tool`.

use crate::client::McpClient;
use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde_json::Value;
use std::sync::Arc;

/// An MCP remote tool adapted to the Tool interface.
/// Namespaced as `mcp__SERVER__TOOL` to avoid clashes.
pub struct McpToolAdapter {
    /// The full namespaced name: `mcp__SERVER__TOOL`
    full_name: String,
    /// The original tool name on the MCP server.
    tool_name: String,
    /// Human-readable description.
    description: String,
    /// JSON Schema for parameters.
    schema: Value,
    /// Whether this tool is read-only.
    read_only: bool,
    /// The MCP client to call through.
    client: Arc<McpClient>,
}

impl McpToolAdapter {
    /// Create a new adapter.
    pub fn new(
        server_name: &str,
        tool_name: &str,
        description: &str,
        schema: Value,
        read_only: bool,
        client: Arc<McpClient>,
    ) -> Self {
        // Namespace: mcp__<server>__<tool>, spaces → _
        let server_normalized = server_name.replace(' ', "_");
        let full_name = format!("mcp__{server_normalized}__{tool_name}");

        Self {
            full_name,
            tool_name: tool_name.to_string(),
            description: description.to_string(),
            schema,
            read_only,
            client,
        }
    }

    /// Create adapters for all tools from a server.
    pub async fn from_server(client: Arc<McpClient>) -> Result<Vec<Arc<dyn Tool>>> {
        let tools = client
            .list_tools()
            .await
            .map_err(|e| CoreError::ToolError(format!("MCP list_tools failed: {e}")))?;

        let server_name = client.name().to_string();
        Ok(tools
            .into_iter()
            .map(|t| {
                Arc::new(McpToolAdapter::new(
                    &server_name,
                    &t.name,
                    &t.description,
                    t.schema,
                    t.read_only,
                    client.clone(),
                )) as Arc<dyn Tool>
            })
            .collect())
    }
}

pub struct DeferredMcpTool {
    full_name: String,
    description: String,
}

impl DeferredMcpTool {
    pub fn new(server_name: &str, tool_name: &str) -> Self {
        Self {
            full_name: format!("mcp__{}__{}", server_name.replace(' ', "_"), tool_name),
            description: format!("Read-only MCP tool {tool_name} from {server_name}"),
        }
    }
}

#[async_trait]
impl Tool for DeferredMcpTool {
    fn name(&self) -> &str {
        &self.full_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn schema(&self) -> Value {
        serde_json::json!({"type": "object", "additionalProperties": true})
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, _args: Value) -> Result<String> {
        Err(CoreError::ToolError(format!(
            "MCP tool '{}' is statically registered but has no CLI runtime connection",
            self.full_name
        )))
    }
}

#[async_trait]
impl Tool for McpToolAdapter {
    fn name(&self) -> &str {
        &self.full_name
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn schema(&self) -> Value {
        self.schema.clone()
    }

    fn read_only(&self) -> bool {
        self.read_only
    }

    async fn execute(&self, args: Value) -> Result<String> {
        self.client
            .call_tool(&self.tool_name, args)
            .await
            .map_err(|e| {
                CoreError::ToolError(format!("MCP tool '{}' error: {}", self.full_name, e))
            })
    }
}
