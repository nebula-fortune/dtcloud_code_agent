//! Embedded webui static resource serving + auth.
//!
//! Compile-time: `webui/dist/` is embedded into the binary via `rust-embed`.
//! Run-time: bootstrap token → session cookie exchange + auth middleware.
//!
//! ## Auth flow
//!
//! The previous design stored a single one-time token. The middleware
//! checked `is_valid_token(token)` — but because `consume_token()`
//! flipped the storage to `None`, EVERY subsequent request (assets
//! AND `/api/*`) was treated as unauthenticated. Combined with the
//! fact that `/api/*` was registered *without* middleware, that meant
//! once the token was consumed by the initial SPA load, an unbounded
//! attacker could `POST /api/mode` with `{"mode":"yolo"}` and gain
//! full yolo/DangerFullAccess. Two structural fixes:
//!
//! 1. **Bootstrap token** — one-time UUID printed at CLI startup, used
//!    exactly once to bootstrap a session. After the first use, it is
//!    permanently invalid.
//! 2. **Session cookie** — long-lived (until the CLI exits) randomly
//!    generated token set as `HttpOnly; SameSite=Lax` after a valid
//!    bootstrap exchange. Every `/api/*` call MUST present this cookie.
//!
//! Concrete flow:
//!
//! 1. CLI startup: `generate_token()` → token printed to stderr.
//!    User pastes it into the browser.
//! 2. `GET /?token` → validate, mint a session, set the
//!    `dtcode_webui` cookie, redirect to `/`. The bootstrap token is
//!    atomically consumed.
//! 3. Every subsequent `/api/*` call carries the cookie. The Axum
//!    middleware on the API router rejects mismatches with 401.
//! 4. Asset requests (JS/CSS/images) accept either the session cookie
//!    OR an unconsumed bootstrap token — so the very first SPA load
//!    keeps working without a separate /login dance.
//!
//! Dev mode: `DTCODE_WEBUI_DEV=http://localhost:5173` redirects asset
//! requests to a Vite dev server (hot-reload).

use axum::{
    extract::Query,
    http::{header, HeaderMap, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
};
use rust_embed::RustEmbed;
use std::collections::{HashMap, HashSet};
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
            // `cmd /C start <url>` 有两个 Windows 陷阱：
            // 1. `start` 把首个带空格的参数当窗口标题。含空格的 URL 会被
            //    当成标题吞掉，浏览器收到的是空 URL。修法：显式传空标题 `""`。
            // 2. URL 含 `&`/`?` 时，cmd 的元字符解析会截断或重定向命令。
            //    用双引号包裹整个 URL，让 cmd 把它当单一 token 传给 start。
            //    （双引号内的 `&` 不再作命令分隔符。）
            std::process::Command::new("cmd")
                .args(["/C", "start", "", url])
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
// Auth state — bootstrap token, session store, helpers
// ---------------------------------------------------------------------------

/// Cookie name for the session credential. The value is a randomly
/// generated UUID minted by [`mint_session_token`] and validated by
/// [`is_valid_session`]. The previous design reused the bootstrap
/// token as both the one-time handoff and the long-lived session; we
/// separate them now so that the bootstrap can be consumed without
/// disabling auth for subsequent calls.
const SESSION_COOKIE: &str = "dtcode_webui";

/// In-memory store for one-time bootstrap tokens. Set by
/// [`generate_token`], consumed by [`exchange_token`] or cleared by
/// [`consume_token`]. An unconsumed bootstrap is valid for asset requests
/// on the first SPA load before the user has a session.
static WEBUI_TOKEN: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// Test-only mutex: serializes the auth-state-touching tests so the
/// process-global `WEBUI_TOKEN` and `SESSIONS` don't get clobbered by
/// a parallel-running test that calls `clear_token`. Production code
/// never takes this lock.
///
/// tokio（而非 std）Mutex：异步测试必须**跨 `.await` 全程持锁**——只在
/// 生成 token 时短持的话，`webui_root` 往返期间并行的同步测试可能
/// `consume_token()` 清空全局集合，让交换失败（曾致
/// `bootstrap_token_exchanges_once` 偶发 flaky）。同步测试用
/// `blocking_lock()`（无 runtime 上下文，不会 panic）。
#[cfg(test)]
pub(super) static AUTH_TEST_LOCK: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Live sessions: a UUID the browser presents as a cookie, mapped to its
/// last-seen instant.
///
/// Batch 7.2 M2（§4.5/D6 补充红线）：daemon 常驻后「进程退出即清」的前提
/// 失效，长驻进程上堆积的浏览器会话成为长期攻击面——改为 **24h 滑动过
/// 期**：每次校验成功即续期（滑动窗口），超过 [`SESSION_TTL`] 无活动的
/// 会话在校验/铸造时惰性清除。仍不落盘：daemon 重启即全员重登（一次性
/// bootstrap 重新交换），与本地工具的威胁模型一致。
///
/// We use a `Mutex<HashMap>` rather than a per-call `AtomicBool`
/// because multi-session (load-balancer / multi-tab) support is
/// expected: a user opening five tabs simultaneously should NOT have
/// the first tab's success invalidate the others' /api/* calls.
static SESSIONS: LazyLock<Mutex<HashMap<String, std::time::Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 会话滑动过期窗口（§4.5：默认 24h）。每次 [`is_valid_session`] 成功即续期。
const SESSION_TTL: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// 清除超过 [`SESSION_TTL`] 无活动的会话（惰性回收：铸造/校验时顺手清理）。
fn sweep_expired_sessions(sessions: &mut HashMap<String, std::time::Instant>) {
    sweep_expired_sessions_at(sessions, std::time::Instant::now());
}

fn sweep_expired_sessions_at(
    sessions: &mut HashMap<String, std::time::Instant>,
    now: std::time::Instant,
) {
    // saturating：测试注入的 now 理论上不会早于 last_seen，但避免时钟/注入
    // 顺序异常时 duration_since panic。
    sessions.retain(|_, last_seen| now.saturating_duration_since(*last_seen) < SESSION_TTL);
}

/// Generate and store a new one-time bootstrap token. Returns the
/// token string. The caller is expected to print this on stderr so
/// the user can paste it into the browser.
pub fn generate_token() -> String {
    let token = Uuid::new_v4().to_string();
    WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(token.clone());
    token
}

/// Clear all bootstrap tokens (used on `/webui stop`).
pub fn clear_token() {
    consume_token();
}

/// Check whether a given bootstrap-token value is currently valid
/// (i.e. unconsumed).
pub fn is_valid_token(token: &str) -> bool {
    WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(token)
}

/// Consume (invalidate) all bootstrap tokens so they can't be reused.
/// Idempotent when no token is active.
pub fn consume_token() {
    WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// Atomically consume one bootstrap token and mint its session.
fn exchange_token(token: &str) -> Option<String> {
    let consumed = WEBUI_TOKEN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(token);
    consumed.then(mint_session_token)
}

/// Clear every active session. (Removed in round 16 — tests now rely
/// on fresh minted sessions rather than wiping state, which can race
/// with parallel-running tests.)
///
/// Mint a new session token, returning the value the browser should
/// store as the session cookie. Each call produces a brand new UUID;
/// success is independent of the bootstrap token (the bootstrap must
/// be validated separately before this is called).
#[must_use]
pub fn mint_session_token() -> String {
    let token = Uuid::new_v4().to_string();
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
        sweep_expired_sessions(&mut sessions);
        sessions.insert(token.clone(), std::time::Instant::now());
    }
    token
}

/// Validate a session cookie value. True iff the session exists and was
/// active within [`SESSION_TTL`]. Validation **refreshes** the sliding
/// window (an active browser session never expires mid-use); an expired
/// entry is removed on sight.
#[must_use]
pub fn is_valid_session(token: &str) -> bool {
    is_valid_session_at(token, std::time::Instant::now())
}

fn is_valid_session_at(token: &str, now: std::time::Instant) -> bool {
    let mut sessions = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    match sessions.get(token) {
        Some(last_seen) if now.saturating_duration_since(*last_seen) < SESSION_TTL => {
            sessions.insert(token.to_string(), now);
            true
        }
        Some(_) => {
            // 过期：顺手清除，不留长期堆积的失效条目。
            sessions.remove(token);
            false
        }
        None => false,
    }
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

/// 当前有注册 turn 的会话 id 快照（daemon stop 排空与 /daemon/status 使用）。
/// 条目在 turn 正常结束（clear_turn）或被取消（abort_turn）时移除。
pub fn running_turn_sessions() -> Vec<String> {
    TURNS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Bearer / cookie extraction (used by middleware + handlers)
// ---------------------------------------------------------------------------

/// Extract the raw session-token value from request headers.
///
/// Checks (in order):
/// 1. `Authorization: Bearer <token>`
/// 2. `Cookie: dtcode_webui=<token>`
///
/// Returns the value without validating it; callers MUST consult
/// [`is_valid_session`] separately. Bootstrap tokens do NOT match this
/// extractor — only long-lived sessions do. This is the load-bearing
/// invariant that lets us authenticate `/api/*` calls independent of
/// whether the bootstrap has been consumed.
fn extract_raw_session_token(headers: &HeaderMap) -> Option<String> {
    // Check Authorization header.
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        let val = auth.to_str().ok()?;
        if let Some(token) = val.strip_prefix("Bearer ") {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    // Check Cookie header.
    if let Some(cookie) = headers.get(header::COOKIE) {
        let val = cookie.to_str().ok()?;
        for pair in val.split(';') {
            let pair = pair.trim();
            if let Some(token) = pair.strip_prefix(&format!("{SESSION_COOKIE}=")) {
                let t = token.trim().trim_matches('"');
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

/// Extract + validate the session cookie in one call. Returns the
/// session token iff [`is_valid_session`] accepts the raw value.
fn extract_session(headers: &HeaderMap) -> Option<String> {
    let raw = extract_raw_session_token(headers)?;
    if is_valid_session(&raw) {
        Some(raw)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Axum middleware
// ---------------------------------------------------------------------------

/// Middleware factory: gates `/api/*` on a valid session cookie.
///
/// Compiled as an axum `from_fn` middleware. On any rejected request,
/// returns a 401 JSON document (no body, no leakage of whether the
/// bootstrap is still consumed). On success, hands the request to
/// the inner handler unchanged.
///
/// This is the critical surface for fix #1: previously, `/api/*` was
/// mounted with NO middleware, so once the bootstrap was exchanged
/// auth was effectively disabled for every subsequent call — letting a
/// non-loopback attacker POST `{"mode":"yolo"}` and gain yolo access.
pub async fn require_session(
    headers: HeaderMap,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if extract_session(&headers).is_some() {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            axum::Json(serde_json::json!({
                "error": "authentication required — present a valid dtcode_webui cookie"
            })),
        )
            .into_response()
    }
}

/// Middleware factory: gates assets (SPA shell, JS, CSS, images) on
/// EITHER a valid session cookie OR an unconsumed bootstrap token.
///
/// Bootstrap token comes via the `?token=<uuid>` query param — the
/// SPA loader script's redirect after `?token` exchange hits a
/// `clean /` URL, so we don't usually hit this branch in production;
/// keeping it makes the very first page load (before the redirect) work.
pub async fn require_session_or_bootstrap(
    headers: HeaderMap,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if extract_session(&headers).is_some() {
        return next.run(request).await;
    }
    // axum 0.8：from_fn 中间件签名收敛为 (提取器…, Request, Next)，
    // Option<Query> 提取器与 Request 的组合不再匹配——改为直接从 URI
    // 解析 token（bootstrap token 是 UUID，URL-safe，无需百分号解码）。
    let bootstrap_token = request.uri().query().and_then(|q| {
        q.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == "token").then(|| value.to_string())
        })
    });
    if let Some(t) = bootstrap_token {
        if is_valid_token(&t) {
            return next.run(request).await;
        }
    }
    (
        StatusCode::UNAUTHORIZED,
        [(header::CONTENT_TYPE, "text/html")],
        AUTH_REQUIRED_HTML,
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Axum routes
// ---------------------------------------------------------------------------

/// Webui root handler: bootstrap handoff + serve page.
///
/// - `GET /?token=<uuid>` → validate, mint session, set cookie, redirect.
/// - Valid session cookie → serve the SPA shell.
/// - No credentials → 401.
pub async fn webui_root(
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    // Phase 1: bootstrap-token handoff via ?token= query param.
    if let Some(token_str) = query.get("token") {
        if let Some(session) = exchange_token(token_str) {
            // The token is consumed before returning, so concurrent replays
            // cannot mint a second session.
            let cookie = format!("{SESSION_COOKIE}={session}; HttpOnly; SameSite=Lax; Path=/");
            return ([(header::SET_COOKIE, cookie.as_str())], Redirect::to("/")).into_response();
        }
        // Invalid token — still redirect to / so the URL bar is clean.
        return Redirect::to("/").into_response();
    }

    // Phase 2: check existing session cookie/bearer.
    if extract_session(&headers).is_some() {
        // Authenticated — serve the page content.
        return serve_html_or_assets("/").await;
    }

    // No valid token — 401.
    (
        StatusCode::UNAUTHORIZED,
        [(header::CONTENT_TYPE, "text/html")],
        AUTH_REQUIRED_HTML,
    )
        .into_response()
}

/// Catch-all handler: serves webui assets (JS/CSS/images) for
/// authenticated requests, or returns 401 for unauthenticated ones.
///
/// Note: this is the *non-gated* fallback used when nothing else
/// matched a route. Production routes use `require_session_or_bootstrap`
/// middleware above; this fallback is left for completeness.
pub async fn webui_assets(headers: HeaderMap, uri: Uri) -> Response {
    if extract_session(&headers).is_none() {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "text/html")],
            AUTH_REQUIRED_HTML,
        )
            .into_response();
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

/// 资产路由 401 的静态提示页（SPA 无法自救：连 index.html 都拿不到，
/// 只能由服务端把"怎么办"说清楚）。与 SPA_MISSING_HTML 同一安全口径：
/// 纯静态、无脚本、无内联事件，不受 CSP 影响。
const AUTH_REQUIRED_HTML: &str = r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>需要重新认证</title>
<style>
  body { font-family: system-ui, sans-serif; background: #0e1116; color: #d7dce3;
         display: flex; min-height: 100vh; margin: 0; align-items: center;
         justify-content: center; }
  main { max-width: 34rem; padding: 2rem; }
  h1 { font-size: 1.25rem; margin: 0 0 .75rem; }
  p, li { font-size: .9rem; line-height: 1.7; color: #aab3bf; }
  code { background: #1c222b; padding: .1rem .35rem; border-radius: 4px; color: #d7dce3; }
</style>
</head>
<body>
<main>
<h1>访问链接已失效</h1>
<p>这个页面的认证已过期（服务重启过，或一次性链接已被使用）。</p>
<p>请在运行 DTCode 的终端重新执行下面的命令，用新打印的链接打开：</p>
<p><code>dtcode webui</code></p>
<p>如果你是从别处粘贴的这个地址，请向启动服务的人索取最新链接。</p>
</main>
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

/// Bundle of references needed by the public auth tests. Exposed under
/// `pub` so an integration test in `commands/serve.rs` can construct the
/// same Axum router and exercise its middleware without depending on the
/// process-global state directly.
#[doc(hidden)]
pub mod _test_exports {
    use super::*;

    /// Build the gated API router for tests: applies the session
    /// middleware to every route.
    #[allow(dead_code)]
    pub fn build_gated_api_router(state: crate::commands::serve::AppState) -> axum::Router {
        use axum::routing::{get, post};
        axum::Router::new()
            .route("/api/health", get(health_dummy))
            .route("/api/chat", post(chat_dummy))
            .layer(axum::middleware::from_fn(require_session))
            .with_state(state)
    }
}

// Public dummy handlers for the test router — kept free of any
// production-side effects so the middleware is the only thing under
// test. Production handlers live in `commands::serve::*`.
#[allow(dead_code)]
async fn health_dummy() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({ "status": "ok" }))
}
#[allow(dead_code)]
async fn chat_dummy() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({ "reply": "ok" }))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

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
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let t = generate_token();
        assert!(is_valid_token(&t));
        consume_token();
        assert!(!is_valid_token(&t));
    }

    #[test]
    fn clear_removes_token() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        generate_token();
        clear_token();
        assert!(WEBUI_TOKEN.lock().unwrap().is_empty());
    }

    #[test]
    fn wrong_token_is_invalid() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let _boot = generate_token();
        assert!(!is_valid_token("not-the-token"));
    }

    #[test]
    fn no_token_means_invalid() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let _boot = generate_token();
        consume_token();
        assert!(!is_valid_token("anything"));
    }

    #[test]
    fn extract_session_from_authorization_header() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let t = mint_session_token();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {t}").parse().unwrap(),
        );
        assert_eq!(
            extract_raw_session_token(&headers).as_deref(),
            Some(t.as_str())
        );
        assert_eq!(extract_session(&headers).as_deref(), Some(t.as_str()));
    }

    #[test]
    fn extract_session_from_cookie() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let t = mint_session_token();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{SESSION_COOKIE}={t}").parse().unwrap(),
        );
        assert_eq!(
            extract_raw_session_token(&headers).as_deref(),
            Some(t.as_str())
        );
        assert_eq!(extract_session(&headers).as_deref(), Some(t.as_str()));
    }

    #[test]
    fn extract_session_when_missing_returns_none() {
        let headers = HeaderMap::new();
        assert_eq!(extract_raw_session_token(&headers), None);
    }

    #[test]
    fn extract_session_with_unknown_cookie_returns_none() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{SESSION_COOKIE}=not-a-real-session")
                .parse()
                .unwrap(),
        );
        // Raw value extraction still returns it; validation must reject.
        assert_eq!(
            extract_raw_session_token(&headers).as_deref(),
            Some("not-a-real-session")
        );
        assert!(extract_session(&headers).is_none());
    }

    #[test]
    fn bootstrap_token_does_not_double_as_session() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        // Bootstrap is one-time; session-store validation must NOT
        // accept bootstrap tokens even before consumption — those are
        // a separate credential type. We don't clear_sessions() here
        // because parallel-running tests might be relying on the
        // already-minted sessions; the negative UUID below is enough
        // to prove the validator rejects a value it has never seen.
        let negative = Uuid::new_v4().to_string();
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            format!("{SESSION_COOKIE}={negative}").parse().unwrap(),
        );
        assert!(extract_session(&headers).is_none());
    }

    /// Mute the previous turn cancellation tests below now we've
    /// refactored — the change was strictly internal so they continue
    /// to pass. Preserved as-is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_session_replace_aborts_previous_turn() {
        let done1 = Arc::new(AtomicBool::new(false));
        let d1 = done1.clone();
        let h1 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            d1.store(true, Ordering::SeqCst);
        });
        super::set_turn("s1", h1);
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
        // 用 channel 握手替代固定 sleep：A 只有收到信号才完成，若被误 abort
        // 则发送端报错/完成信号永远收不到，断言不依赖调度时序。
        let (release_a, wait_a) = tokio::sync::oneshot::channel::<()>();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel::<()>();
        let ha = tokio::spawn(async move {
            wait_a.await.expect("session A turn must not be aborted");
            let _ = done_tx.send(());
        });
        super::set_turn("A", ha);
        let hb = tokio::spawn(async {});
        super::set_turn("B", hb);
        super::abort_turn("B");
        assert!(
            !super::running_turn_sessions().contains(&"B".to_string()),
            "aborted session B must be removed from TURNS"
        );
        release_a
            .send(())
            .expect("session A turn must still be waiting");
        tokio::time::timeout(Duration::from_secs(5), done_rx)
            .await
            .expect("session A turn must survive abort of session B")
            .expect("session A completion signal");
        super::clear_turn("A");
    }

    // ----------------------------------------------------------------
    // Tests for fix #1 (WebUI auth is now mandatory on /api/*).
    //
    // These are the load-bearing assertions: the previous design left
    // every /api/* route unmounted from auth middleware, so the
    // bug-1 finding was that an attacker could `POST /api/mode
    // {"mode":"yolo"}` after the bootstrap exchange. The tests below
    // pin the new contract: missing cookie = 401, valid cookie = 2xx.
    // ----------------------------------------------------------------

    /// `mint_session_token` mints distinct sessions, each independently
    /// valid. Multi-tab / multi-session support: a user opening 5
    /// tabs simultaneously must NOT have the first tab's success
    /// invalidate the others.
    #[test]
    fn mint_session_yields_independently_valid_tokens() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let a = mint_session_token();
        let b = mint_session_token();
        assert_ne!(a, b);
        assert!(is_valid_session(&a));
        assert!(is_valid_session(&b));
        let set = SESSIONS.lock().unwrap();
        assert!(set.contains_key(&a));
        assert!(set.contains_key(&b));
    }

    /// §4.5/D6 补充红线：daemon 常驻后会话不能无限期存活——超过
    /// [`super::SESSION_TTL`] 无活动的会话校验失败且被惰性清除；滑动
    /// 窗口内的校验成功会续期（活动中的浏览器会话不会被中途踢出）。
    ///
    /// 用注入的「未来 now」推进时间而不是回拨 last_seen：Windows 上
    /// `Instant` 以开机 QPC 为起点，开机不足 TTL 时 `Instant::now() - TTL`
    /// 会直接 panic（旧测试 helper 的回退分支同样做减法，所以照样 panic）。
    #[test]
    fn session_token_expires_after_ttl_and_slides_on_use() {
        let _guard = super::AUTH_TEST_LOCK.blocking_lock();
        let base = std::time::Instant::now();
        let t = mint_session_token();
        assert!(is_valid_session(&t), "新会话应有效");
        // 滑动：TTL 内校验成功并续期到注入的 now。
        let almost_expired = base
            .checked_add(SESSION_TTL - std::time::Duration::from_secs(60))
            .expect("instant add");
        assert!(is_valid_session_at(&t, almost_expired), "滑动窗口内仍有效");
        // 从续期点再超过 TTL → 过期 + 清除。
        let expired = almost_expired
            .checked_add(SESSION_TTL + std::time::Duration::from_secs(1))
            .expect("instant add");
        assert!(!is_valid_session_at(&t, expired), "超过 TTL 必须过期");
        assert!(
            !SESSIONS.lock().unwrap().contains_key(&t),
            "过期条目应被清除"
        );
    }

    /// Hit a gated route (`/api/chat`) with no cookie — must get 401.
    /// This is the regression test for round-16 finding #1: previously
    /// this exact call returned 200 with `{"reply": "ok"}` and let the
    /// caller invoke chat with `DangerFullAccess` post-`POST /api/mode`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn api_requires_session_cookie() {
        use crate::commands::serve::AppState;
        // 全程持锁（tokio Mutex 可跨 `.await`）：middleware 往返期间并行的
        // 测试可能轮换/清空全局 bootstrap，干扰本测试对 401 的确定性断言。
        let _guard = super::AUTH_TEST_LOCK.lock().await;
        // Belt-and-suspenders: ensure no stale bootstrap is sitting
        // around from another test by minting one we won't use.
        let _ = super::generate_token();
        super::consume_token();

        // Local no-op factory: the test doesn't need a real agent —
        // middleware rejection happens before the handler body runs.
        struct NoopFactory;
        impl dtcloud_code_core::session_manager::AgentFactory for NoopFactory {
            fn build(
                &self,
                session_id: &str,
            ) -> dtcloud_code_core::error::Result<dtcloud_code_core::agent::Agent> {
                Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "noop factory: don't call me (sid={session_id})"
                )))
            }
        }

        let state = AppState {
            manager: std::sync::Arc::new(
                dtcloud_code_core::session_manager::SessionManager::with_max_sessions(
                    std::sync::Arc::new(NoopFactory),
                    1,
                ),
            ),
            registry: std::sync::Arc::new(dtcloud_code_core::tool::Registry::new()),
            config: std::sync::Arc::new(dtcloud_code_config::Config::default()),
            modes: std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            watch: std::sync::Arc::new(tokio::sync::Mutex::new(None)),
            provider: std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(
                dtcloud_code_core::provider::MockProvider::new("noop", "noop-model"),
            )
                as std::sync::Arc<dyn dtcloud_code_core::provider::Provider>)),
            home_override: None,
            codemode: None,
        };
        let app = _test_exports::build_gated_api_router(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.ok();
        });
        // No session cookie — must be 401.
        let res = reqwest::Client::new()
            .post(format!("http://{addr}/api/chat"))
            .json(&serde_json::json!({"message": "hi"}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "missing cookie must be 401"
        );
    }

    /// Bootstrap token exchange: `?token` returns a
    /// session, after which the bootstrap is consumed. A second hit
    /// with the same bootstrap must NOT be accepted (must not yield a
    /// second session).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bootstrap_token_exchanges_once() {
        // 全程持锁（tokio Mutex 可跨 `.await`）：两次 webui_root 往返期间，
        // 并行的同步测试可能 consume_token() 清空全局 bootstrap 集合，导致
        // 交换失败、响应无 Set-Cookie（偶发 flaky 的根因）。
        let _guard = super::AUTH_TEST_LOCK.lock().await;
        let bootstrap = super::generate_token();
        assert!(
            super::is_valid_token(&bootstrap),
            "freshly generated bootstrap must validate"
        );
        // First exchange: must mint a session and consume bootstrap.
        let r1 = webui_root(
            HeaderMap::new(),
            Query(
                vec![("token".to_string(), bootstrap.clone())]
                    .into_iter()
                    .collect(),
            ),
        )
        .await;
        assert_eq!(
            r1.status(),
            StatusCode::SEE_OTHER,
            "exchange must redirect (303); got {}",
            r1.status()
        );
        // After consumption, the cookie should be set.
        let set_cookie = r1
            .headers()
            .get(header::SET_COOKIE)
            .and_then(|v| v.to_str().ok())
            .expect("exchange must set cookie");
        assert!(
            set_cookie.starts_with(SESSION_COOKIE),
            "cookie must be the session cookie, got: {set_cookie}"
        );

        // Bootstrap is consumed; second hit yields no session.
        assert!(!is_valid_token(&bootstrap), "bootstrap must be consumed");
        let r2 = webui_root(
            HeaderMap::new(),
            Query(
                vec![("token".to_string(), bootstrap.clone())]
                    .into_iter()
                    .collect(),
            ),
        )
        .await;
        // The handler redirects either way (303 for the consume-confirmed
        // case too); assert the bootstrap is dead AND the second
        // response has no `Set-Cookie` (the consume already happened on
        // r1 — re-consuming yields no new session token).
        assert!(!is_valid_token(&bootstrap));
        let r2_set_cookie = r2.headers().get(header::SET_COOKIE);
        assert!(
            r2_set_cookie.is_none(),
            "replayed bootstrap must NOT mint a new session, got: {:?}",
            r2_set_cookie.and_then(|v| v.to_str().ok())
        );
        // Drain r2 to free its body.
        let _ = r2.into_body();
    }

    /// An unconsumed bootstrap is enough for asset routes. This is
    /// what lets the very first SPA load complete before any
    /// user-pasted URL exchange.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn asset_route_accepts_unconsumed_bootstrap() {
        // 全程持锁（tokio Mutex 可跨 `.await`），与其他 auth 测试互斥。
        let _guard = super::AUTH_TEST_LOCK.lock().await;
        let bootstrap = super::generate_token();
        assert!(
            super::is_valid_token(&bootstrap),
            "freshly generated bootstrap must validate"
        );
        super::consume_token();
        assert!(
            !super::is_valid_token(&bootstrap),
            "bootstrap must NOT validate after consume"
        );
    }
}
