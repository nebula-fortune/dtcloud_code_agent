//! `dtcode webui` — start a local web frontend with one-time token auth.
//!
//! This is the CLI counterpart of the TUI's `/webui` slash command. It starts
//! an HTTP server with the embedded SPA (or inline HTML fallback), generates
//! a one-time auth token, opens the browser, and blocks until Ctrl-C.

use crate::webui;
use std::sync::Arc;

/// Default bind address for the CLI webui.
const DEFAULT_ADDR: &str = "127.0.0.1:18787";

/// Run the webui command.
pub async fn webui(
    addr: Option<&str>,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    auto: bool,
) -> anyhow::Result<()> {
    // Load config.
    let config = crate::commands::ensure_providers_or_guide(model_override)?;

    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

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
    let provider: Arc<dyn dtcloud_code_core::provider::Provider> = Arc::from(provider);

    // Build tool registry.
    let mut registry = dtcloud_code_core::tool::Registry::new();
    let remote = dtcloud_code_core::remote::active_target();
    for tool in dtcloud_code_tool_builtin::all_builtins(remote) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = Arc::new(registry);

    // Build agent.
    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &crate::commands::default_system_prompt(),
    );
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
    };

    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) =
        crate::commands::build_permission_gate(&config, yolo, approval_policy, sandbox_mode)
    {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(crate::commands::build_sandbox(&config, sandbox_mode));
    agent = agent.with_network_sandbox(crate::commands::build_network_sandbox(
        &config,
        sandbox_mode,
    ));
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    let agent = Arc::new(tokio::sync::Mutex::new(agent));

    // Generate auth token (enables webui auth mode).
    let token = webui::generate_token();
    let bind_addr: std::net::SocketAddr = addr
        .unwrap_or(DEFAULT_ADDR)
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address: {e}"))?;

    let state = crate::commands::serve::AppState { agent, registry, config: std::sync::Arc::new(config) };
    let app = crate::commands::serve::build_app(state);

    // Bind and start serving.
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let actual_port = listener.local_addr().unwrap().port();
    let serve_url = format!("http://127.0.0.1:{actual_port}/?token={token}");

    eprintln!("\x1b[1mDTCloud 编程智能体 WebUI\x1b[0m");
    eprintln!("  监听:   \x1b[33mhttp://127.0.0.1:{actual_port}\x1b[0m");
    eprintln!("  打开:   \x1b[1;36m{serve_url}\x1b[0m");
    eprintln!("  停止:   按 Ctrl-C\n");

    // Open the browser.
    webui::open_browser(&serve_url);

    // Block until Ctrl-C.
    let cancel = tokio_util::sync::CancellationToken::new();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
    })?;

    // Serve until cancelled.
    tokio::select! {
        result = axum::serve(listener, app) => {
            if let Err(e) = result {
                eprintln!("\x1b[31mServer error: {e}\x1b[0m");
            }
        }
        _ = cancel.cancelled() => {
            webui::clear_token();
            eprintln!("\n已停止。");
        }
    }

    Ok(())
}
