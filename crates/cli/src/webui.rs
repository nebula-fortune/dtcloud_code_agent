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
};
use rust_embed::RustEmbed;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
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
    *WEBUI_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(token.clone());
    token
}

/// Clear the current token (used on `/webui stop`).
pub fn clear_token() {
    *WEBUI_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Check whether a given token value is valid.
pub fn is_valid_token(token: &str) -> bool {
    WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_deref()
        .is_some_and(|stored| stored == token)
}

/// Consume (invalidate) the current token so it can't be reused.
pub fn consume_token() {
    *WEBUI_TOKEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

// ---------------------------------------------------------------------------
// Per-session turn cancellation (for the SSE streaming chat handler)
// ---------------------------------------------------------------------------

/// Per-session running-turn handles. Keyed by session_id: each session can have
/// one in-flight turn; a new turn on a session aborts that session's previous
/// turn. Other sessions are untouched — this is what lets different sessions
/// run concurrently while each serializes internally.
static TURNS: LazyLock<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Record a new turn for `session_id`, aborting any previous turn for THAT
/// session only (other sessions keep running).
pub fn set_turn(session_id: &str, handle: tokio::task::JoinHandle<()>) {
    let mut guard = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = guard.remove(session_id) {
        old.abort();
    }
    guard.insert(session_id.to_string(), handle);
}

/// Clear a session's turn handle (called when its turn completes).
pub fn clear_turn(session_id: &str) {
    TURNS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id);
}

/// Abort the in-flight turn for `session_id`, if any (used by /api/chat/cancel).
pub fn abort_turn(session_id: &str) {
    if let Some(handle) = TURNS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(session_id)
    {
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
    WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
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
            let cookie = format!("{WEBUI_COOKIE}={token_str}; HttpOnly; SameSite=Lax; Path=/");
            consume_token();
            return ([(header::SET_COOKIE, cookie.as_str())], Redirect::to("/")).into_response();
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
pub async fn webui_assets(headers: HeaderMap, uri: Uri) -> Response {
    // Standalone mode: serve without auth.
    if !auth_required() {
        return serve_html_or_assets(uri.path()).await;
    }
    if extract_token(&headers).is_none() {
        return (StatusCode::UNAUTHORIZED, "unauthorized").into_response();
    }
    serve_html_or_assets(uri.path()).await
}

/// Content-Security-Policy header value for SPA responses.
///
/// Defense-in-depth against any future XSS regression in the React app:
/// scripts/styles/images/connections must all come from the same origin.
/// The SPA's index.html loads no inline `<script>` tags, so `'self'` for
/// `script-src` is sufficient. `style-src` allows `'unsafe-inline'` because
/// many CSS-in-JS libraries (and Tailwind's runtime) inject style attributes.
const SPA_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'";

/// Static, XSS-safe error HTML returned when the SPA bundle is missing.
///
/// Deliberately contains no `<script>` tags, no inline event handlers, and
/// no unsanitized model output — it's a build-time constant. Replaces the
/// previous hand-written fallback that ran model streaming output through
/// `innerHTML`, which was a stored-XSS sink.
const SPA_MISSING_HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<title>WebUI 未构建</title>
</head>
<body>
<h1>WebUI 未构建</h1>
<p>WebUI 前端 SPA 未嵌入二进制。请在 <code>webui/</code> 目录运行 <code>npm run build</code> 后重新编译 CLI。</p>
</body>
</html>"#;

/// Serve the SPA bundle (or a safe 404 page) for a given path.
///
/// Behavior:
/// 1. Dev mode (`DTCODE_WEBUI_DEV` set) → redirect to Vite dev server.
/// 2. Path matches an embedded asset → serve it with CSP.
/// 3. Asset not found but `index.html` exists → SPA fallback for client-side
///    routing (any non-API path gets the SPA shell).
/// 4. No SPA at all → return 404 with a static, XSS-safe error page.
///
/// Crucially, we NO LONGER serve a handwritten HTML fallback that pipes
/// model output through `innerHTML`. The old fallback (`INDEX_HTML`) was a
/// stored-XSS sink: a model could emit `<img onerror=alert(1)>` inside a
/// fenced code block (which was extracted before sanitization) and have it
/// executed in the browser context. Removing the fallback eliminates that
/// entire class of bug.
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

    if let Some(content) = WebuiAssets::get(lookup) {
        let mime = mime_guess::from_path(lookup).first_or_octet_stream();
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref()),
                (header::CONTENT_SECURITY_POLICY, SPA_CSP),
            ],
            content.data,
        )
            .into_response();
    }

    // SPA client-side routing: any unknown path returns the SPA shell.
    if let Some(index) = WebuiAssets::get("index.html") {
        return (
            [
                (header::CONTENT_TYPE, "text/html"),
                (header::CONTENT_SECURITY_POLICY, SPA_CSP),
            ],
            index.data,
        )
            .into_response();
    }

    // No SPA bundle at all — return a 404 with a static, XSS-safe page.
    // No inline JS, no event handlers, no model-derived strings.
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "text/html")],
        SPA_MISSING_HTML,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_session_replace_aborts_previous_turn() {
        // A previous turn on the same session must be aborted when a new one is set.
        let done1 = Arc::new(AtomicBool::new(false));
        let d1 = done1.clone();
        let h1 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            d1.store(true, Ordering::SeqCst);
        });
        super::set_turn("s1", h1);
        // Give the scheduler a moment, then replace with a no-op handle.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let h2 = tokio::spawn(async {});
        super::set_turn("s1", h2);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !done1.load(Ordering::SeqCst),
            "previous same-session turn must have been aborted"
        );
        super::clear_turn("s1");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn abort_turn_is_session_scoped() {
        // Aborting session B must not touch session A's running turn.
        let a_done = Arc::new(AtomicBool::new(false));
        let a = a_done.clone();
        let ha = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            a.store(true, Ordering::SeqCst);
        });
        super::set_turn("A", ha);
        let hb = tokio::spawn(async {});
        super::set_turn("B", hb);
        super::abort_turn("B"); // cancel only B
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(
            a_done.load(Ordering::SeqCst),
            "session A turn must survive abort of session B"
        );
        super::clear_turn("A");
    }
}
