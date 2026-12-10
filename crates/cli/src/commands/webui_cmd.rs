//! `dtcode webui` — start a local web frontend with one-time token auth.
//!
//! This is the CLI counterpart of the TUI's `/webui` slash command. It starts
//! an HTTP server with the embedded SPA (or inline HTML fallback), generates
//! a one-time auth token, opens the browser, and blocks until Ctrl-C.
//!
//! ## Security
//!
//! Round-16 finding #1: previously the bootstrap token handoff left
//! `/api/*` unmounted from the auth middleware, so an attacker who could
//! reach the listener could `POST /api/mode {"mode":"yolo"}` and gain
//! `DangerFullAccess`. That is fixed in `commands::serve::build_app` —
//! every `/api/*` route now sits behind `webui::require_session`. Here we
//! focus on the **transport-side** hardening: default-bind to
//! `127.0.0.1`, refuse non-loopback binds without `--allow-public-bind`.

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
    allow_public_bind: bool,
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
    // X-Session-Id gets its own agent). Mirrors `serve()`——provider 走共享
    // cell（与 AppState 同一 Arc，供 /api/model/switch 热切换）。
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &crate::commands::default_system_prompt(),
    );
    let provider_cell = Arc::new(std::sync::RwLock::new(provider));
    let factory = Arc::new(crate::commands::serve::ServeAgentFactory {
        provider: Arc::clone(&provider_cell),
        registry: registry.clone(),
        config: Arc::new(config.clone()),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: setup.effective_context_window,
        auto_mode: auto || config.agent.auto_mode,
        quota_log: Arc::clone(&quota_log),
        schema_log: crate::commands::schema_metrics_log(),
        capability_candidates: setup.capability_candidates.clone(),
        capability_log: setup.capability_log.clone(),
        mcp_disclosure: setup.mcp_disclosure.clone(),
        codemode: setup.codemode.clone(),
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

    // Refuse to bind a non-loopback address unless the operator explicitly
    // confirms. The session cookie is HttpOnly + SameSite=Lax, which is
    // reasonable for localhost; binding publicly without an explicit
    // opt-in would silently expose yolo-capable endpoints to every host
    // that can route to the machine.
    let is_loopback = bind_addr.ip().is_loopback();
    if !is_loopback && !allow_public_bind {
        return Err(anyhow::anyhow!(
            "WebUI 默认仅绑定本地回环 (127.0.0.1)。绑定 {bind_addr} 会把带认证端点的 HTTP \
             服务暴露到 {bind_addr} 路由可达的所有主机,且 session cookie 在公网场景下安全 \
             性下降。如确实需要公网绑定,加 `--allow-public-bind` 标志确认。",
        ));
    }
    if !is_loopback {
        eprintln!(
            "\x1b[33m警告: WebUI 已绑定到 {bind_addr} —— 该地址非 loopback,所有路由可达的主机 \
             都可访问。考虑: 启用 TLS / 反向代理 / 防火墙白名单。\x1b[0m"
        );
    }

    let state = crate::commands::serve::AppState {
        manager,
        registry,
        config: Arc::new(config),
        modes: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        watch: Arc::new(tokio::sync::Mutex::new(None)),
        provider: provider_cell,
        home_override: None,
        codemode: setup.codemode.clone(),
    };
    let app = crate::commands::serve::build_app(state);

    // Bind and start serving.
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let serve_url = format!("http://{bind_addr}/?token={token}");

    eprintln!("\x1b[1mDTCode WebUI\x1b[0m");
    eprintln!("  监听:   \x1b[33mhttp://{bind_addr}\x1b[0m");
    eprintln!("  打开:   \x1b[1;36m{serve_url}\x1b[0m");
    if !is_loopback {
        eprintln!("  \x1b[33m!!! 已公开绑定 — 加防火墙/TLS !!!\x1b[0m");
    }
    eprintln!("  停止:   按 Ctrl-C\n");

    // Open the browser (against the actual bound address; for non-loopback
    // binds the user is on a remote machine and the open-browser is a
    // no-op signal at best).
    // 设 `DTCODE_NO_OPEN_BROWSER=1` 可跳过自动开浏览器（CI / 无头环境 /
    // 想自己复制 URL 到指定浏览器的场景）。一次性 bootstrap token 会被
    // 自动打开的浏览器抢先消费，导致手动在另一浏览器粘贴该 token 时
    // 得到 401——跳过自动打开可避免这个竞争。
    let skip_browser = std::env::var_os("DTCODE_NO_OPEN_BROWSER")
        .map(|v| v == "1" || v == "true")
        .unwrap_or(false);
    if is_loopback && !skip_browser {
        webui::open_browser(&serve_url);
    } else if skip_browser {
        eprintln!("  (跳过自动打开浏览器 — DTCODE_NO_OPEN_BROWSER 已设)");
    } else {
        eprintln!(
            "  (跳过自动打开浏览器 — 非 loopback 绑定通常代表远程/容器环境,无法可靠启动浏览器)"
        );
    }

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
