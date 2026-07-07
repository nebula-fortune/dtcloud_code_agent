//! Embedded webui static resource serving.
//!
//! Compile-time: `webui/dist/` is embedded into the binary via `rust-embed`.
//! Run-time: `GET /` and any unmatched non-API path fall back to `index.html`
//! for SPA routing. When no SPA dist is available (the normal case without a
//! frontend build), falls back to the inline [`INDEX_HTML`] from the serve
//! module — a minimal but functional chat interface.
//!
//! Dev mode: set `DTCODE_WEBUI_DEV=http://localhost:5173` to redirect all
//! webui requests to a Vite dev server (hot-reload).

use axum::{
    http::{header, Uri},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;
use std::sync::Mutex;
use uuid::Uuid;

/// Embedded webui SPA assets from `webui/dist/`.
///
/// `#[allow(missing)]` lets the binary compile even when the frontend has not
/// been built (the normal case). Without it `cargo build` would fail if
/// `webui/dist/` is absent.
#[derive(RustEmbed)]
#[folder = "../../webui/dist/"]
#[allow_missing = true]
pub struct WebuiAssets;

/// Serve a webui static asset or fall back to `index.html` (SPA routing).
///
/// In dev mode (`DTCODE_WEBUI_DEV` env var) all requests redirect to the
/// Vite dev server instead of serving embedded files.
pub async fn serve_webui(uri: Uri) -> Response {
    // Dev mode: redirect to Vite dev server (hot-reload).
    if let Ok(dev) = std::env::var("DTCODE_WEBUI_DEV") {
        let target = format!("{}{}", dev.trim_end_matches('/'), uri.path());
        return axum::response::Redirect::temporary(&target).into_response();
    }

    let path = uri.path();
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
            // SPA fallback: any unknown path serves index.html so the
            // frontend router can handle it.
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

// ---------------------------------------------------------------------------
// One-time token auth for the process-internal webui server
// ---------------------------------------------------------------------------

/// In-memory store for the one-time webui token.
///
/// When the TUI starts `/webui`, it generates a UUID v4 token. The browser
/// receives it as `?token=<uuid>` in the URL; the server validates it on the
/// first request and sets an HttpOnly cookie for subsequent requests.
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
}
