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
    // Load config + shared agent prelude (see `commands::setup_provider_and_registry`).
    let config = crate::commands::ensure_providers_or_guide(model_override)?;
    let setup = crate::commands::setup_provider_and_registry(
        &config,
        dtcloud_code_core::remote::active_target(),
    )
    .await?;
    let provider = setup.provider;
    let registry = setup.registry;
    let quota_log = setup.quota_log;

    // Build a per-session agent factory + pool (multi-session: each
    // X-Session-Id gets its own agent). Mirrors `serve()`.
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &crate::commands::default_system_prompt(),
    );
    let factory = Arc::new(crate::commands::serve::ServeAgentFactory {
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
    let manager = Arc::new(
        dtcloud_code_core::session_manager::SessionManager::with_max_sessions(factory, 32),
    );

    // Generate auth token (enables webui auth mode).
    let token = webui::generate_token();
    let bind_addr: std::net::SocketAddr = addr
        .unwrap_or(DEFAULT_ADDR)
        .parse()
        .map_err(|e| anyhow::anyhow!("invalid address: {e}"))?;

    let state = crate::commands::serve::AppState {
        manager,
        registry,
        config: Arc::new(config),
    };
    let app = crate::commands::serve::build_app(state);

    // Bind and start serving.
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let actual_port = listener.local_addr()?.port();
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
