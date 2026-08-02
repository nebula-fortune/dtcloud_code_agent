//! Feishu (Lark) command: start a webhook server that forwards incoming
//! messages from a Feishu Bot to the Agent and replies back via the Feishu API.
//!
//! Flow:
//! 1. User sends a message in Feishu → Feishu calls our webhook (POST)
//! 2. We run `Agent::run(message)` and capture the final assistant response
//! 3. We POST the reply to Feishu using `response_url` (from event headers)
//!    or via the messages API using `app_id`/`app_secret`.
//!
//! Setup:
//! - Create a Feishu app at `https://open.feishu.cn/app-dev`
//! - Enable `im:message:send_as_bot` permission (Bot as an app message sender)
//! - Subscribe to event `im.message.receive_v1`
//! - Set request URL to your webhook endpoint (e.g. `https://example.com/api/feishu/webhook`)
//! - Configure App ID and App Secret via env vars or config:
//!   FEISHU_APP_ID=cli_xxx FEISHU_APP_SECRET=xxx dtcode feishu

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use std::net::SocketAddr;
use std::sync::Arc;

// ── Shared state for the Feishu webhook server ───────────────────────────────

/// Feishu app credentials.
#[allow(dead_code)] // 回复路径（WIP，当前仅用 response_url）
#[derive(Debug, Clone)]
pub struct FeishuCreds {
    pub app_id: String,
    pub app_secret: String,
    /// 事件订阅 Verification Token；非空时 webhook 逐事件校验，拒绝伪造请求。
    pub verification_token: String,
}

/// Builds a fully-configured agent per chat_id, replicating today's `feishu()`
/// startup assembly (incl. webhooks, which the serve factory does not carry).
pub struct FeishuAgentFactory {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub system_prompt: String,
    pub yolo: bool,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. The same handle is also passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// 能力漏斗候选能力卡（阶段 20）。
    pub capability_candidates: Vec<(String, dtcloud_code_core::capabilities::ModelCapabilities)>,
    /// 能力数据采集日志（阶段 20）。None = 不采集。
    pub capability_log: Option<Arc<dtcloud_code_core::capability_log::CapabilityLog>>,
}

impl AgentFactory for FeishuAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            quota: self.config.quota.clone(),
            guardian: self.config.guardian.clone(),
        };
        let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
        let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
        let mut agent = dtcloud_code_core::agent::Agent::new(
            self.provider.clone(),
            self.registry.clone(),
            agent_config,
        );
        if let Some(gate) =
            super::build_permission_gate(&self.config, self.yolo, approval_policy, sandbox_mode)
        {
            agent = agent.with_permission_gate_arc(Some(gate));
        }
        agent = agent.with_sandbox(super::build_sandbox(&self.config, sandbox_mode));
        agent =
            agent.with_network_sandbox(super::build_network_sandbox(&self.config, sandbox_mode));
        agent = agent.with_subagent_capability(self.provider.clone(), self.registry.clone());
        agent = agent.with_webhooks(crate::commands::build_webhooks(&self.config));
        // Attach the shared usage log so `Chunk::Usage` is appended on every
        // stream. Bug C1: this used to be missing, so Feishu-side traffic never
        // reached `~/.dtcloud-code/usage.jsonl` and `check_quota` returned
        // zero entries.
        agent = agent.with_quota_log(Arc::clone(&self.quota_log));
        agent = agent.with_routing(self.config.routing.clone());
        // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
        agent = agent.with_capability_candidates(self.capability_candidates.clone());
        if let Some(log) = &self.capability_log {
            agent = agent.with_capability_log(Arc::clone(log));
        }
        agent = agent.with_capabilities(self.config.capabilities.clone());
        Ok(agent)
    }
}

/// Shared state for the Feishu webhook server: a per-chat agent pool.
#[derive(Clone)]
pub struct FeishuAppState {
    pub manager: Arc<SessionManager>,
    pub creds: FeishuCreds,
    pub client: reqwest::Client,
}

// ── Feishu API helpers ────────────────────────────────────────────────────────

const FEISHU_BASE_URL: &str = "https://open.feishu.cn/open-apis";

/// 回复路径的单次尝试超时（飞书 webhook 对端慢时不拖住重试节奏）。
const REPLY_ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// 回复路径的最大尝试次数（1 次首发 + 2 次重试）。
const REPLY_MAX_ATTEMPTS: u32 = 3;

/// 校验回复目标 URL 的 scheme：`response_url` 来自飞书事件头（理论上可信）
/// 但仍可能因中间人/配置错误指向 `file://` / `javascript:` 等危险 scheme，
/// 直接 `client.post` 会被 reqwest 默认拒绝或触发未定义行为。显式校验把
/// 决策留在我们的代码里，给出可诊断的错误。
fn check_reply_url_scheme(url: &str) -> anyhow::Result<()> {
    let parsed = reqwest::Url::parse(url)
        .map_err(|e| anyhow::anyhow!("reply URL 解析失败: {e}（url={url}）"))?;
    match parsed.scheme() {
        "http" | "https" => Ok(()),
        other => Err(anyhow::anyhow!(
            "reply URL scheme 拒绝：{other}（仅允许 http/https，url={url}）"
        )),
    }
}

/// POST JSON with per-attempt timeout + bounded retries (feishu reply path).
///
/// 每次尝试独立计时；传输错误/非 2xx/超时都计入重试，退避 300ms×attempt。
/// `bearer` 用于 messages API 的 tenant_access_token 认证。
async fn post_json_with_retry(
    client: &reqwest::Client,
    url: &str,
    body: &serde_json::Value,
    bearer: Option<&str>,
    attempts: u32,
    attempt_timeout: std::time::Duration,
) -> anyhow::Result<()> {
    check_reply_url_scheme(url)?;
    let mut last_err = String::new();
    for attempt in 1..=attempts.max(1) {
        let mut req = client.post(url).json(body);
        if let Some(token) = bearer {
            req = req.bearer_auth(token);
        }
        match tokio::time::timeout(attempt_timeout, req.send()).await {
            Ok(Ok(resp)) if resp.status().is_success() => return Ok(()),
            Ok(Ok(resp)) => {
                last_err = format!("HTTP {}", resp.status());
            }
            Ok(Err(e)) => {
                last_err = e.to_string();
            }
            Err(_) => {
                last_err = format!("timeout after {}ms", attempt_timeout.as_millis());
            }
        }
        tracing::warn!(url, attempt, error = %last_err, "feishu reply attempt failed");
        if attempt < attempts {
            tokio::time::sleep(std::time::Duration::from_millis(300 * u64::from(attempt))).await;
        }
    }
    anyhow::bail!("reply failed after {attempts} attempt(s): {last_err}")
}

/// Fetch a tenant_access_token using app_id + app_secret.
/// Returns the token string on success.
pub async fn fetch_tenant_token(
    client: &reqwest::Client,
    creds: &FeishuCreds,
) -> anyhow::Result<String> {
    let resp = client
        .post(format!(
            "{}/auth/v3/tenant_access_token/internal",
            FEISHU_BASE_URL
        ))
        .json(&serde_json::json!({
            "app_id": creds.app_id,
            "app_secret": creds.app_secret,
        }))
        .send()
        .await?;

    let body: serde_json::Value = resp.json().await?;
    let code = body.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
    if code != 0 {
        let msg = body
            .get("msg")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown error");
        anyhow::bail!(
            "Feishu tenant_access_token failed: code={}, msg={}",
            code,
            msg
        );
    }
    body.get("tenant_access_token")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow::anyhow!("missing tenant_access_token in response"))
}

/// Reply to a Feishu message using the `response_url` from the event headers.
/// This avoids needing a tenant_access_token and works for all message types.
/// `response_url` is obtained from Feishu event response headers
/// (`X-Feishu-Reply-Url`) or from the event payload.
///
/// 带超时 + 重试（`REPLY_MAX_ATTEMPTS` 次，`REPLY_ATTEMPT_TIMEOUT` 单次超时）。
pub async fn reply_via_response_url(
    client: &reqwest::Client,
    response_url: &str,
    reply_text: &str,
) -> anyhow::Result<()> {
    let escaped = reply_text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    let content = format!("{{\"text\":\"{}\"}}", escaped);
    post_json_with_retry(
        client,
        response_url,
        &serde_json::json!({
            "msg_type": "text",
            "content": content,
        }),
        None,
        REPLY_MAX_ATTEMPTS,
        REPLY_ATTEMPT_TIMEOUT,
    )
    .await
}

/// 无 response_url 时的兜底回复：tenant_access_token + messages API。
/// （对应技术债「webhook 内联超时/重试需 tenant_token + messages API」的
/// messages API 半部分；真实飞书联调仍需应用凭据。）
pub async fn reply_via_messages_api(
    client: &reqwest::Client,
    creds: &FeishuCreds,
    chat_id: &str,
    reply_text: &str,
) -> anyhow::Result<()> {
    let token = fetch_tenant_token(client, creds).await?;
    let escaped = reply_text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    let content = format!("{{\"text\":\"{}\"}}", escaped);
    post_json_with_retry(
        client,
        &format!("{FEISHU_BASE_URL}/im/v1/messages?receive_id_type=chat_id"),
        &serde_json::json!({
            "receive_id": chat_id,
            "msg_type": "text",
            "content": content,
        }),
        Some(&token),
        REPLY_MAX_ATTEMPTS,
        REPLY_ATTEMPT_TIMEOUT,
    )
    .await
}

// ── Feishu event types ────────────────────────────────────────────────────────

/// Minimal Feishu event payload structure we care about.
#[derive(Debug)]
struct FeishuEvent {
    /// The message content (text, or first text segment for mixed messages).
    pub message_text: String,
    /// The message type (e.g. "text", "image", "file", "post").
    pub msg_type: String,
    /// The message_id (for reply via messages API if response_url unavailable).
    #[allow(dead_code)] // 回复路径（WIP）
    pub message_id: Option<String>,
    /// The chat_id — used as the session key (one agent per Feishu chat/DM).
    pub chat_id: String,
}

impl FeishuEvent {
    fn parse(payload: &serde_json::Value) -> Self {
        let event = payload.get("event").unwrap_or(&serde_json::Value::Null);
        let message = event.get("message").unwrap_or(&serde_json::Value::Null);

        let msg_type = message
            .get("msg_type")
            .and_then(|v| v.as_str())
            .unwrap_or("text")
            .to_string();

        let message_id = message
            .get("message_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let chat_id = message
            .get("chat_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "feishu-default".to_string());

        // Extract text content from various message types.
        // Feishu 发送 `content` 为 JSON 编码的字符串（真实线上格式），
        // 先解码为对象，使字段提取在字符串/对象两种形态下都能工作。
        let raw_content = message.get("content").unwrap_or(&serde_json::Value::Null);
        let parsed_content: serde_json::Value;
        let content = match raw_content {
            serde_json::Value::String(s) => {
                parsed_content = serde_json::from_str(s).unwrap_or(serde_json::Value::Null);
                &parsed_content
            }
            other => other,
        };
        let message_text = if msg_type == "text" {
            // Text message: {"text": "hello"}
            content
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        } else if msg_type == "post" {
            // Post message: {"post": {"zh_cn": {"content": [[{"tag":"text","text":"hello"}]]}}}
            let post = content.get("post");
            if let Some(post_obj) = post {
                let zh = post_obj.get("zh_cn");
                let en = post_obj.get("en_us");
                let lang = zh.or(en);
                if let Some(lang_obj) = lang {
                    let content_arr = lang_obj.get("content");
                    if let Some(arr) = content_arr.and_then(|a| a.as_array()) {
                        let mut texts = Vec::new();
                        for row in arr {
                            if let Some(elements) = row.as_array() {
                                for elem in elements {
                                    if let Some(text) = elem.get("text").and_then(|v| v.as_str()) {
                                        texts.push(text.to_string());
                                    }
                                }
                            }
                        }
                        texts.join(" ")
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                }
            } else {
                String::new()
            }
        } else if msg_type == "image" {
            "[图片消息]".to_string()
        } else if msg_type == "file" {
            "[文件消息]".to_string()
        } else {
            format!("[{} 消息]", msg_type)
        };

        Self {
            message_text,
            msg_type,
            message_id,
            chat_id,
        }
    }
}

// ── Query params for verification ─────────────────────────────────────────────

/// Feishu webhook verification query params.
#[derive(serde::Deserialize)]
struct VerifyQuery {
    challenge: String,
}

/// Custom extractor for Feishu webhook messages.
/// Combines JSON payload and headers (response_url) into one struct.
struct FeishuMessage {
    event: FeishuEvent,
    response_url: Option<String>,
    /// 事件携带的 verification token（v2 schema 在 `header.token`，
    /// 旧 schema 在顶层 `token`），由 handler 与配置的 token 比对。
    token: Option<String>,
}

/// 从事件 payload 提取 verification token（v2 `header.token` 优先，
/// 兼容旧 schema 顶层 `token`）。
fn extract_event_token(payload: &serde_json::Value) -> Option<String> {
    payload
        .get("header")
        .and_then(|h| h.get("token"))
        .and_then(|t| t.as_str())
        .or_else(|| payload.get("token").and_then(|t| t.as_str()))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// 校验事件 token：配置了 `expected`（非空）时，`presented` 必须与之相等。
/// 未配置时放行（fail-open，启动时已警告），避免破坏未开事件订阅的部署。
fn event_token_matches(expected: &str, presented: Option<&str>) -> bool {
    if expected.is_empty() {
        return true;
    }
    presented == Some(expected)
}

/// Extract response_url from Feishu event headers on the request.
fn extract_response_url<B>(req: &axum::http::Request<B>) -> Option<String> {
    req.headers()
        .get("X-Feishu-Reply-Url")
        .or_else(|| req.headers().get("x-feishu-reply-url"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

use async_trait::async_trait;

#[async_trait]
impl<S> axum::extract::FromRequest<S> for FeishuMessage
where
    S: Send + Sync,
{
    type Rejection = axum::Json<serde_json::Value>;

    async fn from_request(
        req: axum::http::Request<axum::body::Body>,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        let response_url = extract_response_url(&req);
        let body_bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024)
            .await
            .map_err(|e| {
                tracing::error!("Failed to read request body: {}", e);
                axum::Json(serde_json::json!({ "error": "failed to read body" }))
            })
            .unwrap_or_default();

        let payload: serde_json::Value =
            serde_json::from_slice(&body_bytes).unwrap_or(serde_json::json!({}));
        let token = extract_event_token(&payload);
        let event = FeishuEvent::parse(&payload);

        Ok(Self {
            event,
            response_url,
            token,
        })
    }
}

// ── HTTP handlers ─────────────────────────────────────────────────────────────

/// Health check: returns OK so Feishu can verify the endpoint is alive.
async fn health() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "status": "ok",
        "feishu_webhook": true,
    }))
}

/// Feishu webhook verification endpoint.
///
/// Feishu sends a GET request to verify the webhook URL during subscription setup.
/// The response must contain the `challenge` value from the query parameters.
///
/// Query params: `challenge` (required)
/// Response: JSON `{"status": "ok", "challenge": "..."}`
async fn verify_handler(
    axum::extract::Query(query): axum::extract::Query<VerifyQuery>,
) -> axum::Json<serde_json::Value> {
    let challenge = query.challenge.clone();
    tracing::info!("Feishu webhook verification: challenge={}", challenge);
    axum::Json(serde_json::json!({
        "status": "ok",
        "challenge": challenge,
    }))
}

/// Feishu webhook message handler.
///
/// Receives Feishu event (POST JSON). **Ack-first**: 飞书要求 webhook 在
/// 几秒内返回，否则会重推同一事件（导致 agent 重复执行同一消息）。这里
/// 立即 200 ack，把 agent 执行 + 回复放到后台任务；回复优先走事件头里的
/// `response_url`，缺失时回退 tenant_token + messages API。
async fn message_handler(
    axum::extract::State(state): axum::extract::State<FeishuAppState>,
    FeishuMessage {
        event,
        response_url,
        token,
    }: FeishuMessage,
) -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    if !event_token_matches(&state.creds.verification_token, token.as_deref()) {
        tracing::warn!("Feishu event rejected: verification token mismatch");
        return (
            axum::http::StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "error": "verification token mismatch",
            })),
        );
    }
    if event.message_text.trim().is_empty() {
        return (
            axum::http::StatusCode::OK,
            axum::Json(serde_json::json!({
                "error": "empty message content",
            })),
        );
    }

    let message = event.message_text.clone();
    let chat_id = event.chat_id.clone();
    tracing::info!(
        "Feishu message received: type={}, text={}",
        event.msg_type,
        message
    );

    tokio::spawn(async move {
        // Route by Feishu chat_id: each chat/DM gets its own agent (cross-chat
        // concurrent, same-chat serialized).
        let agent = match state.manager.get_or_create(&chat_id).await {
            Ok(a) => a,
            Err(e) => {
                tracing::error!("feishu session create failed: {e}");
                return;
            }
        };
        let reply = {
            let mut agent = agent.lock().await;
            let session_id = agent.session_id().to_string();
            let result = agent.run(&message).await;
            let reply = match result {
                Ok(()) => {
                    let last_msg = agent
                        .session()
                        .messages()
                        .iter()
                        .rev()
                        .find(|m| matches!(m.role, dtcloud_code_core::message::Role::Assistant))
                        .map(|m| m.content.clone())
                        .unwrap_or_default();
                    tracing::info!("Agent reply generated, session={}", session_id);
                    last_msg
                }
                Err(dtcloud_code_core::error::CoreError::Cancelled) => "已取消。".to_string(),
                Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
                    "已超出最大步骤数，请减少任务复杂度后重试。".to_string()
                }
                Err(e) => format!("执行出错: {}", e),
            };
            reply
        };

        // 回复：response_url 优先；缺失时回退 messages API（tenant_token）。
        let send_result = if let Some(url) = response_url {
            reply_via_response_url(&state.client, &url, &reply).await
        } else {
            tracing::warn!("no response_url; falling back to messages API, chat={chat_id}");
            reply_via_messages_api(&state.client, &state.creds, &chat_id, &reply).await
        };
        if let Err(e) = send_result {
            tracing::error!("feishu reply failed: {e}");
        }
    });

    (
        axum::http::StatusCode::OK,
        axum::Json(serde_json::json!({
            "status": "accepted",
            "chat_id": event.chat_id,
        })),
    )
}

// ── Feishu App ────────────────────────────────────────────────────────────────

/// Build the Axum application for the Feishu webhook server.
fn build_feishu_app(state: FeishuAppState) -> axum::Router {
    use axum::routing::get;
    use axum::routing::post;

    axum::Router::new()
        .route("/api/feishu/health", get(health))
        .route("/api/feishu/webhook", get(verify_handler))
        .route("/api/feishu/webhook", post(message_handler))
        .with_state(state)
}

// ── Feishu command entry point ───────────────────────────────────────────────

/// Run the Feishu webhook server.
pub async fn feishu(
    addr: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
) -> anyhow::Result<()> {
    // Resolve Feishu credentials.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    let creds = match dtcloud_code_config::resolve_feishu_creds(
        &config.feishu.app_id,
        &config.feishu.app_secret,
    ) {
        Some(c) => c,
        None => {
            anyhow::bail!(
                "飞书凭证未配置。\n\
                 请设置环境变量:\n\
                 \x1b[36mFEISHU_APP_ID\x1b[0m  — 飞书应用 App ID\n\
                 \x1b[36mFEISHU_APP_SECRET\x1b[0m — 飞书应用 App Secret\n\n\
                 或在配置文件中添加 [feishu] 段。"
            );
        }
    };

    let feishu_creds = FeishuCreds {
        app_id: creds.0,
        app_secret: creds.1,
        verification_token: std::env::var("FEISHU_VERIFICATION_TOKEN")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| config.feishu.verification_token.clone()),
    };
    if feishu_creds.verification_token.is_empty() {
        eprintln!(
            "\x1b[33m警告: 未配置飞书 Verification Token，webhook 将不校验事件来源，\
             任何可达该端口的主机都能伪造消息驱动 agent。\n\
             建议在飞书开放平台「事件订阅」页获取 token 后，设置 \
             \x1b[36mFEISHU_VERIFICATION_TOKEN\x1b[0m\x1b[33m 环境变量或 \
             [feishu].verification_token 配置。\x1b[0m"
        );
    }

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup =
        super::setup_provider_and_registry(&config, dtcloud_code_core::remote::active_target())
            .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let provider_entry = setup.provider_entry;
    let quota_log = setup.quota_log;

    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }

    let factory = Arc::new(FeishuAgentFactory {
        provider: provider.clone(),
        registry: registry.clone(),
        config: Arc::new(config.clone()),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota_log: Arc::clone(&quota_log),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
    });
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 64));

    let http_client = reqwest::Client::new();
    let state = FeishuAppState {
        manager,
        creds: feishu_creds,
        client: http_client,
    };

    // Parse address.
    let addr: SocketAddr = addr
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{addr}': {e}"))?;

    let app = build_feishu_app(state);

    eprintln!("\x1b[1mDTCloud 编程智能体 Feishu\x1b[0m — 飞书消息机器人");
    eprintln!("监听中: http://{addr}/api/feishu/webhook");
    eprintln!("健康检查: http://{addr}/api/feishu/health");
    eprintln!(
        "\x1b[33m配置飞书 Webhook URL 为: http://<your-host>:<port>/api/feishu/webhook\x1b[0m"
    );
    eprintln!("订阅事件: im.message.receive_v1（接收消息）");
    eprintln!("所需权限: im:message:send_as_bot（以应用身份发送消息）");
    eprintln!("按 Ctrl-C 停止。");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 启动一个一次性 axum mock server，返回 (base_url, 请求计数句柄, JoinHandle)。
    /// `fail_first_n`：前 N 个请求返回 500，其后返回 200。
    async fn spawn_mock_reply_server(
        fail_first_n: u32,
    ) -> (
        String,
        Arc<std::sync::atomic::AtomicU32>,
        tokio::task::JoinHandle<()>,
    ) {
        let counter = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let c2 = counter.clone();
        let app = axum::Router::new().route(
            "/reply",
            axum::routing::post(move || {
                let c = c2.clone();
                async move {
                    let n = c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if n < fail_first_n {
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR
                    } else {
                        axum::http::StatusCode::OK
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.ok();
        });
        (format!("http://{addr}/reply"), counter, handle)
    }

    #[tokio::test]
    async fn post_json_with_retry_succeeds_after_transient_failure() {
        let (url, counter, _h) = spawn_mock_reply_server(1).await;
        let client = reqwest::Client::new();
        post_json_with_retry(
            &client,
            &url,
            &serde_json::json!({"msg": "hi"}),
            None,
            3,
            std::time::Duration::from_secs(2),
        )
        .await
        .expect("second attempt must succeed");
        assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn post_json_with_retry_gives_up_after_max_attempts() {
        let (url, counter, _h) = spawn_mock_reply_server(u32::MAX).await;
        let client = reqwest::Client::new();
        let err = post_json_with_retry(
            &client,
            &url,
            &serde_json::json!({"msg": "hi"}),
            None,
            2,
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("after 2 attempt"), "got: {err}");
        assert_eq!(counter.load(std::sync::atomic::Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn post_json_with_retry_times_out_slow_server() {
        // 服务端睡眠 2s，单次超时 100ms → 每次尝试都超时，整体快速失败。
        let app = axum::Router::new().route(
            "/slow",
            axum::routing::post(|| async {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                axum::http::StatusCode::OK
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.ok();
        });
        let url = format!("http://{addr}/slow");
        let client = reqwest::Client::new();
        let start = std::time::Instant::now();
        let err = post_json_with_retry(
            &client,
            &url,
            &serde_json::json!({"msg": "hi"}),
            None,
            2,
            std::time::Duration::from_millis(100),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("timeout"), "got: {err}");
        assert!(
            start.elapsed() < std::time::Duration::from_secs(2),
            "timeout path must fail fast, took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn extract_event_token_prefers_v2_header() {
        let payload = serde_json::json!({
            "schema": "2.0",
            "header": { "token": "v2-token", "event_type": "im.message.receive_v1" },
            "token": "v1-token",
            "event": {}
        });
        assert_eq!(extract_event_token(&payload).as_deref(), Some("v2-token"));
    }

    #[test]
    fn extract_event_token_falls_back_to_legacy_top_level() {
        let payload = serde_json::json!({ "token": "legacy-token", "event": {} });
        assert_eq!(
            extract_event_token(&payload).as_deref(),
            Some("legacy-token")
        );
    }

    #[test]
    fn extract_event_token_missing_or_empty_is_none() {
        assert_eq!(extract_event_token(&serde_json::json!({})), None);
        assert_eq!(
            extract_event_token(&serde_json::json!({ "token": "" })),
            None,
            "empty token must be treated as absent"
        );
    }

    #[test]
    fn event_token_matches_rules() {
        // 未配置 token：放行（fail-open，启动时已警告）。
        assert!(event_token_matches("", None));
        assert!(event_token_matches("", Some("anything")));
        // 已配置：必须精确匹配。
        assert!(event_token_matches("tok", Some("tok")));
        assert!(!event_token_matches("tok", Some("other")));
        assert!(!event_token_matches("tok", None));
    }

    #[test]
    fn parse_extracts_chat_id() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "chat_id": "oc_test_chat_123",
                    "msg_type": "text",
                    "content": "{\"text\":\"hello\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(ev.chat_id, "oc_test_chat_123");
        assert_eq!(ev.message_text, "hello");
    }

    #[test]
    fn parse_missing_chat_id_falls_back_to_default() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "msg_type": "text",
                    "content": "{\"text\":\"hi\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(
            ev.chat_id, "feishu-default",
            "missing chat_id must fall back"
        );
    }

    #[test]
    fn parse_empty_chat_id_falls_back_to_default() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "chat_id": "",
                    "msg_type": "text",
                    "content": "{\"text\":\"hi\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(ev.chat_id, "feishu-default");
    }

    /// Bug C1 regression: `FeishuAgentFactory::build` must attach the shared
    /// `quota_log` so `Chunk::Usage` events from each Feishu chat's agent
    /// are appended to `~/.dtcloud-code/usage.jsonl`. Before the fix the
    /// factory skipped `with_quota_log`, so Feishu-side traffic was silently
    /// lost and `check_quota` saw zero usage.
    #[test]
    fn feishu_factory_attaches_quota_log() {
        use dtcloud_code_core::agent::Agent;
        use dtcloud_code_core::provider::MockProvider;
        use dtcloud_code_core::quota_log::UsageLog;
        use dtcloud_code_core::session_manager::AgentFactory;
        use dtcloud_code_core::tool::Registry;

        let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
            Arc::new(MockProvider::new("mock", "mock-model"));
        let registry = Arc::new(Registry::new());
        let config = Arc::new(dtcloud_code_config::Config::default());
        let quota_log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let factory = FeishuAgentFactory {
            provider: provider.clone(),
            registry,
            config,
            system_prompt: String::new(),
            yolo: true,
            max_steps: 1,
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            quota_log: Arc::clone(&quota_log),
            capability_candidates: Vec::new(),
            capability_log: None,
        };
        let agent: Agent = factory.build("feishu-chat-1").expect("build");
        // The agent must carry the same `quota_log` Arc we constructed.
        let attached = agent
            .quota_log()
            .expect("FeishuAgentFactory::build must attach quota_log");
        assert!(
            Arc::ptr_eq(attached, &quota_log),
            "factory must share the same Arc<UsageLog> handle"
        );
    }

    #[test]
    fn reply_url_scheme_allows_http_and_https() {
        assert!(super::check_reply_url_scheme("https://open.feishu.cn/im/v1/messages").is_ok());
        assert!(super::check_reply_url_scheme("http://127.0.0.1:8080/hook").is_ok());
    }

    #[test]
    fn reply_url_scheme_rejects_dangerous() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/plain,hi",
            "ftp://internal/x",
        ] {
            let err = super::check_reply_url_scheme(bad).unwrap_err().to_string();
            assert!(
                err.contains("scheme 拒绝") || err.contains("URL 解析失败"),
                "expected scheme rejection for {bad}, got: {err}"
            );
        }
    }
}
