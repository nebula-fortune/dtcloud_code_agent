//! Serve command: start a local web frontend for the agent.

use dtcloud_code_core::error::Result as CoreResult;
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use std::net::SocketAddr;
use std::sync::Arc;

/// Builds a fully-configured agent per session_id, replicating the assembly
/// done by today's `serve()` startup. Captured deps are Arc-cloned per agent.
pub struct ServeAgentFactory {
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
}

impl AgentFactory for ServeAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
            quota: self.config.quota.clone(),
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
        // Attach the shared usage log so `Chunk::Usage` is appended on every
        // stream. Bug C1: this used to be missing, so serve-side traffic never
        // reached `~/.dtcloud-code/usage.jsonl` and `check_quota` returned
        // zero entries.
        agent = agent.with_quota_log(Arc::clone(&self.quota_log));
        Ok(agent)
    }
}

/// Shared state for the web server: a per-session agent pool (no single global agent).
#[derive(Clone)]
pub struct AppState {
    pub manager: Arc<SessionManager>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
}

/// Header name carrying the session id for session-bearing endpoints.
const SESSION_HEADER: &str = "x-session-id";

/// Extract the required `X-Session-Id` header, or return a 400 error response.
fn require_session_id(
    headers: &axum::http::HeaderMap,
) -> Result<String, (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            (
                axum::http::StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({ "error": "missing X-Session-Id" })),
            )
        })
}

/// Create a new session. POST /api/session/new -> { "session_id": "..." }.
async fn new_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    match state.manager.create_new().await {
        Ok((id, _agent)) => Ok(axum::Json(serde_json::json!({ "session_id": id }))),
        Err(e) => Err((
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            axum::Json(serde_json::json!({ "error": format!("{e}") })),
        )),
    }
}

/// Run the web server.
pub async fn serve(
    addr: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Shared agent prelude (see `commands::setup_provider_and_registry`).
    let setup = crate::commands::setup_provider_and_registry(
        &config,
        dtcloud_code_core::remote::active_target(),
    )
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

    let factory = Arc::new(ServeAgentFactory {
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
    });
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 32));

    let state = AppState {
        manager,
        registry,
        config: Arc::new(config),
    };

    // Parse address.
    let addr: SocketAddr = addr
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{addr}': {e}"))?;

    // Build the HTTP app.
    let app = build_app(state);

    eprintln!("\x1b[1mDTCloud 编程智能体 Serve\x1b[0m — web frontend");
    eprintln!("监听中: http://{addr}");
    eprintln!("按 Ctrl-C 停止。\n");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

/// Build the Axum application.
///
/// API routes are registered first (no auth needed). The webui routes (`/` and
/// catch-all fallback) check the one-time auth token when one has been set
/// (TUI `/webui` mode). When no token is set (standalone `dtcode serve` mode),
/// the webui routes serve directly without auth — both paths use the same
/// `build_app` function.
pub fn build_app(state: AppState) -> axum::Router {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/api/health", get(health))
        .route("/api/chat", post(chat_handler))
        .route("/api/chat/stream", post(chat_stream_handler))
        .route("/api/chat/cancel", post(cancel_handler))
        .route("/api/session/new", post(new_session_handler))
        .route("/api/chat/history", get(history_handler))
        .route("/api/tools", get(tools_handler))
        .route("/api/mode", get(get_mode_handler).post(post_mode_handler))
        .route("/api/modes", get(list_modes_handler))
        // Webui root: token handoff + auth check + serve page
        .route("/", get(crate::webui::webui_root))
        // Catch-all: auth-gated SPA asset serving
        .fallback(get(crate::webui::webui_assets))
        .with_state(state)
}

async fn health() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// List registered tools (for UI tooling/transparency).
async fn tools_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let names: Vec<String> = state
        .registry
        .list()
        .iter()
        .map(|t| t.name().to_string())
        .collect();
    axum::Json(serde_json::json!({ "tools": names }))
}

/// Get current mode.
async fn get_mode_handler(_state: axum::extract::State<AppState>) -> axum::Json<serde_json::Value> {
    let mode = "build";
    axum::Json(serde_json::json!({ "mode": mode }))
}

/// List available modes.
async fn list_modes_handler() -> axum::Json<serde_json::Value> {
    let presets = dtcloud_code_permission::ModePreset::all();
    let modes: Vec<serde_json::Value> = presets
        .iter()
        .map(|p| {
            serde_json::json!({
                "name": p.name,
                "label": p.label(),
                "sandbox": p.sandbox.as_str(),
            })
        })
        .collect();
    axum::Json(serde_json::json!({ "modes": modes }))
}

/// Switch mode.
async fn post_mode_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let mode_name = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    match dtcloud_code_permission::parse_mode_command(mode_name) {
        Ok(Some(preset)) => {
            let agent = match state.manager.get_or_create(&session_id).await {
                Ok(a) => a,
                Err(e) => {
                    return Err((
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(serde_json::json!({ "ok": false, "error": format!("{e}") })),
                    ))
                }
            };
            let mut agent = agent.lock().await;
            if let Some(gate) =
                super::build_permission_gate(&state.config, false, preset.approval, preset.sandbox)
            {
                agent.set_permission_gate(Some(gate));
            }
            agent.set_sandbox(super::build_sandbox(&state.config, preset.sandbox));
            agent.set_network_sandbox(super::build_network_sandbox(&state.config, preset.sandbox));
            Ok(axum::Json(
                serde_json::json!({ "ok": true, "mode": preset.name, "label": preset.label() }),
            ))
        }
        Ok(None) => Ok(axum::Json(
            serde_json::json!({ "ok": false, "error": format!("未知模式: {mode_name}，可用: build, plan, auto, yolo") }),
        )),
        Err(e) => Ok(axum::Json(serde_json::json!({ "ok": false, "error": e }))),
    }
}

/// Chat handler: run the agent on the user's message and stream back the
/// final assistant text. We capture the agent's stderr-streamed text by
/// swapping in a capturing writer — but the simplest correct integration is
/// to run the agent and then read the last assistant message from the
/// session, which `Agent::run` leaves in place after each turn.
async fn chat_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    if message.trim().is_empty() {
        return Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "empty message" }),
        ));
    }
    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => {
            return Err((
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "reply": "", "error": format!("{e}") })),
            ))
        }
    };
    let mut agent = agent.lock().await;
    let sid = agent.session_id().to_string();
    match agent.run(message).await {
        Ok(()) => {
            let reply = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| matches!(m.role, dtcloud_code_core::message::Role::Assistant))
                .map(|m| m.content.clone())
                .unwrap_or_default();
            let (prompt, completion) = (agent.token_usage().0, agent.token_usage().1);
            Ok(axum::Json(serde_json::json!({
                "reply": reply,
                "session_id": sid,
                "usage": { "prompt_tokens": prompt, "completion_tokens": completion }
            })))
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "cancelled" }),
        )),
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": "max steps exceeded" }),
        )),
        Err(e) => Ok(axum::Json(
            serde_json::json!({ "reply": "", "error": format!("{e}") }),
        )),
    }
}

/// Chat history handler: return the current session's message history.
async fn history_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => {
            return Err((
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": format!("{e}") })),
            ))
        }
    };
    let agent = agent.lock().await;
    let messages: Vec<serde_json::Value> = agent
        .session()
        .messages()
        .iter()
        .filter(|m| {
            matches!(
                m.role,
                dtcloud_code_core::message::Role::User
                    | dtcloud_code_core::message::Role::Assistant
            )
        })
        .map(|m| {
            serde_json::json!({
                "role": match m.role {
                    dtcloud_code_core::message::Role::User => "user",
                    dtcloud_code_core::message::Role::Assistant => "assistant",
                    _ => "system",
                },
                "content": m.content,
            })
        })
        .collect();
    Ok(axum::Json(
        serde_json::json!({ "session_id": agent.session_id(), "messages": messages }),
    ))
}

/// SSE streaming chat handler. Returns `text/event-stream` with agent events.
async fn chat_stream_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> Result<
    axum::response::Sse<
        std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = Result<axum::response::sse::Event, std::convert::Infallible>,
                    > + Send,
            >,
        >,
    >,
    (axum::http::StatusCode, axum::Json<serde_json::Value>),
> {
    use futures::StreamExt;

    let message = body
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let session_id = require_session_id(&headers)?;
    if message.trim().is_empty() {
        let stream: std::pin::Pin<
            Box<
                dyn futures::Stream<
                        Item = Result<axum::response::sse::Event, std::convert::Infallible>,
                    > + Send,
            >,
        > = Box::pin(futures::stream::iter(vec![Ok(
            axum::response::sse::Event::default()
                .event("error")
                .data("empty message"),
        )]));
        return Ok(axum::response::Sse::new(stream));
    }

    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => {
            return Err((
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": format!("{e}") })),
            ))
        }
    };

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let sid = session_id.clone();
    let handle = tokio::spawn(async move {
        let mut agent = agent.lock().await;
        let _prev_tx = agent.swap_chunk_sender(Some(tx));
        let result = agent.run(&message).await;
        agent.swap_chunk_sender(None);
        crate::webui::clear_turn(&sid);
        if let Err(e) = result {
            eprintln!("\x1b[31mSSE agent error:\x1b[0m {e}");
        }
    });
    crate::webui::set_turn(&session_id, handle);

    let stream: std::pin::Pin<
        Box<
            dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>
                + Send,
        >,
    > = Box::pin(
        tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(|event| {
            let (event_type, data) = stream_event_to_sse(&event);
            Ok(axum::response::sse::Event::default()
                .event(event_type)
                .data(data))
        }),
    );
    Ok(axum::response::Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default()))
}

/// Cancel the currently-running agent turn, if any.
async fn cancel_handler(
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (axum::http::StatusCode, axum::Json<serde_json::Value>)>
{
    let session_id = require_session_id(&headers)?;
    crate::webui::abort_turn(&session_id);
    Ok(axum::Json(serde_json::json!({ "status": "cancelled" })))
}

/// Convert a `StreamEvent` to an SSE (event_type, data) pair.
///
/// Pure function — no I/O, no HTTP dependencies — making it easy to
/// unit-test the exact wire format that Web UI clients receive.
pub fn stream_event_to_sse(
    event: &dtcloud_code_core::agent::StreamEvent,
) -> (&'static str, String) {
    match event {
        dtcloud_code_core::agent::StreamEvent::TextDelta(delta) => ("text", delta.clone()),
        dtcloud_code_core::agent::StreamEvent::ReasoningDelta(delta) => {
            ("reasoning", delta.clone())
        }
        dtcloud_code_core::agent::StreamEvent::ToolCall {
            name,
            id,
            arguments,
        } => (
            "tool_call",
            serde_json::json!({"name": name, "id": id, "arguments": arguments}).to_string(),
        ),
        dtcloud_code_core::agent::StreamEvent::ToolResult {
            name,
            id,
            result,
            success,
        } => (
            "tool_result",
            serde_json::json!({"name": name, "id": id, "result": result, "success": success})
                .to_string(),
        ),
        dtcloud_code_core::agent::StreamEvent::Done => ("done", String::new()),
        dtcloud_code_core::agent::StreamEvent::Error(e) => ("error", e.clone()),
    }
}

pub static INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DTCloud 编程智能体</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'Microsoft YaHei', sans-serif; background: #0f0f1a; color: #e0e0e0; height: 100vh; display: flex; flex-direction: column; }
  header { padding: 14px 24px; background: linear-gradient(135deg, #16162e, #1a1a3e); border-bottom: 1px solid #2a2a5a; display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  header h1 { font-size: 18px; color: #e94560; font-weight: 700; letter-spacing: 0.5px; }
  header .subtitle { color: #888; font-size: 12px; }
  .mode-btn { padding: 4px 14px; border: 1px solid #3a3a6a; border-radius: 6px; background: transparent; color: #999; cursor: pointer; font-size: 12px; transition: all 0.2s; }
  .mode-btn:hover { border-color: #e94560; color: #fff; background: rgba(233,69,96,0.1); }
  .mode-btn.active { background: #e94560; color: #fff; border-color: #e94560; }
  #mode-label { font-size: 12px; color: #666; margin-left: auto; }
  #chat { flex: 1; overflow-y: auto; padding: 24px; scroll-behavior: smooth; }
  #chat::-webkit-scrollbar { width: 6px; }
  #chat::-webkit-scrollbar-track { background: transparent; }
  #chat::-webkit-scrollbar-thumb { background: #3a3a6a; border-radius: 3px; }
  .msg { margin-bottom: 12px; padding: 14px 18px; border-radius: 12px; max-width: 85%; white-space: pre-wrap; overflow-wrap: break-word; line-height: 1.6; animation: fadeIn 0.3s ease; }
  @keyframes fadeIn { from { opacity: 0; transform: translateY(8px); } to { opacity: 1; transform: translateY(0); } }
  .user { background: linear-gradient(135deg, #1a1a4e, #2a1a4e); margin-left: auto; border-bottom-right-radius: 4px; }
  .assistant { background: linear-gradient(135deg, #1a1a2e, #1a1a3e); margin-right: auto; border-bottom-left-radius: 4px; border: 1px solid #2a2a5a; }
  .assistant p { margin: 0 0 8px 0; }
  .assistant p:last-child { margin-bottom: 0; }
  .assistant h1, .assistant h2, .assistant h3 { color: #fff; margin: 16px 0 8px 0; }
  .assistant h1 { font-size: 18px; }
  .assistant h2 { font-size: 16px; border-bottom: 1px solid #2a2a5a; padding-bottom: 4px; }
  .assistant h3 { font-size: 14px; }
  .assistant code { background: #2a2a5a; padding: 2px 6px; border-radius: 4px; font-size: 13px; font-family: 'JetBrains Mono', 'Fira Code', monospace; }
  .assistant pre { background: #0a0a1a; padding: 14px; border-radius: 8px; overflow-x: auto; margin: 10px 0; border: 1px solid #2a2a5a; }
  .assistant pre code { background: none; padding: 0; }
  .assistant a { color: #e94560; text-decoration: none; }
  .assistant a:hover { text-decoration: underline; }
  .assistant ul, .assistant ol { margin: 8px 0 8px 20px; padding-left: 20px; }
  .assistant li { margin: 4px 0; }
  .assistant blockquote { border-left: 3px solid #e94560; padding-left: 14px; color: #aaa; margin: 10px 0; background: rgba(233,69,96,0.05); border-radius: 0 4px 4px 0; padding: 8px 14px; }
  .assistant strong { color: #fff; }
  .assistant em { color: #ccc; }
  .assistant hr { border: none; border-top: 1px solid #2a2a5a; margin: 16px 0; }
  .tool { background: rgba(26, 58, 26, 0.6); margin-right: auto; font-size: 12px; color: #80c080; padding: 6px 14px; border-radius: 6px; border: 1px solid rgba(128, 192, 128, 0.2); font-family: 'JetBrains Mono', 'Fira Code', monospace; }
  #input-area { padding: 14px 24px; background: #16162e; border-top: 1px solid #2a2a5a; display: flex; gap: 10px; }
  #input { flex: 1; padding: 12px 16px; border: 1px solid #3a3a6a; border-radius: 8px; background: #0f0f1a; color: #e0e0e0; font-size: 14px; outline: none; transition: border-color 0.2s; }
  #input:focus { border-color: #e94560; }
  #input::placeholder { color: #555; }
  button { padding: 12px 24px; background: linear-gradient(135deg, #e94560, #c73850); color: white; border: none; border-radius: 8px; cursor: pointer; font-size: 14px; font-weight: 600; transition: all 0.2s; }
  button:hover { transform: translateY(-1px); box-shadow: 0 4px 12px rgba(233,69,96,0.3); }
  button:active { transform: translateY(0); }
</style>
</head>
<body>
<header><h1>DTCloud 编程智能体</h1><span style="color:#666;font-size:12px">DTCloud 编程智能体</span>
  <span id="mode-label" style="font-size:12px;color:#666;margin-left:auto"></span>
  <button class="mode-btn" onclick="switchMode('build')">构建</button>
  <button class="mode-btn" onclick="switchMode('plan')">规划</button>
  <button class="mode-btn" onclick="switchMode('auto')">自动</button>
</header>
<div id="chat"></div>
<div id="input-area">
  <input id="input" type="text" placeholder="输入消息..." autofocus>
  <button onclick="send()">发送</button>
</div>
<script>
const chat = document.getElementById('chat');
const input = document.getElementById('input');
let sessionId = localStorage.getItem('dtcode_session_id') || '';
async function ensureSession() {
  if (sessionId) return;
  const r = await fetch('/api/session/new', {method:'POST'});
  const j = await r.json();
  sessionId = j.session_id || '';
  if (sessionId) localStorage.setItem('dtcode_session_id', sessionId);
}
function parseMd(text) {
  // 提取代码块（避免内部被处理）
  const cbs = []; text = text.replace(/```(\w*)\n?([\s\S]*?)```/g, (_,l,c) => { cbs.push(c.trimEnd()); return '\x00CB'+(cbs.length-1)+'\x00'; });
  // 清理 AI 输出的 HTML 标签属性（保留标签名）
  text = text.replace(/<(\/?)(\w+)([^>]*)>/g, '<$1$2>');
  // Markdown 语法
  text = text.replace(/`([^`]+)`/g, '<code>$1</code>');
  text = text.replace(/^### (.+)$/gm, '<h3>$1</h3>');
  text = text.replace(/^## (.+)$/gm, '<h2>$1</h2>');
  text = text.replace(/^# (.+)$/gm, '<h1>$1</h1>');
  text = text.replace(/\*\*([^\*]+)\*\*/g, '<strong>$1</strong>');
  text = text.replace(/(?<!\*)\*([^\*\n]+)\*(?!\*)/g, '<em>$1</em>');
  text = text.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank">$1</a>');
  text = text.replace(/^[-*] (.+)$/gm, '<li>$1</li>');
  text = text.replace(/(<li>.*?<\/li>\n?)+/g, '<ul>$&</ul>');
  text = text.replace(/^\d+\. (.+)$/gm, '<li>$1</li>');
  text = text.replace(/(<li>.*?<\/li>\n?)+/g, (m) => m.includes('<ul') ? m : '<ol>'+m+'</ol>');
  text = text.replace(/^---+\s*$/gm, '<hr>');
  text = text.replace(/\n\n/g, '</p><p>');
  // 还原代码块
  text = text.replace(/\x00CB(\d+)\x00/g, (_,i) => '<pre><code>'+cbs[+i]+'</code></pre>');
  return '<p>'+text+'</p>';
}
function addMsg(text, cls) {
  const d = document.createElement('div'); d.className = 'msg ' + cls;
  if (cls === 'assistant') { d.innerHTML = parseMd(text); }
  else { d.textContent = text; }
  chat.appendChild(d); chat.scrollTop = chat.scrollHeight;
  return d;
}
async function send() {
  await ensureSession();
  const text = input.value.trim(); if (!text) return;
  input.value = ''; addMsg(text, 'user');
  try {
    const r = await fetch('/api/chat/stream', {method:'POST', headers:{'Content-Type':'application/json','X-Session-Id':sessionId}, body:JSON.stringify({message:text})});
    const reader = r.body.getReader(); const dec = new TextDecoder();
    let buf = ''; let cur = addMsg('', 'assistant'); let rawText = '';
    function handle(type, data) {
      if (type === 'text') { rawText += data; cur.innerHTML = parseMd(rawText); }
      else if (type === 'tool_call') { addMsg('⚙ ' + JSON.parse(data).name, 'tool'); }
      else if (type === 'tool_result') { const j = JSON.parse(data); addMsg('  ✓ ' + j.name + (j.result ? ' — ' + j.result.slice(0,100) : ''), 'tool'); }
      else if (type === 'done') { cur.innerHTML = parseMd(rawText); }
      else if (type === 'error') { addMsg('错误: ' + data, 'assistant'); }
      chat.scrollTop = chat.scrollHeight;
    }
    while (true) {
      const {done, value} = await reader.read();
      if (done) break;
      buf += dec.decode(value, {stream:true});
      const events = buf.split('\n\n'); buf = events.pop();
      for (const ev of events) {
        const lines = ev.split('\n'); let type='', data='';
        for (const ln of lines) { if (ln.startsWith('event:')) type=ln.slice(6).trim(); else if (ln.startsWith('data:')) data=ln.slice(5).trim(); }
        if (type) handle(type, data);
      }
    }
  } catch(e) { addMsg('Error: ' + e.message, 'assistant'); }
}
input.addEventListener('keydown', e => { if (e.key === 'Enter') send(); });

// Mode switching
let currentMode = 'build';
async function switchMode(mode) {
  const r = await fetch('/api/mode', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({mode})});
  const j = await r.json();
  if (j.ok) {
    currentMode = j.mode;
    document.querySelectorAll('.mode-btn').forEach(b => b.classList.toggle('active', b.textContent === (j.mode==='build'?'构建':j.mode==='plan'?'规划':'自动')));
    document.getElementById('mode-label').textContent = '模式: ' + (j.mode==='build'?'构建':j.mode==='plan'?'规划':'自动');
    addMsg('已切换到 ' + j.label + ' 模式', 'tool');
  } else {
    addMsg('模式切换失败: ' + (j.error||'未知错误'), 'assistant');
  }
}
async function loadMode() {
  try {
    const r = await fetch('/api/mode');
    const j = await r.json();
    if (j.mode) {
      currentMode = j.mode;
      document.querySelectorAll('.mode-btn').forEach(b => b.classList.toggle('active', b.textContent === (j.mode==='build'?'构建':j.mode==='plan'?'规划':'自动')));
      document.getElementById('mode-label').textContent = '模式: ' + (j.mode==='build'?'构建':j.mode==='plan'?'规划':'自动');
    }
  } catch(e) {}
}
loadMode();
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::agent::StreamEvent;

    fn sse(event: &StreamEvent) -> (String, String) {
        let (ty, data) = stream_event_to_sse(event);
        (ty.to_string(), data)
    }

    #[test]
    fn text_delta() {
        let e = StreamEvent::TextDelta("hello".into());
        assert_eq!(sse(&e), ("text".to_string(), "hello".to_string()));
    }

    #[test]
    fn text_delta_empty() {
        let e = StreamEvent::TextDelta(String::new());
        assert_eq!(sse(&e), ("text".to_string(), String::new()));
    }

    #[test]
    fn reasoning_delta() {
        let e = StreamEvent::ReasoningDelta("thinking...".into());
        assert_eq!(
            sse(&e),
            ("reasoning".to_string(), "thinking...".to_string())
        );
    }

    #[test]
    fn tool_call_serializes_json() {
        let e = StreamEvent::ToolCall {
            name: "bash".into(),
            id: "tc1".into(),
            arguments: r#"{"cmd":"ls"}"#.into(),
        };
        let (ty, data) = sse(&e);
        assert_eq!(ty, "tool_call");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "bash");
        assert_eq!(v["id"], "tc1");
        assert_eq!(v["arguments"], r#"{"cmd":"ls"}"#);
    }

    #[test]
    fn tool_result_serializes_json() {
        let e = StreamEvent::ToolResult {
            name: "read_file".into(),
            id: "tr1".into(),
            result: "file content".into(),
            success: true,
        };
        let (ty, data) = sse(&e);
        assert_eq!(ty, "tool_result");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "read_file");
        assert_eq!(v["id"], "tr1");
        assert_eq!(v["result"], "file content");
        assert_eq!(v["success"], true);
    }

    #[test]
    fn tool_result_failure() {
        let e = StreamEvent::ToolResult {
            name: "bash".into(),
            id: "tr2".into(),
            result: "command not found".into(),
            success: false,
        };
        let (_ty, data) = sse(&e);
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["success"], false);
    }

    #[test]
    fn done_event() {
        let e = StreamEvent::Done;
        assert_eq!(sse(&e), ("done".to_string(), String::new()));
    }

    #[test]
    fn error_event() {
        let e = StreamEvent::Error("something went wrong".into());
        assert_eq!(
            sse(&e),
            ("error".to_string(), "something went wrong".to_string())
        );
    }

    #[test]
    fn error_empty_string() {
        let e = StreamEvent::Error(String::new());
        assert_eq!(sse(&e), ("error".to_string(), String::new()));
    }

    #[test]
    fn tool_call_empty_fields() {
        let e = StreamEvent::ToolCall {
            name: String::new(),
            id: String::new(),
            arguments: String::new(),
        };
        let (ty, data) = sse(&e);
        assert_eq!(ty, "tool_call");
        let v: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(v["name"], "");
        assert_eq!(v["arguments"], "");
    }

    #[test]
    fn require_session_id_present_and_missing() {
        let mut h = axum::http::HeaderMap::new();
        let err = require_session_id(&h).expect_err("missing header must error");
        assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST);
        h.insert("x-session-id", "abc".parse().unwrap());
        assert_eq!(require_session_id(&h).unwrap(), "abc");
        // whitespace-only is treated as missing
        let mut h2 = axum::http::HeaderMap::new();
        h2.insert("x-session-id", "  ".parse().unwrap());
        let err = require_session_id(&h2).expect_err("whitespace header must error");
        assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST);
    }

    /// Bug C1 regression: `ServeAgentFactory::build` must attach the shared
    /// `quota_log` so `Chunk::Usage` events from each session's agent are
    /// appended to `~/.dtcloud-code/usage.jsonl`. Before the fix the factory
    /// skipped `with_quota_log`, so serve-side traffic was silently lost and
    /// `check_quota` saw zero usage.
    ///
    /// `Agent::quota_log()` exposes the attached handle, so a non-`None`
    /// result is sufficient evidence the wiring is in place.
    #[test]
    fn serve_factory_attaches_quota_log() {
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
        let factory = ServeAgentFactory {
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
        };
        let agent: Agent = factory.build("test-session").expect("build");
        // The agent must carry the same `quota_log` Arc we constructed (not a
        // fresh, independent one). `quota_log()` returns the Option<&Arc>,
        // so pointer-style Arc::ptr_eq is the right equality check.
        let attached = agent
            .quota_log()
            .expect("ServeAgentFactory::build must attach quota_log");
        assert!(
            Arc::ptr_eq(attached, &quota_log),
            "factory must share the same Arc<UsageLog> handle"
        );
    }
}
