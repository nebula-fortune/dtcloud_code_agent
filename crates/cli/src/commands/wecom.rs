//! 企业微信（WeCom）Bot 命令: 启动 webhook 服务器，接收企业微信群机器人消息，
//! 转发给 Agent 处理，并通过企业微信 webhook URL 回复。
//!
//! 对标 feishu.rs 架构——复用相同的 SessionManager + AgentFactory 模式。

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use std::net::SocketAddr;
use std::sync::Arc;

pub struct WecomAgentFactory {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
    /// --yolo：跳过权限 gate（与 feishu/serve 入口语义一致）。
    pub yolo: bool,
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 能力漏斗候选能力卡（阶段 20）。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
    /// MCP 按需披露目录（[mcp].on_demand 折叠生效时 Some）。
    pub mcp_disclosure: Option<Arc<dtcloud_code_core::mcp_disclosure::McpDisclosure>>,
    pub codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
}

impl AgentFactory for WecomAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            bg_concurrency: self.config.agent.bg_concurrency,
            allow_nested_bg: self.config.agent.allow_nested_bg,
            max_steps: self.max_steps,
            system_prompt: "你是一个企业微信助手。用中文简洁回复用户的问题。".to_string(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            cache_warming: self.config.agent.cache_warming,
            quota: self.config.quota.clone(),
            guardian: self.config.guardian.clone(),
            verify: self.config.verify.clone(),
        };
        // 与 feishu/serve 入口一致：权限 gate（非交互，ask 一律拒绝）
        // + 文件沙箱 + 网络沙箱 + subagent 能力 + webhooks 通知。
        // 统一装配入口保证这些必然挂载。
        let agent = super::assemble_agent(
            Arc::clone(&self.provider),
            Arc::clone(&self.registry),
            agent_config,
            super::AgentAssembly {
                yolo: self.yolo,
                subagent_capability: true,
                webhooks: true,
                quota_log: Some(Arc::clone(&self.quota_log)),
                routing: true,
                // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
                capability_candidates: self.capability_candidates.clone(),
                capability_log: self.capability_log.clone(),
                mcp_disclosure: self.mcp_disclosure.clone(),
                codemode: self.codemode.clone(),
                capabilities: true,
                ..super::AgentAssembly::new(&self.config)
            },
        );
        Ok(agent)
    }
}

struct WecomAppState {
    manager: Arc<SessionManager>,
    webhook_url: String,
    /// 回调共享 token（`WECOM_CALLBACK_TOKEN`）。每个请求必须带
    /// `?token=<相同值>`，否则 401——企微群机器人没有官方回调验签机制，
    /// 该端点默认绑 0.0.0.0，无 token 等于对全网开放 agent 执行入口。
    /// 启动时未配置 token 会直接拒绝启动（fail-closed），因此这里必然非空。
    callback_token: String,
}

/// 校验回调 token：配置了 `expected` 时 `presented` 必须与之精确相等；
/// 未配置时拒绝（fail-closed——启动路径已保证 token 必然配置，运行期出现
/// None 属于异常状态，宁可全部拒绝也不放行）。
fn callback_token_matches(expected: Option<&str>, presented: Option<&str>) -> bool {
    match expected {
        Some(expected) => presented == Some(expected),
        None => false,
    }
}

/// Public entry point called from main.rs.
pub async fn wecom(
    addr_str: &str,
    webhook_url_override: Option<String>,
    model_override: Option<&str>,
    max_steps_override: Option<u32>,
    auto_mode: bool,
    yolo: bool,
) -> anyhow::Result<()> {
    let webhook_url =
        match webhook_url_override.or_else(|| std::env::var("WECOM_WEBHOOK_URL").ok()) {
            Some(url) if !url.is_empty() => url,
            _ => anyhow::bail!(
                "缺少企业微信 Webhook URL。请设置 WECOM_WEBHOOK_URL 环境变量或通过 --webhook-url 指定。"
            ),
        };

    // fail-closed：未配置 token 直接拒绝启动。端点默认绑 0.0.0.0 且企微群
    // 机器人没有官方回调验签机制，无 token 等于把 agent 执行入口对全网开放，
    // 仅打印警告放行（此前的行为）不可接受。
    let callback_token = match std::env::var("WECOM_CALLBACK_TOKEN")
        .ok()
        .filter(|s| !s.is_empty())
    {
        Some(token) => token,
        None => anyhow::bail!(
            "缺少 WECOM_CALLBACK_TOKEN。该端点默认监听 0.0.0.0，未配置回调 token 会\
             把 agent 执行入口暴露给任何可达主机，因此拒绝启动。请设置一个随机 token，\
             并让消息中转方在回调 URL 上携带 ?token=<相同值>。"
        ),
    };

    let addr: SocketAddr = addr_str.parse()?;
    let config = crate::commands::ensure_providers_or_guide(model_override)?;
    let setup = crate::commands::setup_provider_and_registry(&config, None).await?;
    let config = Arc::new(config);

    let factory = WecomAgentFactory {
        provider: setup.provider.clone(),
        registry: setup.registry.clone(),
        config: Arc::clone(&config),
        max_steps: max_steps_override.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: setup.effective_context_window,
        auto_mode,
        yolo,
        quota_log: setup.quota_log.clone(),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
        mcp_disclosure: setup.mcp_disclosure.clone(),
        codemode: setup.codemode.clone(),
    };

    let factory = Arc::new(factory);
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 64));
    let state = Arc::new(WecomAppState {
        manager,
        webhook_url,
        callback_token,
    });

    run_server(addr, state).await
}

async fn run_server(addr: SocketAddr, state: Arc<WecomAppState>) -> anyhow::Result<()> {
    use axum::{
        extract::{Query, State},
        http::StatusCode,
        routing::get,
        Json, Router,
    };
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct WecomQuery {
        echostr: Option<String>,
        token: Option<String>,
    }

    #[derive(Deserialize)]
    struct WecomBody {
        text: Option<WecomText>,
        #[serde(rename = "chatid")]
        chat_id: Option<String>,
    }

    #[derive(Deserialize)]
    struct WecomText {
        content: Option<String>,
    }

    let verify = |State(state): State<Arc<WecomAppState>>, Query(q): Query<WecomQuery>| async move {
        if !callback_token_matches(Some(&state.callback_token), q.token.as_deref()) {
            return (StatusCode::UNAUTHORIZED, "token mismatch".to_string());
        }
        match q.echostr {
            Some(echo) => (StatusCode::OK, echo),
            None => (StatusCode::BAD_REQUEST, "missing echostr".to_string()),
        }
    };

    let handler = |State(state): State<Arc<WecomAppState>>,
                   Query(q): Query<WecomQuery>,
                   Json(body): Json<WecomBody>| async move {
        if !callback_token_matches(Some(&state.callback_token), q.token.as_deref()) {
            tracing::warn!("wecom request rejected: callback token mismatch");
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"errcode": 401, "errmsg": "token mismatch"})),
            );
        }
        let text = body
            .text
            .as_ref()
            .and_then(|t| t.content.as_deref())
            .unwrap_or("")
            .trim()
            .to_string();
        let chat_id = body
            .chat_id
            .as_deref()
            .unwrap_or("wecom-default")
            .to_string();

        if text.is_empty() {
            return (StatusCode::OK, Json(serde_json::json!({"errcode": 0})));
        }

        // Ack-first（对齐 feishu.rs 的修复）：立即 200，agent 执行 + 回复放
        // 后台任务。此前 handler 内联 await agent.run——一次 turn 可达数十秒，
        // 中转方/企微超时重推会导致同一消息被重复执行。session 级串行由
        // SessionManager 的同会话锁保证，重推消息只会排队而非并发跑两遍。
        tokio::spawn(async move {
            let agent_arc = match state.manager.get_or_create(&chat_id).await {
                Ok(a) => a,
                Err(e) => {
                    tracing::error!("wecom agent create failed: {e}");
                    return;
                }
            };

            let reply = {
                let mut agent = agent_arc.lock().await;
                match agent.run(&text).await {
                    Ok(()) => agent
                        .session()
                        .messages()
                        .iter()
                        .rev()
                        .find(|m| m.role == dtcloud_code_core::message::Role::Assistant)
                        .map(|m| m.content.clone())
                        .unwrap_or_default(),
                    Err(e) => format!("处理失败: {e}"),
                }
            };

            if let Err(e) = reply_via_wecom(&state.webhook_url, &reply).await {
                tracing::warn!("wecom reply failed: {e}");
            }
        });
        (StatusCode::OK, Json(serde_json::json!({"errcode": 0})))
    };

    let app = Router::new()
        .route("/api/wecom/webhook", get(verify).post(handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    eprintln!("\x1b[1;36m企业微信 Bot 已启动\x1b[0m");
    eprintln!("  监听: \x1b[32mhttp://{addr}\x1b[0m");
    eprintln!("  路由: \x1b[90m/api/wecom/webhook\x1b[0m");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn reply_via_wecom(webhook_url: &str, content: &str) -> anyhow::Result<()> {
    // 关键安全校验：webhook URL 由用户配置或环境变量提供，需防意外指向
    // `file://`/`javascript:` 等危险 scheme。reqwest 默认拒 file:// 但
    // 我们自己留一道显式校验，错误消息更可诊断。
    check_reply_url_scheme(webhook_url)?;
    let truncated = if content.len() > 2000 {
        format!("{}…\n\n[消息过长已截断]", &content[..2000])
    } else {
        content.to_string()
    };
    reqwest::Client::new()
        .post(webhook_url)
        .json(&serde_json::json!({
            "msgtype": "text",
            "text": {"content": truncated}
        }))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await?;
    Ok(())
}

/// 同 feishu.rs 的 `check_reply_url_scheme`：拒绝非 http/https scheme。
fn check_reply_url_scheme(url: &str) -> anyhow::Result<()> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| anyhow::anyhow!("webhook URL 解析失败: {e}（url={url}）"))?;
    match parsed.scheme() {
        "http" | "https" => Ok(()),
        other => Err(anyhow::anyhow!(
            "webhook URL scheme 拒绝：{other}（仅允许 http/https，url={url}）"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::callback_token_matches;

    #[test]
    fn callback_token_matches_rules() {
        // 未配置 token：拒绝（fail-closed；启动路径已保证不会走到这里）。
        assert!(!callback_token_matches(None, None));
        assert!(!callback_token_matches(None, Some("anything")));
        // 已配置：必须精确匹配。
        assert!(callback_token_matches(Some("tok"), Some("tok")));
        assert!(!callback_token_matches(Some("tok"), Some("other")));
        assert!(!callback_token_matches(Some("tok"), None));
    }
}

#[cfg(test)]
mod assembly_tests {
    use super::WecomAgentFactory;
    use dtcloud_code_core::provider::MockProvider;
    use dtcloud_code_core::session_manager::AgentFactory;
    use std::sync::Arc;

    fn test_factory(yolo: bool) -> WecomAgentFactory {
        let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
            Arc::new(MockProvider::new("mock", "mock-model"));
        WecomAgentFactory {
            provider,
            registry: Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: Arc::new(dtcloud_code_config::Config::default()),
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            yolo,
            quota_log: Arc::new(dtcloud_code_core::quota_log::UsageLog::open(
                std::env::temp_dir().join("dtcloud-wecom-test-usage.jsonl"),
            )),
            capability_candidates: Vec::new(),
            capability_log: None,
            mcp_disclosure: None,
            codemode: None,
        }
    }

    /// 回归：wecom 入口构造的 agent 必须带权限 gate + 文件沙箱 + 网络沙箱。
    /// 此前 build() 漏装三件套，agent 默认 fail-open，webhook 调用方的任意
    /// 写操作/网络出站都不受控。
    #[test]
    fn build_attaches_permission_gate_and_sandboxes() {
        let agent = test_factory(false).build("test-session").unwrap();
        assert!(
            agent.permission_gate_arc().is_some(),
            "wecom agent must carry a permission gate"
        );
        assert!(
            agent.sandbox_arc().is_some(),
            "wecom agent must carry a file sandbox"
        );
        assert!(
            agent.network_sandbox_arc().is_some(),
            "wecom agent must carry a network sandbox"
        );
    }

    /// --yolo 语义与 feishu/serve 一致：跳过权限 gate（沙箱仍在）。
    #[test]
    fn yolo_skips_permission_gate_but_keeps_sandboxes() {
        let agent = test_factory(true).build("test-session").unwrap();
        assert!(agent.permission_gate_arc().is_none());
        assert!(agent.sandbox_arc().is_some());
        assert!(agent.network_sandbox_arc().is_some());
    }
}

#[cfg(test)]
mod reply_url_scheme_tests {
    use super::check_reply_url_scheme;

    #[test]
    fn allows_http_and_https() {
        assert!(check_reply_url_scheme("https://example.com/webhook").is_ok());
        assert!(check_reply_url_scheme("http://127.0.0.1:9899/hook").is_ok());
    }

    #[test]
    fn rejects_dangerous_schemes() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/plain,hi",
            "ftp://internal/x",
            "gopher://x/x",
        ] {
            let err = check_reply_url_scheme(bad).unwrap_err().to_string();
            assert!(
                err.contains("scheme 拒绝") || err.contains("URL 解析失败"),
                "expected scheme rejection for {bad}, got: {err}"
            );
        }
    }

    #[test]
    fn rejects_unparseable_url() {
        let err = check_reply_url_scheme("not a url").unwrap_err().to_string();
        assert!(err.contains("URL 解析失败"), "got: {err}");
    }
}
