use dtcloud_code_config::{Config, McpServerEntry, PluginEntry};
use dtcloud_code_core::tool::Tool;
use dtcloud_code_plugin::client::McpClient;
use dtcloud_code_plugin::tool_adapter::McpToolAdapter;
use dtcloud_code_plugin::transport::http::{HttpConfig, HttpTransport};
use dtcloud_code_plugin::transport::stdio::{StdioConfig, StdioTransport};
use dtcloud_code_plugin::transport::Transport;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

/// Default stdio MCP per-call timeout when none is configured.
const DEFAULT_STDIO_CALL_TIMEOUT_SECS: u64 = 30;

/// Bound for concurrent MCP server connection at startup. Higher than 1 so a
/// slow server doesn't block the rest; lower than `usize::MAX` so a burst of
/// dead servers doesn't blow up file descriptors or socket pool size.
const MCP_STARTUP_CONCURRENCY: usize = 4;

/// 默认启动 deadline（秒）。到期后 auto/always 模式的慢 server 转后台
/// 连接（工具迟到挂进披露目录），off 模式跳过并告警。此前无整体上限：
/// 挂死的 server 每个最多拖满一次 per-RPC call_timeout（默认 30s）。
const DEFAULT_STARTUP_TIMEOUT_SECS: u64 = 10;

/// 单个 server 的连接结果（带 server 名——迟到结果靠它写日志/挂目录）。
type ServerResult = (String, Result<(Arc<McpClient>, Vec<Arc<dyn Tool>>), String>);

/// 启动 deadline 到期后仍在后台连接的 server 集合。`drain_into` 把晚到
/// 的结果挂进按需披露目录（auto/always 模式）；off 模式调用方直接丢弃。
#[derive(Default)]
pub struct PendingConnections {
    /// 仍在连接的 server 名（deadline 时刻快照，仅用于日志展示）。
    pub names: Vec<String>,
    rx: Option<mpsc::Receiver<ServerResult>>,
}

impl PendingConnections {
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// 后台等全部迟到结果并挂载进目录（deadline 已过，不再限时）。
    /// 成功的 server 工具条目按名字去重后追加;失败的仅告警——迟到的
    /// server 不阻塞任何 turn,它只是多了几秒才出现在目录里。
    ///
    /// 返回本轮成功挂载的全部条目（含披露目录按去重跳过的部分）——
    /// 调用方可继续喂给二级编排面（codemode 的 include_mcp 桥）。
    pub async fn drain_into(
        &mut self,
        disclosure: &dtcloud_code_core::mcp_disclosure::McpDisclosure,
    ) -> Vec<dtcloud_code_core::mcp_disclosure::McpToolEntry> {
        let mut attached_all = Vec::new();
        let Some(rx) = self.rx.as_mut() else {
            return attached_all;
        };
        while let Some((server, result)) = rx.recv().await {
            match result {
                Ok((_client, tools)) => {
                    let entries: Vec<_> = tools
                        .into_iter()
                        .map(|tool| {
                            dtcloud_code_core::mcp_disclosure::McpToolEntry::new(&server, tool)
                        })
                        .collect();
                    let attached = disclosure.attach(entries.clone());
                    attached_all.extend(entries);
                    eprintln!(
                        "[mcp] {server}: connected in background, {attached} tools attached to the mcp_tools catalog"
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, server = %server, "late MCP server connect failed");
                    eprintln!("[mcp] late connect failed ({server}): {error}");
                }
            }
        }
        self.names.clear();
        attached_all
    }
}

pub struct ConnectedTools {
    pub tools: Vec<Arc<dyn Tool>>,
    clients: Vec<Arc<McpClient>>,
    /// 每个工具的来源 server 名（与 `tools` 等长同位）——构造 MCP 按需
    /// 披露目录条目用（目录分组展示与引导错误都要原始 server 名）。
    tool_servers: Vec<String>,
    /// deadline 到期仍未连完的 server（后台继续,见 `PendingConnections`）。
    pub pending: PendingConnections,
}

impl ConnectedTools {
    fn new() -> Self {
        Self {
            tools: Vec::new(),
            clients: Vec::new(),
            tool_servers: Vec::new(),
            pending: PendingConnections::default(),
        }
    }

    /// 强制构造披露目录（允许为空）——「仍有 server 在后台连接」场景：
    /// 首个 turn 立即拿到 `mcp_tools` 入口,目录由迟到挂载填充。
    pub fn take_disclosure_forced(
        &mut self,
    ) -> Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure> {
        self.take_disclosure()
            .unwrap_or_else(|| dtcloud_code_core::mcp_disclosure::McpDisclosure::new(Vec::new()))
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
    // 0 视为默认值（与「非法取值回落」惯例一致——纯性能开关不报错）。
    let secs = match config.mcp.startup_timeout_seconds {
        0 => DEFAULT_STARTUP_TIMEOUT_SECS,
        n => n,
    };
    // MCP 信任门控（Batch 6.3）：不受信工作区且项目层贡献过条目时，启用
    // 列表回落用户文件层；一次性提示由 trust::gate_project_mcp_servers
    // 内部触发（与 hooks 过滤点共用，进程内至多一行）。所有走
    // `connect` 的调用方（provider_setup 装配面）自动获得门控。
    let servers = gated_servers(config).await;
    connect_inner(servers, Duration::from_secs(secs)).await
}

/// MCP 信任门控装配（Batch 6.3）：mcp_servers 过 [`trust::gate_project_mcp_servers`]，
/// plugins 段不在门控范围（gate 语义只覆盖 mcp_servers）。cwd 不可读时无
/// 可判定的项目层，沿用旧行为（对齐 hooks 过滤点的降级语义）；用户层
/// 读取失败同样跳过门控——门控是安全增强，不让它的基础设施故障拖死启动。
async fn gated_servers(config: &Config) -> Vec<McpServerEntry> {
    let Ok(cwd) = std::env::current_dir() else {
        return configured_servers(config);
    };
    // 异步路径不直接做阻塞文件 I/O：用户层读放 spawn_blocking。
    let user_layer =
        match tokio::task::spawn_blocking(dtcloud_code_config::loader::load_user_layer).await {
            Ok(layer) => layer,
            Err(error) => {
                tracing::warn!(%error, "MCP 信任门控读取用户层失败；本次跳过门控");
                return configured_servers(config);
            }
        };
    // 信任判定（路径 + 内容指纹）在阻塞线程外做纯计算，闸门本身是纯函数。
    let status = dtcloud_code_config::trust::trust_status_with(
        &cwd,
        &dtcloud_code_config::trust::trusted_paths(),
    );
    match dtcloud_code_config::trust::gate_project_mcp_servers(
        status,
        &config.mcp_servers,
        &user_layer.mcp_servers,
    ) {
        Some(fallback) => {
            let mut servers = fallback;
            servers.extend(config.plugins.iter().map(plugin_server));
            servers
        }
        None => configured_servers(config),
    }
}

/// Internal entry point that takes the already-merged server list. Tests use
/// this directly to bypass the `Config` dependency. `startup_timeout` 是整体
/// deadline：到期仍未连完的 server 移入 `pending`（后台继续连接,由调用方
/// 决定挂载或丢弃），首个 turn 不再被慢 server 拖住。
pub async fn connect_inner(
    servers: Vec<McpServerEntry>,
    startup_timeout: Duration,
) -> ConnectedTools {
    let mut seen_servers = HashSet::new();
    let semaphore = Arc::new(Semaphore::new(MCP_STARTUP_CONCURRENCY));

    // Connect all servers concurrently with a bounded semaphore. Serial
    // connection meant a single slow / dead server at startup blocked
    // every other one — operators with N MCP servers waited N × startup
    // even when only one was broken. With concurrency, startup time is
    // O(max(server_time)) not O(sum(server_time)).
    //
    // 每个 server 起独立 task + mpsc 回传（而非 join_all）：deadline 到期
    // 时 join_all 会连带丢弃未完成的连接 future（stdio 子进程被 drop），
    // 通道方案让慢 server 在后台继续连、结果迟到可用。
    let (tx, mut rx) = mpsc::channel::<ServerResult>(MCP_STARTUP_CONCURRENCY);
    let mut spawned: Vec<String> = Vec::new();
    for server in servers
        .into_iter()
        .filter(|server| seen_servers.insert(server.name.clone()))
    {
        let sem = semaphore.clone();
        let tx = tx.clone();
        let name = server.name.clone();
        spawned.push(name.clone());
        tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.expect("semaphore closed");
            let result = connect_server(&server).await;
            let _ = tx.send((name, result)).await;
        });
    }
    drop(tx);

    let deadline = tokio::time::Instant::now() + startup_timeout;
    let mut connected = ConnectedTools::new();
    let mut resolved: HashSet<String> = HashSet::new();
    while resolved.len() < spawned.len() {
        let Ok(Some((server, result))) = tokio::time::timeout_at(deadline, rx.recv()).await else {
            break; // 整体 deadline 到期,余下 server 转后台
        };
        resolved.insert(server.clone());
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
    if resolved.len() < spawned.len() {
        connected.pending = PendingConnections {
            names: spawned
                .iter()
                .filter(|n| !resolved.contains(*n))
                .cloned()
                .collect(),
            rx: Some(rx),
        };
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
                // MCP OAuth（Batch 6.1）已接线：磁盘命中该 server 的 OAuth
                // 凭据则挂 CredentialTokenSource（过期自动刷新并回写），
                // 未登录保持匿名/静态头；transport 侧 401→刷新一次的重试
                // 随凭据源生效。登录入口：`dtcode mcp login <server>`。
                token_source: super::mcp_token_source::credential_token_source(&server.name).await,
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
        oauth_client_id: None,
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
                oauth_client_id: None,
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

    /// 整体 deadline 语义:deadline 内连不上的 server 转入 `pending`
    /// （后台继续）,快失败者照常报错,connect 本身在 deadline 附近返回——
    /// 首个 turn 不被慢 server 拖住。「慢 server」用真实子进程模拟:进程
    /// 起得来但永远不说 MCP 协议,initialize 挂到 per-RPC call_timeout。
    #[tokio::test]
    async fn connect_deadline_moves_slow_server_to_pending() {
        // Windows: ping 的周期输出会污染 stdout 让 initialize 提前失败,
        // 用 cmd 重定向到 nul 保持静默挂起;Unix: sleep 天然静默。
        #[cfg(windows)]
        let hang_command = "cmd";
        #[cfg(windows)]
        let hang_args: Vec<String> = vec!["/c".into(), "ping -n 5 127.0.0.1 > nul".into()];
        #[cfg(not(windows))]
        let hang_command = "sleep";
        #[cfg(not(windows))]
        let hang_args: Vec<String> = vec!["5".into()];

        let make_server = |name: &str, command: String, args: Vec<String>| McpServerEntry {
            name: name.to_string(),
            transport: "stdio".to_string(),
            command,
            args,
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            // 慢 server 的 initialize 会在 3s 超时——晚于 1s 的整体 deadline,
            // 于是转 pending;drain 阶段收到该失败结果并清空 pending。
            call_timeout_seconds: Some(3),
            inherit_parent_env: false,
            oauth_client_id: None,
        };
        let servers = vec![
            make_server("dead", "definitely-not-a-real-binary".into(), Vec::new()),
            make_server("slow", hang_command.into(), hang_args),
        ];

        let start = std::time::Instant::now();
        let mut connected = connect_inner(servers, Duration::from_secs(1)).await;
        let elapsed = start.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "connect must return near the 1s deadline, took {elapsed:?}"
        );
        assert!(connected.tools.is_empty());
        assert_eq!(
            connected.pending.names,
            vec!["slow".to_string()],
            "only the hung server is pending; the dead one failed fast"
        );

        // 后台排空:slow server 的 initialize 在 ~3s 超时失败,pending 清空。
        let disclosure = connected.take_disclosure_forced();
        let _ = connected.pending.drain_into(&disclosure).await;
        assert!(
            connected.pending.is_empty(),
            "drain must consume all late results"
        );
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
            oauth_client_id: None,
        };
        let servers: Vec<McpServerEntry> = (0..3).map(|i| make_server(&format!("s{i}"))).collect();

        let start = std::time::Instant::now();
        let connected = connect_inner(servers, Duration::from_secs(5)).await;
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
