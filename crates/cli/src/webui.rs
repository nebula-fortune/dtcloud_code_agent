//! Embedded webui static resource serving.
//!
//! Compile-time: `webui/dist/` is embedded into the binary via `rust-embed`.
//! Run-time: token handoff + auth middleware + SPA fallback routing.
//!
//! Auth flow:
//! 1. `/webui` in TUI → `generate_token()` → opens browser with `?token=<uuid>`
//! 2. `GET /?token=<uuid>` → validate → set HttpOnly cookie → redirect to `/`
//! 3. All subsequent webui requests include cookie → middleware validates
//!
//! Dev mode: set `DTCODE_WEBUI_DEV=http://localhost:5173` to redirect all
//! webui requests to a Vite dev server (hot-reload).

use axum::{
    extract::Query,
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Router,
};
use rust_embed::RustEmbed;
use std::collections::HashMap;
use std::sync::Mutex;
use uuid::Uuid;

/// Embedded webui SPA assets from `webui/dist/`.
///
/// `#[allow_missing = true]` lets the binary compile even when the frontend
/// has not been built (the normal case). Without it `cargo build` would fail
/// if `webui/dist/` is absent.
#[derive(RustEmbed)]
#[folder = "../../webui/dist/"]
#[allow_missing = true]
pub struct WebuiAssets;

// ---------------------------------------------------------------------------
// Browser opener
// ---------------------------------------------------------------------------

/// Open a URL in the user's default browser. Best-effort; silently ignores
/// failures (no browser, headless environment, etc.).
pub fn open_browser(url: &str) {
    let result = {
        #[cfg(target_os = "linux")]
        {
            std::process::Command::new("xdg-open")
                .arg(url)
                .spawn()
                .map(|_| ())
        }
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("open")
                .arg(url)
                .spawn()
                .map(|_| ())
        }
        #[cfg(target_os = "windows")]
        {
            std::process::Command::new("cmd")
                .args(["/c", "start", url])
                .spawn()
                .map(|_| ())
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        {
            Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "unsupported platform",
            ))
        }
    };
    if let Err(e) = result {
        eprintln!("[webui] could not open browser: {e}");
    }
}

// ---------------------------------------------------------------------------
// Auth: token management + cookie/bearer extraction
// ---------------------------------------------------------------------------

/// Cookie name for the webui auth token.
const WEBUI_COOKIE: &str = "dtcode_webui";

/// In-memory store for the one-time webui token.
static WEBUI_TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// Generate and store a new one-time webui token. Returns the token string.
pub fn generate_token() -> String {
    let token = Uuid::new_v4().to_string();
    *WEBUI_TOKEN.lock().unwrap() = Some(token.clone());
    token
}

/// Clear the current token (used on `/webui stop`).
pub fn clear_token() {
    *WEBUI_TOKEN.lock().unwrap() = None;
}

/// Check whether a given token value is valid.
pub fn is_valid_token(token: &str) -> bool {
    WEBUI_TOKEN
        .lock()
        .unwrap()
        .as_deref()
        .is_some_and(|stored| stored == token)
}

/// Consume (invalidate) the current token so it can't be reused.
pub fn consume_token() {
    *WEBUI_TOKEN.lock().unwrap() = None;
}

// ---------------------------------------------------------------------------
// Current turn cancellation (for the SSE streaming chat handler)
// ---------------------------------------------------------------------------

/// Handle for the currently-running agent turn, if any.
/// Set by the SSE handler when it spawns the agent task, cleared when the
/// turn completes or is cancelled. `/api/chat/cancel` triggers abort on this.
static CURRENT_TURN: Mutex<Option<tokio::task::JoinHandle<()>>> = Mutex::new(None);

/// Record a new turn handle, aborting any previously-running turn.
pub fn set_current_turn(handle: tokio::task::JoinHandle<()>) {
    let mut guard = CURRENT_TURN.lock().unwrap();
    // Abort any previous turn first.
    if let Some(old) = guard.take() {
        old.abort();
    }
    *guard = Some(handle);
}

/// Clear the current turn handle (called when the turn completes).
pub fn clear_current_turn() {
    CURRENT_TURN.lock().unwrap().take();
}

/// Abort the currently-running agent turn, if any.
pub fn abort_current_turn() {
    if let Some(handle) = CURRENT_TURN.lock().unwrap().take() {
        handle.abort();
    }
}

/// Extract the raw token string from request headers.
///
/// Checks (in order):
/// 1. `Authorization: Bearer <token>`
/// 2. `Cookie: dtcode_webui=<token>`
///
/// Returns the token value without validating it. Callers must check
/// `is_valid_token` separately.
fn extract_raw_token(headers: &HeaderMap) -> Option<String> {
    // Check Authorization header.
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        let val = auth.to_str().ok()?;
        if let Some(token) = val.strip_prefix("Bearer ") {
            return Some(token.trim().to_string());
        }
    }
    // Check Cookie header.
    if let Some(cookie) = headers.get(header::COOKIE) {
        let val = cookie.to_str().ok()?;
        for pair in val.split(';') {
            let pair = pair.trim();
            if let Some(token) = pair.strip_prefix(&format!("{WEBUI_COOKIE}=")) {
                let t = token.trim().trim_matches('"');
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

/// Extract a valid webui token from request headers (extract + validate).
fn extract_token(headers: &HeaderMap) -> Option<String> {
    let raw = extract_raw_token(headers)?;
    if is_valid_token(&raw) {
        Some(raw)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Axum routes
// ---------------------------------------------------------------------------

/// Check whether auth is required. When no token has been generated (standalone
/// `dtcode serve` mode), skip auth and serve directly.
fn auth_required() -> bool {
    WEBUI_TOKEN.lock().unwrap().is_some()
}

/// Webui root handler: token handoff + auth check + serve page.
///
/// - `GET /?token=<uuid>` → validate, set cookie, redirect to `/`
/// - Valid cookie → serve the page
/// - No valid token → 401
pub async fn webui_root(
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    // Standalone mode (no token configured): serve directly without auth.
    if !auth_required() {
        return serve_html_or_assets("/").await;
    }

    // Phase 1: token handoff via ?token= query param.
    if let Some(token_str) = query.get("token") {
        if is_valid_token(token_str) {
            // Set HttpOnly cookie and redirect to clean URL.
            let cookie = format!(
                "{WEBUI_COOKIE}={token_str}; HttpOnly; SameSite=Lax; Path=/"
            );
            consume_token();
            return (
                [(
                    header::SET_COOKIE,
                    cookie.as_str(),
                )],
                Redirect::to("/"),
            )
                .into_response();
        }
        // Invalid token — still redirect to / so the URL bar is clean.
        return Redirect::to("/").into_response();
    }

    // Phase 2: check existing cookie/bearer.
    if extract_token(&headers).is_some() {
        // Authenticated — serve the page content.
        return serve_html_or_assets("/").await;
    }

    // No valid token — 401.
    (
        StatusCode::UNAUTHORIZED,
        "Unauthorized — use /webui in the TUI to start the web interface",
    )
        .into_response()
}

/// Catch-all handler: serves webui assets (JS/CSS/images) for authenticated
/// requests, or returns 401 for unauthenticated ones.
pub async fn webui_assets(
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    // Standalone mode: serve without auth.
    if !auth_required() {
        return serve_html_or_assets(uri.path()).await;
    }
    if extract_token(&headers).is_none() {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    serve_html_or_assets(uri.path()).await
}

/// Serve the SPA or fallback HTML for a given path.
async fn serve_html_or_assets(path: &str) -> Response {
    // Dev mode: redirect to Vite dev server.
    if let Ok(dev) = std::env::var("DTCODE_WEBUI_DEV") {
        let target = format!("{}{}", dev.trim_end_matches('/'), path);
        return Redirect::temporary(&target).into_response();
    }

    let lookup = if path == "/" || path.is_empty() {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };

    match WebuiAssets::get(lookup) {
        Some(content) => {
            let mime = mime_guess::from_path(lookup).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref())], content.data).into_response()
        }
        None => {
            // SPA fallback: serve index.html for client-side routing.
            match WebuiAssets::get("index.html") {
                Some(index) => {
                    ([(header::CONTENT_TYPE, "text/html")], index.data).into_response()
                }
                None => {
                    // No SPA built — fall back to the inline HTML.
                    let html = crate::commands::serve::INDEX_HTML;
                    ([(header::CONTENT_TYPE, "text/html")], html).into_response()
                }
            }
        }
    }
}

/// Build a sub-router for webui routes (root + SPA fallback).
///
/// These routes check the auth token and serve the embedded SPA. The caller
/// should mount them under `/` (they already handle `/` and `/*path`).
#[allow(dead_code)]
pub fn webui_routes() -> Router {
    Router::new()
        .route("/", get(webui_root))
        .fallback(get(webui_assets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_tokens() {
        let t1 = generate_token();
        let t2 = generate_token();
        assert_ne!(t1, t2, "tokens must be unique");
    }

    #[test]
    fn token_round_trip_validates() {
        let t = generate_token();
        assert!(is_valid_token(&t));
    }

    #[test]
    fn token_consumed_after_use() {
        let t = generate_token();
        assert!(is_valid_token(&t));
        consume_token();
        assert!(!is_valid_token(&t));
    }

    #[test]
    fn clear_removes_token() {
        generate_token();
        clear_token();
        assert!(WEBUI_TOKEN.lock().unwrap().is_none());
    }

    #[test]
    fn wrong_token_is_invalid() {
        generate_token();
        assert!(!is_valid_token("not-the-token"));
    }

    #[test]
    fn no_token_means_invalid() {
        clear_token();
        assert!(!is_valid_token("anything"));
    }

    #[test]
    fn extract_token_from_authorization_header() {
        let t = Uuid::new_v4().to_string();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {t}").parse().unwrap(),
        );
        assert_eq!(extract_raw_token(&headers), Some(t));
    }

    #[test]
    fn extract_token_from_cookie() {
        let t = Uuid::new_v4().to_string();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{WEBUI_COOKIE}={t}").parse().unwrap(),
        );
        assert_eq!(extract_raw_token(&headers), Some(t));
    }

    #[test]
    fn extract_token_when_missing_returns_none() {
        let headers = HeaderMap::new();
        assert_eq!(extract_raw_token(&headers), None);
    }

    #[test]
    fn extract_token_with_bad_cookie_value_returns_value() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{WEBUI_COOKIE}=bad-token").parse().unwrap(),
        );
        // extract_raw_token returns the raw value regardless of validity.
        assert_eq!(extract_raw_token(&headers), Some("bad-token".to_string()));
    }
}
