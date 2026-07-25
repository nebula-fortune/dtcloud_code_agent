use dtcloud_code_config::{Config, McpServerEntry, PluginEntry};
use dtcloud_code_core::tool::Tool;
use dtcloud_code_plugin::client::McpClient;
use dtcloud_code_plugin::tool_adapter::McpToolAdapter;
use dtcloud_code_plugin::transport::http::{HttpConfig, HttpTransport};
use dtcloud_code_plugin::transport::stdio::{StdioConfig, StdioTransport};
use dtcloud_code_plugin::transport::Transport;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

pub struct ConnectedTools {
    pub tools: Vec<Arc<dyn Tool>>,
    clients: Vec<Arc<McpClient>>,
}

impl ConnectedTools {
    fn new() -> Self {
        Self {
            tools: Vec::new(),
            clients: Vec::new(),
        }
    }
}

pub async fn connect(config: &Config) -> ConnectedTools {
    let mut connected = ConnectedTools::new();
    let mut seen_servers = HashSet::new();

    for server in configured_servers(config) {
        if !seen_servers.insert(server.name.clone()) {
            tracing::warn!(server = %server.name, "MCP server configured multiple times; keeping first");
            continue;
        }

        match connect_server(&server).await {
            Ok((client, tools)) => {
                eprintln!(
                    "[mcp] {}: connected, registered {} tools",
                    server.name,
                    tools.len()
                );
                connected.clients.push(client);
                connected.tools.extend(tools);
            }
            Err(error) => {
                tracing::warn!(server = %server.name, %error, "MCP server failed to connect");
                eprintln!("[mcp] skipping {}: {}", server.name, error);
            }
        }
    }

    connected
}

async fn connect_server(
    server: &McpServerEntry,
) -> Result<(Arc<McpClient>, Vec<Arc<dyn Tool>>), String> {
    let transport: Arc<dyn Transport> = match server.transport.as_str() {
        "stdio" => {
            if server.command.is_empty() {
                return Err("stdio transport requires a command".to_string());
            }
            Arc::new(
                StdioTransport::launch(&StdioConfig {
                    command: server.command.clone(),
                    args: server.args.clone(),
                    env: server.env.clone(),
                })
                .await?,
            )
        }
        "http" => {
            if server.url.is_empty() {
                return Err("http transport requires a URL".to_string());
            }
            Arc::new(HttpTransport::new(&HttpConfig {
                url: server.url.clone(),
                headers: server.headers.clone(),
                timeout: server.call_timeout_seconds.map(Duration::from_secs),
            })?)
        }
        other => return Err(format!("unsupported transport '{other}'")),
    };

    let client = Arc::new(McpClient::new(&server.name, transport));
    client.initialize().await?;
    let tools = McpToolAdapter::from_server(client.clone())
        .await
        .map_err(|error| error.to_string())?;
    Ok((client, tools))
}

fn configured_servers(config: &Config) -> Vec<McpServerEntry> {
    let mut servers = config.mcp_servers.clone();
    servers.extend(config.plugins.iter().map(plugin_server));
    servers
}

fn plugin_server(plugin: &PluginEntry) -> McpServerEntry {
    McpServerEntry {
        name: plugin.name.clone(),
        transport: plugin.r#type.clone(),
        command: plugin.command.clone(),
        args: plugin.args.clone(),
        env: plugin.env.clone(),
        url: plugin.url.clone(),
        headers: plugin.headers.clone(),
        call_timeout_seconds: plugin.call_timeout_seconds,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn plugin(name: &str, command: &str) -> PluginEntry {
        PluginEntry {
            name: name.to_string(),
            r#type: "stdio".to_string(),
            command: command.to_string(),
            args: Vec::new(),
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            call_timeout_seconds: None,
            trusted_read_only_tools: Vec::new(),
        }
    }

    #[test]
    fn plugins_are_converted_to_runtime_servers() {
        let config = Config {
            plugins: vec![plugin("alpha", "alpha-server")],
            ..Default::default()
        };

        let servers = configured_servers(&config);

        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].name, "alpha");
        assert_eq!(servers[0].command, "alpha-server");
    }

    #[test]
    fn native_servers_and_plugins_are_both_connected() {
        let config = Config {
            mcp_servers: vec![McpServerEntry {
                name: "native".to_string(),
                transport: "http".to_string(),
                command: String::new(),
                args: Vec::new(),
                env: HashMap::new(),
                url: "http://localhost/mcp".to_string(),
                headers: HashMap::new(),
                call_timeout_seconds: Some(5),
            }],
            plugins: vec![plugin("plugin", "plugin-server")],
            ..Default::default()
        };

        let servers = configured_servers(&config);

        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].name, "native");
        assert_eq!(servers[1].name, "plugin");
    }
}
