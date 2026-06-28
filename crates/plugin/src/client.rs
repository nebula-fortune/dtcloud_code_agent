//! MCP client: manages the lifecycle of an MCP server connection.

/// An MCP client connected to a single server.
pub struct McpClient {
    name: String,
    // transport: Box<dyn Transport>,  // TODO: M5
}

impl McpClient {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Initialize the MCP connection (handshake).
    pub async fn initialize(&self) -> Result<(), String> {
        // TODO: M5 — send initialize + notifications/initialized
        Ok(())
    }

    /// List tools provided by the server.
    pub async fn list_tools(&self) -> Result<Vec<serde_json::Value>, String> {
        // TODO: M5 — send tools/list
        Ok(Vec::new())
    }

    /// Call a tool on the server.
    pub async fn call_tool(
        &self,
        _name: &str,
        _arguments: serde_json::Value,
    ) -> Result<String, String> {
        // TODO: M5 — send tools/call
        Err("MCP plugin not yet implemented".to_string())
    }
}
