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
//! - Create a Feishu app in https://open.feishu.cn/app-dev
//! - Enable `im:message:send_as_bot` permission (Bot as an app message sender)
//! - Subscribe to event `im.message.receive_v1`
//! - Set request URL to your webhook endpoint (e.g. https://example.com/api/feishu/webhook)
//! - Configure App ID and App Secret via env vars or config:
//!   FEISHU_APP_ID=cli_xxx FEISHU_APP_SECRET=xxx dtcode feishu

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

// ── Shared state for the Feishu webhook server ───────────────────────────────

/// Feishu app credentials.
#[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP，当前仅用 response_url）
#[derive(Debug, Clone)]
pub struct FeishuCreds {
    pub app_id: String,
    pub app_secret: String,
}

/// Shared state for the Feishu webhook server.
#[derive(Clone)]
pub struct FeishuAppState {
    pub agent: Arc<Mutex<dtcloud_code_core::agent::Agent>>,
    #[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP）
    pub creds: FeishuCreds,
    pub client: reqwest::Client,
}

// ── Feishu API helpers ────────────────────────────────────────────────────────

#[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP）
const FEISHU_BASE_URL: &str = "https://open.feishu.cn/open-apis";

/// Fetch a tenant_access_token using app_id + app_secret.
/// Returns the token string on success.
#[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP，当前仅用 response_url）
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
    client
        .post(response_url)
        .json(&serde_json::json!({
            "msg_type": "text",
            "content": content,
        }))
        .send()
        .await?;
    Ok(())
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
    #[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP）
    pub message_id: Option<String>,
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

        // Extract text content from various message types.
        let content = message
            .get("content")
            .unwrap_or(&serde_json::Value::Null);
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
                                    if let Some(text) =
                                        elem.get("text").and_then(|v| v.as_str())
                                    {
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
        let body_bytes = axum::body::to_bytes(req.into_body(), 1024 * 1024).await.map_err(|e| {
            tracing::error!("Failed to read request body: {}", e);
            axum::Json(serde_json::json!({ "error": "failed to read body" }))
        }).unwrap_or_default();

        let payload: serde_json::Value =
            serde_json::from_slice(&body_bytes).unwrap_or(serde_json::json!({}));
        let event = FeishuEvent::parse(&payload);

        Ok(Self { event, response_url })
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
/// Receives Feishu event (POST JSON). Extracts the user message, runs the Agent,
/// and replies via `response_url` (from event headers) or messages API.
async fn message_handler(
    axum::extract::State(state): axum::extract::State<FeishuAppState>,
    FeishuMessage { event, response_url }: FeishuMessage,
) -> axum::Json<serde_json::Value> {

    if event.message_text.trim().is_empty() {
        return axum::Json(serde_json::json!({
            "error": "empty message content",
        }));
    }

    let message = &event.message_text;
    tracing::info!(
        "Feishu message received: type={}, text={}",
        event.msg_type,
        message
    );

    // Run the agent.
    let mut agent = state.agent.lock().await;
    let session_id = agent.session_id().to_string();

    let result = agent.run(message).await;
    let reply = match result {
        Ok(()) => {
            // Read the last assistant message from the session.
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

    // Reply via response_url (from Feishu event headers).
    let reply_result = if let Some(url) = response_url {
        match reply_via_response_url(&state.client, &url, &reply).await {
            Ok(()) => {
                tracing::info!("Replied via response_url");
                axum::Json(serde_json::json!({
                    "status": "ok",
                    "replied": true,
                    "session_id": session_id,
                }))
            }
            Err(e) => {
                tracing::error!("Failed to reply via response_url: {}", e);
                axum::Json(serde_json::json!({
                    "status": "error",
                    "error": format!("reply failed: {}", e),
                    "session_id": session_id,
                }))
            }
        }
    } else {
        tracing::warn!(
            "No response_url in headers; cannot reply directly. session={}",
            session_id
        );
        axum::Json(serde_json::json!({
            "status": "ok",
            "replied": false,
            "note": "no response_url; reply not sent (check Feishu event headers)",
            "session_id": session_id,
        }))
    };

    reply_result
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
    };

    // Register provider factories.
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    // Instantiate the default provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> =
        Arc::from(provider);

    // Build tool registry.
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in
        dtcloud_code_tool_builtin::all_builtins(dtcloud_code_core::remote::active_target())
    {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = Arc::new(registry);

    // Build agent config.
    let session_id = dtcloud_code_core::session_store::new_session_id();
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
    };

    // Build the agent. Non-interactive: approval/sandbox follow serve.rs defaults.
    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    let mut agent = dtcloud_code_core::agent::Agent::new(
        provider.clone(),
        registry.clone(),
        agent_config,
    );
    if let Some(gate) =
        super::build_permission_gate(&config, yolo, approval_policy, sandbox_mode)
    {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(super::build_sandbox(&config, sandbox_mode));
    agent =
        agent.with_network_sandbox(super::build_network_sandbox(&config, sandbox_mode));
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    agent = agent.with_webhooks(crate::commands::build_webhooks(&config));
    let agent = Arc::new(Mutex::new(agent));

    let http_client = reqwest::Client::new();
    let state = FeishuAppState {
        agent,
        creds: feishu_creds,
        client: http_client,
    };

    // Parse address.
    let addr: SocketAddr = addr
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{addr}': {e}"))?;

    let app = build_feishu_app(state);

    eprintln!(
        "\x1b[1mDTCloud 编程智能体 Feishu\x1b[0m — 飞书消息机器人"
    );
    eprintln!("监听中: http://{addr}/api/feishu/webhook");
    eprintln!("健康检查: http://{addr}/api/feishu/health");
    eprintln!(
        "\x1b[33m配置飞书 Webhook URL 为: http://<your-host>:<port>/api/feishu/webhook\x1b[0m"
    );
    eprintln!("订阅事件: im.message.receive_v1（接收消息）");
    eprintln!("所需权限: im:message:send_as_bot（以应用身份发送消息）");
    eprint!("按 Ctrl-C 停止。\n");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
