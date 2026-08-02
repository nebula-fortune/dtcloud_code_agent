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
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 能力漏斗候选能力卡（阶段 20）。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
}

impl AgentFactory for WecomAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: self.max_steps,
            system_prompt: "你是一个企业微信助手。用中文简洁回复用户的问题。".to_string(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            quota: self.config.quota.clone(),
            guardian: self.config.guardian.clone(),
        };
        let agent = dtcloud_code_core::agent::Agent::new(
            Arc::clone(&self.provider),
            Arc::clone(&self.registry),
            agent_config,
        )
        .with_quota_log(Arc::clone(&self.quota_log))
        .with_routing(self.config.routing.clone())
        // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
        .with_capability_candidates(self.capability_candidates.clone())
        .with_capabilities(self.config.capabilities.clone());
        let agent = if let Some(log) = &self.capability_log {
            agent.with_capability_log(Arc::clone(log))
        } else {
            agent
        };
        Ok(agent)
    }
}

struct WecomAppState {
    manager: Arc<SessionManager>,
    webhook_url: String,
    /// 回调共享 token（`WECOM_CALLBACK_TOKEN`）。Some 时要求每个请求带
    /// `?token=<相同值>`，否则 401——企微群机器人没有官方回调验签机制，
    /// 该端点默认绑 0.0.0.0，无 token 等于对全网开放 agent 执行入口。
    callback_token: Option<String>,
}

/// 校验回调 token：配置了 `expected` 时 `presented` 必须与之精确相等；
/// 未配置时放行（fail-open，启动时已打印警告）。
fn callback_token_matches(expected: Option<&str>, presented: Option<&str>) -> bool {
    match expected {
        Some(expected) => presented == Some(expected),
        None => true,
    }
}

/// Public entry point called from main.rs.
pub async fn wecom(
    addr_str: &str,
    webhook_url_override: Option<String>,
    model_override: Option<&str>,
    max_steps_override: Option<u32>,
    auto_mode: bool,
) -> anyhow::Result<()> {
    let webhook_url =
        match webhook_url_override.or_else(|| std::env::var("WECOM_WEBHOOK_URL").ok()) {
            Some(url) if !url.is_empty() => url,
            _ => anyhow::bail!(
                "缺少企业微信 Webhook URL。请设置 WECOM_WEBHOOK_URL 环境变量或通过 --webhook-url 指定。"
            ),
        };

    let callback_token = std::env::var("WECOM_CALLBACK_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    if callback_token.is_none() {
        eprintln!(
            "\x1b[33m警告: 未设置 WECOM_CALLBACK_TOKEN，webhook 将不校验请求来源，\
             任何可达该端口的主机都能伪造消息驱动 agent。建议设置一个随机 token，\
             并让消息中转方在回调 URL 上携带 ?token=<相同值>。\x1b[0m"
        );
    }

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
        context_window: config.agent.context_window,
        auto_mode,
        quota_log: setup.quota_log.clone(),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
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
        if !callback_token_matches(state.callback_token.as_deref(), q.token.as_deref()) {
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
        if !callback_token_matches(state.callback_token.as_deref(), q.token.as_deref()) {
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
        // 未配置 token：放行（fail-open，启动时已警告）。
        assert!(callback_token_matches(None, None));
        assert!(callback_token_matches(None, Some("anything")));
        // 已配置：必须精确匹配。
        assert!(callback_token_matches(Some("tok"), Some("tok")));
        assert!(!callback_token_matches(Some("tok"), Some("other")));
        assert!(!callback_token_matches(Some("tok"), None));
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
