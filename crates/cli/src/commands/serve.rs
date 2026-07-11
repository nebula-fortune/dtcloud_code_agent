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
    auto: bool,
) -> anyhow::Result<()> {
    // Load config; if no API key is configured and we're on a TTY, guide the
    // user through entering one instead of bailing.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    // Register provider factory.
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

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
    // 档A remote workspace: attach active --remote target to Bash (SSH routing).
    let remote = dtcloud_code_core::remote::active_target();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = Arc::new(registry);

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    // Inject the vision-capability notice (mimo `system.ts` parity).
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

    // Build the agent. Approval/sandbox follow the Codex-style defaults
    // (workspace-write + untrusted). In this non-interactive web context an
    // `ask` decision DENIES (no stdin to prompt against).
    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = super::build_permission_gate(&config, yolo, approval_policy, sandbox_mode) {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(super::build_sandbox(&config, sandbox_mode));
    agent = agent.with_network_sandbox(super::build_network_sandbox(&config, sandbox_mode));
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
async fn get_mode_handler(
    _state: axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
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
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let mode_name = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    match dtcloud_code_permission::parse_mode_command(mode_name) {
        Ok(Some(preset)) => {
            let mut agent = state.agent.lock().await;
            let cwd = std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| ".".to_string());
            let sb = dtcloud_code_permission::Sandbox::from_config(
                &cwd,
                &[],
                &[],
                &[],
            );
            agent.set_sandbox(Some(std::sync::Arc::new(sb)));
            axum::Json(serde_json::json!({
                "ok": true,
                "mode": preset.name,
                "label": preset.label(),
            }))
        }
        Ok(None) => axum::Json(serde_json::json!({
            "ok": false,
            "error": format!("未知模式: {mode_name}，可用: build, plan, auto, yolo"),
        })),
        Err(e) => axum::Json(serde_json::json!({
            "ok": false,
            "error": e,
        })),
    }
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

/// Chat history handler: return the current session's message history.
async fn history_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    let agent = state.agent.lock().await;
    let session = agent.session();
    let messages: Vec<serde_json::Value> = session
        .messages()
        .iter()
        .filter(|m| {
            // Skip system and tool messages — user-facing only.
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
    let session_id = agent.session_id().to_string();
    drop(agent);
    axum::Json(serde_json::json!({
        "session_id": session_id,
        "messages": messages,
    }))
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
    let handle = tokio::spawn(async move {
        let mut agent = agent.lock().await;
        let _prev_tx = agent.swap_chunk_sender(Some(tx));
        let result = agent.run(&message).await;
        agent.swap_chunk_sender(None);
        crate::webui::clear_current_turn();
        if let Err(e) = result {
            eprintln!("\x1b[31mSSE agent error:\x1b[0m {e}");
        }
    });
    crate::webui::set_current_turn(handle);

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

    axum::response::Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}

/// Cancel the currently-running agent turn, if any.
async fn cancel_handler() -> axum::Json<serde_json::Value> {
    use crate::webui;
    webui::abort_current_turn();
    axum::Json(serde_json::json!({ "status": "cancelled" }))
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
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>DTCloud Code Agent</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; background: #1a1a2e; color: #e0e0e0; height: 100vh; display: flex; flex-direction: column; }
  header { padding: 12px 20px; background: #16213e; border-bottom: 1px solid #0f3460; display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  header h1 { font-size: 18px; color: #e94560; }
  .mode-btn { padding: 4px 12px; border: 1px solid #0f3460; border-radius: 4px; background: transparent; color: #aaa; cursor: pointer; font-size: 12px; }
  .mode-btn:hover { border-color: #e94560; color: #fff; }
  .mode-btn.active { background: #e94560; color: #fff; border-color: #e94560; }
  #mode-label { font-size: 12px; color: #666; margin-left: auto; }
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
<header><h1>DTCloud Code Agent</h1><span style="color:#666;font-size:12px">DTCloud 编码智能体</span>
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
function parseMd(text) {
  text = text.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');
  text = text.replace(/```(\w*)\n?([\s\S]*?)```/g, (_,lang,code) => '<pre><code>'+code.trimEnd()+'</code></pre>');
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
      if (type === 'text') { cur.innerHTML = parseMd(cur.textContent + data); }
      else if (type === 'tool_call') { addMsg('⚙ ' + JSON.parse(data).name, 'tool'); }
      else if (type === 'tool_result') { const j = JSON.parse(data); addMsg('  ✓ ' + j.name + (j.result ? ' — ' + j.result.slice(0,100) : ''), 'tool'); }
      else if (type === 'done') { cur.innerHTML = parseMd(cur.textContent); }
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
}
