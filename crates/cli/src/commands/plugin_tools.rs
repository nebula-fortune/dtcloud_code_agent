use dtcloud_code_config::{Config, McpServerEntry, PluginEntry};
use dtcloud_code_core::tool::Tool;
use dtcloud_code_plugin::client::McpClient;
use dtcloud_code_plugin::tool_adapter::McpToolAdapter;
use dtcloud_code_plugin::transport::http::{HttpConfig, HttpTransport};
use dtcloud_code_plugin::transport::stdio::{StdioConfig, StdioTransport};
use dtcloud_code_plugin::transport::Transport;
use futures::future::join_all;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// Default stdio MCP per-call timeout when none is configured.
const DEFAULT_STDIO_CALL_TIMEOUT_SECS: u64 = 30;

/// Bound for concurrent MCP server connection at startup. Higher than 1 so a
/// slow server doesn't block the rest; lower than `usize::MAX` so a burst of
/// dead servers doesn't blow up file descriptors or socket pool size.
const MCP_STARTUP_CONCURRENCY: usize = 4;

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
    connect_inner(configured_servers(config)).await
}

/// Internal entry point that takes the already-merged server list. Tests use
/// this directly to bypass the `Config` dependency.
pub async fn connect_inner(servers: Vec<McpServerEntry>) -> ConnectedTools {
    let mut seen_servers = HashSet::new();
    let semaphore = Arc::new(Semaphore::new(MCP_STARTUP_CONCURRENCY));

    // Connect all servers concurrently with a bounded semaphore. Serial
    // connection meant a single slow / dead server at startup blocked
    // every other one — operators with N MCP servers waited N × startup
    // even when only one was broken. With concurrency, startup time is
    // O(max(server_time)) not O(sum(server_time)).
    let futures = servers
        .into_iter()
        .filter(|server| seen_servers.insert(server.name.clone()))
        .map(|server| {
            let sem = semaphore.clone();
            async move {
                let _permit = sem.acquire_owned().await.expect("semaphore closed");
                connect_server(&server).await
            }
        });

    let mut connected = ConnectedTools::new();
    for result in join_all(futures).await {
        match result {
            Ok((client, tools)) => {
                eprintln!(
                    "[mcp] {}: connected, registered {} tools",
                    client.name(),
                    tools.len()
                );
                connected.clients.push(client);
                connected.tools.extend(tools);
            }
            Err(error) => {
                tracing::warn!(%error, "MCP server failed to connect");
                eprintln!("[mcp] skipping: {}", error);
            }
        }
    }

    // Final pass: tool-level dedupe. `Registry::register` silently overwrites
    // by final tool name, so two MCP servers that resolve to the same
    // `mcp__<server>__<tool>` after the same spaces→underscores normalization
    // `McpToolAdapter` applies would lose the first registration without
    // any signal. Surface the conflict here with a warning naming BOTH raw
    // server sections (the post-normalization name is the same for both,
    // so we need the originals to tell them apart in the warning).
    connected.tools = dedupe_tools(connected.tools);

    connected
}

async fn connect_server(
    server: &McpServerEntry,
) -> Result<(Arc<McpClient>, Vec<Arc<dyn Tool>>), String> {
    let transport: Arc<dyn Transport> = match server.transport.as_str() {
        "stdio" => {
            if server.command.is_empty() {
                return Err(format!(
                    "stdio transport requires a command (server '{}')",
                    server.name
                ));
            }
            let timeout = Duration::from_secs(
                server
                    .call_timeout_seconds
                    .unwrap_or(DEFAULT_STDIO_CALL_TIMEOUT_SECS),
            );
            Arc::new(
                StdioTransport::launch(&StdioConfig {
                    command: server.command.clone(),
                    args: server.args.clone(),
                    env: server.env.clone(),
                    call_timeout: timeout,
                    inherit_parent_env: server.inherit_parent_env,
                })
                .await?,
            )
        }
        "http" => {
            if server.url.is_empty() {
                return Err(format!(
                    "http transport requires a URL (server '{}')",
                    server.name
                ));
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

/// Deduplicate `McpToolAdapter` instances by their final namespaced name
/// (after the same `spaces → underscores` normalization the adapter uses).
/// First occurrence wins; subsequent collisions are logged with a warning
/// naming both raw server names so the user can rename one side. Pure
/// function over the tool list — no transport side effects.
pub fn dedupe_tools(tools: Vec<Arc<dyn Tool>>) -> Vec<Arc<dyn Tool>> {
    let mut seen: HashMap<String, (String, Arc<dyn Tool>)> = HashMap::new();
    let mut out: Vec<Arc<dyn Tool>> = Vec::with_capacity(tools.len());
    for tool in tools {
        let normalized = normalize_tool_name(tool.name());
        let raw_server = raw_server_name(tool.name()).to_string();
        match seen.get(&normalized) {
            Some((prev_server, _)) => {
                tracing::warn!(
                    full_name = %tool.name(),
                    losing_server = %raw_server,
                    winning_server = %prev_server,
                    tool = %raw_tool_name(tool.name()),
                    "MCP tool name collision after namespace normalization; keeping first registration"
                );
            }
            None => {
                seen.insert(normalized, (raw_server, tool.clone()));
                out.push(tool);
            }
        }
    }
    out
}

/// Apply the SAME normalization `McpToolAdapter::new` uses on the server
/// segment (spaces → underscores). Centralizing here means the dedupe key
/// matches the final registered name byte-for-byte, so the collision warning
/// always points at the real cause.
fn normalize_tool_name(full_name: &str) -> String {
    full_name.replace(' ', "_")
}

/// Pull the raw (pre-normalization) server segment out of an
/// `mcp__<server>__<tool>` name. Used only for diagnostics — the key for
/// dedup is the normalized form. Returns the segment unchanged (with spaces
/// if any); consumers should not re-normalize.
fn raw_server_name(full_name: &str) -> &str {
    let stripped = full_name.strip_prefix("mcp__").unwrap_or(full_name);
    let end = stripped.rfind("__").unwrap_or(stripped.len());
    &stripped[..end]
}

/// Tool name segment after the last `__` separator.
fn raw_tool_name(full_name: &str) -> &str {
    let stripped = full_name.strip_prefix("mcp__").unwrap_or(full_name);
    let start = stripped.rfind("__").map(|i| i + 2).unwrap_or(0);
    &stripped[start..]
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
        inherit_parent_env: plugin.inherit_parent_env,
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
            inherit_parent_env: false,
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
                inherit_parent_env: false,
            }],
            plugins: vec![plugin("plugin", "plugin-server")],
            ..Default::default()
        };

        let servers = configured_servers(&config);

        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].name, "native");
        assert_eq!(servers[1].name, "plugin");
    }

    /// Minimal `Tool` stub: returns whatever name/description/schema is set
    /// in the constructor. Used to exercise `dedupe_tools` without wiring
    /// up real MCP transports.
    struct FakeTool {
        full_name: String,
    }
    #[async_trait::async_trait]
    impl Tool for FakeTool {
        fn name(&self) -> &str {
            &self.full_name
        }
        fn description(&self) -> &str {
            ""
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(
            &self,
            _args: serde_json::Value,
        ) -> dtcloud_code_core::error::Result<String> {
            Ok(String::new())
        }
    }

    fn fake(full_name: &str) -> Arc<dyn Tool> {
        Arc::new(FakeTool {
            full_name: full_name.to_string(),
        })
    }

    #[test]
    fn plugin_dedupes_underscore_normalization() {
        // Regression: `McpToolAdapter` replaces spaces with underscores when
        // building `mcp__<server>__<tool>`, but the dedupe was running on the
        // raw server name. Two servers `"foo bar"` and `"foo_bar"` both
        // advertise `mcp__foo_bar__echo`, and the second registration would
        // silently overwrite the first inside `Registry::register`. The fix
        // applies the same normalization BEFORE deduping, so only one wins
        // and the user gets a warning identifying both source sections.
        let tools = vec![
            fake("mcp__foo bar__echo"),
            fake("mcp__foo_bar__echo"),
            fake("mcp__foo_bar__other"),
        ];

        let deduped = dedupe_tools(tools);

        let names: Vec<&str> = deduped.iter().map(|t| t.name()).collect();
        assert_eq!(
            names,
            vec!["mcp__foo bar__echo", "mcp__foo_bar__other"],
            "first collision wins; non-colliding entries survive"
        );
    }

    #[test]
    fn normalize_matches_adapter_namespace() {
        // Lockstep with `McpToolAdapter::new`: dedupe key is the same bytes
        // the adapter registers. If these drift apart, the warning will fire
        // on real collisions but the actual overwrite will still happen.
        let raw = "mcp__foo bar__echo";
        assert_eq!(normalize_tool_name(raw), "mcp__foo_bar__echo");
        assert_eq!(raw_server_name(raw), "foo bar");
        assert_eq!(raw_tool_name(raw), "echo");
    }

    #[tokio::test]
    async fn plugin_connect_in_parallel() {
        // Three synthetic servers with `call_timeout_seconds` set so the
        // stdio launches fail quickly with a clear "no such command" error
        // (we never want a real subprocess to actually run). The point of
        // the test is the wall-clock cost: serial connect would be
        // 3 × timeout; parallel connect is ~ timeout + slack.
        let make_server = |name: &str| McpServerEntry {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command: format!("definitely-not-a-real-binary-{name}"),
            args: Vec::new(),
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            call_timeout_seconds: Some(1),
            inherit_parent_env: false,
        };
        let servers: Vec<McpServerEntry> = (0..3).map(|i| make_server(&format!("s{i}"))).collect();

        let start = std::time::Instant::now();
        let connected = connect_inner(servers).await;
        let elapsed = start.elapsed();

        // Every connect attempt must fail (bad binary), so the resulting
        // tool/client lists are empty.
        assert!(connected.tools.is_empty());
        assert!(connected.clients.is_empty());
        // Serial worst case = 3 × 1s ≈ 3s. Parallel ≈ 1s + slack. The exact
        // bound is loose on purpose: spawn + IO scheduling varies, but the
        // failure mode we're guarding against is *serial* hang which would
        // blow well past this.
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "connect took {elapsed:?}, expected ~1s (parallel)"
        );
    }
}
