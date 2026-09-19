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
    /// 每个工具的来源 server 名（与 `tools` 等长同位）——构造 MCP 按需
    /// 披露目录条目用（目录分组展示与引导错误都要原始 server 名）。
    tool_servers: Vec<String>,
}

impl ConnectedTools {
    fn new() -> Self {
        Self {
            tools: Vec::new(),
            clients: Vec::new(),
            tool_servers: Vec::new(),
        }
    }

    /// 把工具移出为按需披露目录（`tools` 清空；stdio 子进程等连接资源
    /// 由目录条目持有的 adapter → `Arc<McpClient>` 继续保活）。
    /// 工具表为空时返回 None——调用方据此保持全量注册路径不动。
    pub fn take_disclosure(
        &mut self,
    ) -> Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>> {
        if self.tools.is_empty() {
            return None;
        }
        let tools = std::mem::take(&mut self.tools);
        let servers = std::mem::take(&mut self.tool_servers);
        Some(dtcloud_code_core::mcp_disclosure::McpDisclosure::new(
            tools
                .into_iter()
                .zip(servers)
                .map(|(tool, server)| {
                    dtcloud_code_core::mcp_disclosure::McpToolEntry::new(&server, tool)
                })
                .collect(),
        ))
    }
}

/// `[mcp]` 按需披露决策：auto（默认）仅在 MCP 工具总数超过
/// `disclosure_threshold` 时折叠；always 有工具就折叠；off/非法取值保持
/// 旧的全量注册行为（性能开关，回落不报错）。
pub fn should_disclose(config: &Config, mcp_tool_count: usize) -> bool {
    match config.mcp.on_demand_mode() {
        "always" => mcp_tool_count > 0,
        "off" => false,
        _ => mcp_tool_count > config.mcp.disclosure_threshold,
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
                let server_name = client.name().to_string();
                connected
                    .tool_servers
                    .extend(std::iter::repeat_n(server_name.clone(), tools.len()));
                connected.clients.push(client);
                connected.tools.extend(tools);
            }
            Err(error) => {
                tracing::warn!(%error, "MCP server failed to connect");
                eprintln!("[mcp] skipping: {error}");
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
    // Dedupe 走 (server, tool) 配对，保证 tool_servers 与 tools 同位——
    // 按需披露目录条目需要原始 server 名。
    let paired = dedupe_pairs(
        connected
            .tool_servers
            .drain(..)
            .zip(connected.tools.drain(..)),
    );
    for (server, tool) in paired {
        connected.tool_servers.push(server);
        connected.tools.push(tool);
    }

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

/// `dedupe` 的配对版：`(原始 server 名, 工具)` 流按归一化后的完整名
/// 去重，首个保留。connect 内部用它，保证 tool_servers 与 tools 同位过滤。
/// 冲突时 warning 同时点名两侧原始 server 名（归一化后名字相同，必须靠
/// 原始名区分），方便用户改名。
fn dedupe_pairs<I>(pairs: I) -> Vec<(String, Arc<dyn Tool>)>
where
    I: IntoIterator<Item = (String, Arc<dyn Tool>)>,
{
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut out: Vec<(String, Arc<dyn Tool>)> = Vec::new();
    for (raw_server, tool) in pairs {
        let normalized = normalize_tool_name(tool.name());
        match seen.get(&normalized) {
            Some(prev_server) => {
                tracing::warn!(
                    full_name = %tool.name(),
                    losing_server = %raw_server,
                    winning_server = %prev_server,
                    tool = %raw_tool_name(tool.name()),
                    "MCP tool name collision after namespace normalization; keeping first registration"
                );
            }
            None => {
                seen.insert(normalized, raw_server.clone());
                out.push((raw_server, tool));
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
        // (server 名用伪值——connect_inner 的真实来源是 client.name()，
        // 这里只测归一化键。)
        let pairs = vec![
            ("foo bar".to_string(), fake("mcp__foo bar__echo")),
            ("foo_bar".to_string(), fake("mcp__foo_bar__echo")),
            ("foo_bar".to_string(), fake("mcp__foo_bar__other")),
        ];

        let deduped = dedupe_pairs(pairs);

        let names: Vec<&str> = deduped.iter().map(|(_, t)| t.name()).collect();
        assert_eq!(
            names,
            vec!["mcp__foo bar__echo", "mcp__foo_bar__other"],
            "first collision wins; non-colliding entries survive"
        );
        // server 同位保留（take_disclosure 目录分组的原始名来源）
        assert_eq!(deduped[0].0, "foo bar");
        assert_eq!(deduped[1].0, "foo_bar");
    }

    // ── MCP 按需披露决策与目录构造 ──

    #[test]
    fn should_disclose_respects_mode_and_threshold() {
        let mut config = Config::default();
        config.mcp.on_demand = "auto".to_string();
        config.mcp.disclosure_threshold = 15;
        assert!(!should_disclose(&config, 0), "no tools, nothing to fold");
        assert!(!should_disclose(&config, 15), "at threshold stays inline");
        assert!(should_disclose(&config, 16), "over threshold folds");

        config.mcp.on_demand = "always".to_string();
        assert!(should_disclose(&config, 1));
        assert!(!should_disclose(&config, 0), "always still needs a tool");

        config.mcp.on_demand = "off".to_string();
        assert!(!should_disclose(&config, 100));

        // 非法取值回落 auto 语义
        config.mcp.on_demand = "bogus".to_string();
        assert!(!should_disclose(&config, 3));
        assert!(should_disclose(&config, 16));
    }

    #[test]
    fn take_disclosure_pairs_tools_with_servers() {
        use dtcloud_code_core::mcp_disclosure::McpLookup;

        let mut connected = ConnectedTools::new();
        connected.tools.push(fake("mcp__foo__echo"));
        connected.tools.push(fake("mcp__bar__ping"));
        connected.tool_servers.push("foo".to_string());
        connected.tool_servers.push("bar".to_string());

        let disclosure = connected
            .take_disclosure()
            .expect("non-empty tool list must yield a catalog");
        assert_eq!(disclosure.len(), 2);
        assert!(connected.tools.is_empty(), "tools drained into the catalog");

        disclosure.enable(&["mcp__foo__echo".to_string()]);
        assert!(matches!(
            disclosure.lookup("mcp__foo__echo"),
            Some(McpLookup::Enabled(_))
        ));
        // 未启用条目回落 Undisclosed 而不是 None
        assert!(matches!(
            disclosure.lookup("mcp__bar__ping"),
            Some(McpLookup::Undisclosed(_))
        ));
    }

    #[test]
    fn take_disclosure_empty_returns_none() {
        let mut connected = ConnectedTools::new();
        assert!(connected.take_disclosure().is_none());
    }

    #[test]
    fn normalize_matches_adapter_namespace() {
        // Lockstep with `McpToolAdapter::new`: dedupe key is the same bytes
        // the adapter registers. If these drift apart, the warning will fire
        // on real collisions but the actual overwrite will still happen.
        let raw = "mcp__foo bar__echo";
        assert_eq!(normalize_tool_name(raw), "mcp__foo_bar__echo");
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
