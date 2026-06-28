//! Serve command: start a local web frontend for the agent.

use std::sync::Arc;
use std::net::SocketAddr;

/// Run the web server.
pub async fn serve(
    addr: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
) -> anyhow::Result<()> {
    // Load config.
    let config = reasonix_config::loader::load(None, model_override)
        .map_err(|e| anyhow::anyhow!("config load failed: {}", e))?;

    if config.providers.is_empty() {
        anyhow::bail!("No providers configured. Run `reasonix setup` first.");
    }

    // Register provider factory.
    reasonix_provider_openai::register();

    // Instantiate provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = reasonix_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = reasonix_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {}", e))?;
    let provider = Arc::from(provider);

    // Build tool registry.
    let mut registry = reasonix_core::tool::Registry::new();
    for tool in reasonix_tool_builtin::all_builtins() {
        registry.register(tool);
    }
    for tool in reasonix_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = Arc::new(registry);

    let session_id = reasonix_core::session_store::new_session_id();
    let system_prompt = reasonix_core::project_instructions::build_system_prompt(&super::default_system_prompt());
    let agent_config = reasonix_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
    };

    // Parse address.
    let addr: SocketAddr = addr.parse()
        .map_err(|e| anyhow::anyhow!("invalid address '{}': {}", addr, e))?;

    // Build the HTTP app.
    let app = build_app(provider, registry, agent_config, yolo);

    eprintln!("\x1b[1mReasonix Serve\x1b[0m — web frontend");
    eprintln!("Listening on http://{}", addr);
    eprintln!("Press Ctrl-C to stop.\n");

    // Start the server.
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}

/// Build the Axum application.
fn build_app(
    _provider: Arc<dyn reasonix_core::provider::Provider>,
    _registry: Arc<reasonix_core::tool::Registry>,
    _agent_config: reasonix_core::agent::AgentConfig,
    _yolo: bool,
) -> axum::Router {
    use axum::routing::{get, post};

    axum::Router::new()
        .route("/", get(root))
        .route("/api/health", get(health))
        .route("/api/chat", post(chat_handler))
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

async fn chat_handler(
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    axum::Json(serde_json::json!({
        "reply": format!("Echo: {}", message),
        "note": "Full agent integration coming soon"
    }))
}

static INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Reasonix</title>
<style>
  * { margin: 0; padding: 0; box-sizing: border-box; }
  body { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif; background: #1a1a2e; color: #e0e0e0; height: 100vh; display: flex; flex-direction: column; }
  header { padding: 12px 20px; background: #16213e; border-bottom: 1px solid #0f3460; display: flex; align-items: center; gap: 12px; }
  header h1 { font-size: 18px; color: #e94560; }
  #chat { flex: 1; overflow-y: auto; padding: 20px; }
  .msg { margin-bottom: 16px; padding: 12px 16px; border-radius: 8px; max-width: 80%; white-space: pre-wrap; }
  .user { background: #0f3460; margin-left: auto; }
  .assistant { background: #16213e; margin-right: auto; }
  .tool { background: #1a3a1a; margin-right: auto; font-size: 13px; color: #80c080; }
  #input-area { padding: 12px 20px; background: #16213e; border-top: 1px solid #0f3460; display: flex; gap: 8px; }
  #input { flex: 1; padding: 10px 14px; border: 1px solid #0f3460; border-radius: 6px; background: #1a1a2e; color: #e0e0e0; font-size: 14px; outline: none; }
  #input:focus { border-color: #e94560; }
  button { padding: 10px 20px; background: #e94560; color: white; border: none; border-radius: 6px; cursor: pointer; font-size: 14px; }
  button:hover { background: #c73850; }
</style>
</head>
<body>
<header><h1>Reasonix</h1><span style="color:#666">DeepSeek-native AI coding agent</span></header>
<div id="chat"></div>
<div id="input-area">
  <input id="input" type="text" placeholder="Type a message..." autofocus>
  <button onclick="send()">Send</button>
</div>
<script>
const chat = document.getElementById('chat');
const input = document.getElementById('input');
function addMsg(text, cls) {
  const d = document.createElement('div'); d.className = 'msg ' + cls; d.textContent = text;
  chat.appendChild(d); chat.scrollTop = chat.scrollHeight;
}
async function send() {
  const text = input.value.trim(); if (!text) return;
  input.value = ''; addMsg(text, 'user');
  try {
    const r = await fetch('/api/chat', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify({message:text})});
    const d = await r.json(); addMsg(d.reply || 'No response', 'assistant');
  } catch(e) { addMsg('Error: ' + e.message, 'assistant'); }
}
input.addEventListener('keydown', e => { if (e.key === 'Enter') send(); });
</script>
</body>
</html>"#;
