//! Serve command: start a local web frontend for the agent.

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::Mutex;

/// Shared agent state for the web server.
#[derive(Clone)]
pub struct AppState {
    pub agent: Arc<Mutex<dtcloud_code_core::agent::Agent>>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
}

/// Run the web server.
pub async fn serve(
    addr: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Register provider factory.
    dtcloud_code_provider_openai::register();

    // Instantiate provider.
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
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    // Build tool registry.
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins() {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = Arc::new(registry);

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
    };

    // Build the agent. In yolo mode, no permission gate; otherwise the
    // non-interactive web context denies `ask` decisions (there is no stdin to
    // prompt against). Previously `ask` silently allowed, bypassing the policy.
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if !yolo {
        let policy = dtcloud_code_permission::policy_from_config(
            &config.permissions.mode,
            &config.permissions.deny,
            &config.permissions.allow,
            &config.permissions.ask,
        );
        agent = agent.with_permission_gate(
            dtcloud_code_permission::Gate::new(policy, /* interactive */ false)
                .into_permission_gate(),
        );
    }
    agent = agent.with_sandbox(super::build_sandbox(&config));
    // Wire subagent capability.
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    let agent = Arc::new(Mutex::new(agent));

    let state = AppState { agent, registry };

    // Parse address.
    let addr: SocketAddr = addr
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{addr}': {e}"))?;

    // Build the HTTP app.
    let app = build_app(state);

    eprintln!("\x1b[1mDTCloud Code Agent Serve\x1b[0m — web frontend");
    eprintln!("监听中: http://{addr}");
    eprintln!("按 Ctrl-C 停止。\n");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

/// Build the Axum application.
pub fn build_app(state: AppState) -> axum::Router {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/", get(root))
        .route("/api/health", get(health))
        .route("/api/chat", post(chat_handler))
        .route("/api/chat/stream", post(chat_stream_handler))
        .route("/api/tools", get(tools_handler))
        .with_state(state)
}

async fn root() -> axum::response::Html<&'static str> {
    axum::response::Html(INDEX_HTML)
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

/// Chat handler: run the agent on the user's message and stream back the
/// final assistant text. We capture the agent's stderr-streamed text by
/// swapping in a capturing writer — but the simplest correct integration is
/// to run the agent and then read the last assistant message from the
/// session, which `Agent::run` leaves in place after each turn.
async fn chat_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    if message.trim().is_empty() {
        return axum::Json(serde_json::json!({
            "reply": "",
            "error": "empty message"
        }));
    }

    // Run the agent turn. The agent streams deltas to stderr, but the final
    // assistant message is stored in the session; we read it back as the
    // HTTP reply. Long-running turns block the request; that's acceptable
    // for a local single-user frontend.
    let mut agent = state.agent.lock().await;
    let session_id = agent.session_id().to_string();
    let result = agent.run(message).await;

    match result {
        Ok(()) => {
            // Pull the last assistant message from the session.
            let session = agent.session();
            let reply = session
                .messages()
                .iter()
                .rev()
                .find(|m| matches!(m.role, dtcloud_code_core::message::Role::Assistant))
                .map(|m| m.content.clone())
                .unwrap_or_default();

            let (prompt, completion) = (agent.token_usage().0, agent.token_usage().1);

            axum::Json(serde_json::json!({
                "reply": reply,
                "session_id": session_id,
                "usage": {
                    "prompt_tokens": prompt,
                    "completion_tokens": completion
                }
            }))
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => axum::Json(serde_json::json!({
            "reply": "",
            "error": "cancelled"
        })),
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
            axum::Json(serde_json::json!({
                "reply": "",
                "error": "max steps exceeded"
            }))
        }
        Err(e) => axum::Json(serde_json::json!({
            "reply": "",
            "error": format!("{}", e)
        })),
    }
}

/// SSE streaming chat handler. Returns `text/event-stream` with agent events.
async fn chat_stream_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::response::Sse<
    std::pin::Pin<
        Box<
            dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>
                + Send,
        >,
    >,
> {
    use futures::StreamExt;

    let message = body
        .get("message")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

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
        return axum::response::Sse::new(stream);
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();

    let agent = state.agent.clone();
    tokio::spawn(async move {
        let mut agent = agent.lock().await;
        let _prev_tx = agent.swap_chunk_sender(Some(tx));
        let result = agent.run(&message).await;
        agent.swap_chunk_sender(None);
        if let Err(e) = result {
            eprintln!("\x1b[31mSSE agent error:\x1b[0m {e}");
        }
    });

    let stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
        Box::pin(tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(|event| {
            let (event_type, data) = match &event {
                dtcloud_code_core::agent::StreamEvent::TextDelta(delta) => ("text", delta.clone()),
                dtcloud_code_core::agent::StreamEvent::ToolCall { name, id, arguments } => {
                    ("tool_call", serde_json::json!({"name": name, "id": id, "arguments": arguments}).to_string())
                }
                dtcloud_code_core::agent::StreamEvent::ToolResult { name, id, result, success } => {
                    ("tool_result", serde_json::json!({"name": name, "id": id, "result": result, "success": success}).to_string())
                }
                dtcloud_code_core::agent::StreamEvent::Done => ("done", String::new()),
                dtcloud_code_core::agent::StreamEvent::Error(e) => ("error", e.clone()),
            };
            Ok(axum::response::sse::Event::default().event(event_type).data(data))
        }));

    axum::response::Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}

static INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DTCloud Code Agent</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; background: #1a1a2e; color: #e0e0e0; height: 100vh; display: flex; flex-direction: column; }
  header { padding: 12px 20px; background: #16213e; border-bottom: 1px solid #0f3460; display: flex; align-items: center; gap: 12px; }
  header h1 { font-size: 18px; color: #e94560; }
  #chat { flex: 1; overflow-y: auto; padding: 20px; }
  .msg { margin-bottom: 16px; padding: 12px 16px; border-radius: 8px; max-width: 80%; white-space: pre-wrap; overflow-wrap: break-word; }
  .user { background: #0f3460; margin-left: auto; }
  .assistant { background: #16213e; margin-right: auto; }
  .assistant p { margin: 0 0 8px 0; }
  .assistant p:last-child { margin-bottom: 0; }
  .assistant code { background: #0a0a1a; padding: 2px 6px; border-radius: 4px; font-size: 13px; }
  .assistant pre { background: #0a0a1a; padding: 12px; border-radius: 6px; overflow-x: auto; margin: 8px 0; }
  .assistant pre code { background: none; padding: 0; }
  .assistant a { color: #e94560; }
  .assistant ul, .assistant ol { margin: 8px 0 8px 20px; padding-left: 20px; }
  .assistant li { margin: 4px 0; }
  .assistant blockquote { border-left: 3px solid #e94560; padding-left: 12px; color: #aaa; margin: 8px 0; }
  .assistant strong { color: #fff; }
  .assistant em { color: #ccc; }
  .tool { background: #1a3a1a; margin-right: auto; font-size: 13px; color: #80c080; }
  #input-area { padding: 12px 20px; background: #16213e; border-top: 1px solid #0f3460; display: flex; gap: 8px; }
  #input { flex: 1; padding: 10px 14px; border: 1px solid #0f3460; border-radius: 6px; background: #1a1a2e; color: #e0e0e0; font-size: 14px; outline: none; }
  #input:focus { border-color: #e94560; }
  button { padding: 10px 20px; background: #e94560; color: white; border: none; border-radius: 6px; cursor: pointer; font-size: 14px; }
  button:hover { background: #c73850; }
</style>
</head>
<body>
<header><h1>DTCloud Code Agent</h1><span style="color:#666">DeepSeek-native AI coding agent</span></header>
<div id="chat"></div>
<div id="input-area">
  <input id="input" type="text" placeholder="Type a message..." autofocus>
  <button onclick="send()">Send</button>
</div>
<script>
const chat = document.getElementById('chat');
const input = document.getElementById('input');
function parseMd(text) {
  text = text.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');
  text = text.replace(/```(\w*)\n?([\s\S]*?)```/g, (_,lang,code) => '<pre><code>'+code.trimEnd()+'</code></pre>');
  text = text.replace(/`([^`]+)`/g, '<code>$1</code>');
  text = text.replace(/\*\*([^\*]+)\*\*/g, '<strong>$1</strong>');
  text = text.replace(/(?<!\*)\*([^\*\n]+)\*(?!\*)/g, '<em>$1</em>');
  text = text.replace(/\[([^\]]+)\]\(([^)]+)\)/g, '<a href="$2" target="_blank">$1</a>');
  text = text.replace(/^[-*] (.+)$/gm, '<li>$1</li>');
  text = text.replace(/(<li>.*?<\/li>\n?)+/g, '<ul>$&</ul>');
  text = text.replace(/\n\n/g, '</p><p>');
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
  const text = input.value.trim(); if (!text) return;
  input.value = ''; addMsg(text, 'user');
  try {
    const r = await fetch('/api/chat/stream', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({message:text})});
    const reader = r.body.getReader(); const dec = new TextDecoder();
    let buf = ''; let cur = addMsg('', 'assistant');
    function handle(type, data) {
      if (type === 'text') { cur.textContent += data; }
      else if (type === 'tool_call') { addMsg('▶ ' + JSON.parse(data).name, 'tool'); }
      else if (type === 'tool_result') { const j = JSON.parse(data); addMsg((j.success?'✓':'✗') + ' ' + j.name + ': ' + j.result.slice(0,200), 'tool'); }
      else if (type === 'done') { cur.innerHTML = parseMd(cur.textContent); }
      else if (type === 'error') { addMsg('Error: ' + data, 'assistant'); }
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
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    //! End-to-end HTTP route tests using a `MockProvider` so no live API key or
    //! network is required. These exercise the same `build_app` + `AppState`
    //! surface that `serve::serve` uses, going through Axum's tower::ServiceExt
    //! for in-process request handling.

    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use dtcloud_code_core::agent::Agent;
    use dtcloud_code_core::provider::MockProvider;
    use dtcloud_code_core::tool::Registry;
    use dtcloud_code_tool_builtin::all_builtins;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn make_state() -> AppState {
        let provider = Arc::new(MockProvider::new("mock", "mock-model"));
        let mut registry = Registry::new();
        for tool in all_builtins() {
            registry.register(tool);
        }
        let registry = Arc::new(registry);
        let config = dtcloud_code_core::agent::AgentConfig::default();
        let agent = Agent::new(provider, registry.clone(), config);
        AppState {
            agent: Arc::new(Mutex::new(agent)),
            registry,
        }
    }

    async fn body_json(body: Body) -> serde_json::Value {
        let bytes = body.collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap_or_else(
            |_| serde_json::json!({ "_raw": String::from_utf8_lossy(&bytes).to_string() }),
        )
    }

    #[tokio::test]
    async fn root_returns_index_html() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("text/html"), "got content-type: {ct}");
        let body = body_json(resp.into_body()).await;
        let html = body
            .get("_raw")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        assert!(html.contains("DTCloud Code Agent"));
    }

    #[tokio::test]
    async fn health_returns_ok_with_version() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["status"], "ok");
        assert!(json["version"].is_string());
    }

    #[tokio::test]
    async fn tools_lists_all_built_in_tools() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/api/tools")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        let tools = json["tools"].as_array().expect("tools must be array");
        // Built-in crate registers 19 tools.
        assert!(
            tools.len() >= 19,
            "expected at least 19 tools, got {}: {:?}",
            tools.len(),
            tools
        );
        let names: Vec<&str> = tools.iter().filter_map(|v| v.as_str()).collect();
        for expected in [
            "read_file",
            "write_file",
            "edit_file",
            "Bash",
            "ls",
            "glob",
            "grep",
            "remember",
            "recall",
            "forget",
        ] {
            assert!(
                names.contains(&expected),
                "expected tool `{expected}` in /api/tools, got: {names:?}"
            );
        }
    }

    #[tokio::test]
    async fn chat_empty_message_returns_error_json() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/chat")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"message":"   "}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = body_json(resp.into_body()).await;
        assert_eq!(json["error"], "empty message");
        assert_eq!(json["reply"], "");
    }

    #[tokio::test]
    async fn chat_stream_empty_message_returns_sse_error_event() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/chat/stream")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"message":""}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let ct = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(ct.starts_with("text/event-stream"), "got ct: {ct}");

        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8_lossy(&bytes);
        assert!(body.contains("event: error"), "got body: {body}");
        assert!(body.contains("empty message"), "got body: {body}");
    }

    #[tokio::test]
    async fn not_found_returns_404() {
        let app = build_app(make_state());
        let resp = app
            .oneshot(
                Request::builder()
                    .uri("/this/route/does/not/exist")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn health_works_under_concurrent_load() {
        // Smoke test for thread-safety: 16 parallel requests on the same Router.
        let app = build_app(make_state());
        let mut handles = Vec::new();
        for _ in 0..16 {
            let app = app.clone();
            handles.push(tokio::spawn(async move {
                app.oneshot(
                    Request::builder()
                        .uri("/api/health")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
            }));
        }
        for h in handles {
            let resp = h.await.unwrap().unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    }
}
