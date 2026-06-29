//! `dtcloud-code login` / `dtcloud-code logout` — OAuth2 Authorization Code flow.
//!
//! Flow:
//! 1. Bind a local callback HTTP server on 127.0.0.1 (ephemeral port, or
//!    the user-supplied `--port`).
//! 2. Build the authorize URL with `client_id`, `redirect_uri=http://127.0.0.1:<port>/callback`,
//!    `response_type=code`, `scope`, and a random `state`.
//! 3. Open the user's browser to that URL (best-effort; fall back to
//!    printing the URL if no GUI/browser is available).
//! 4. The issuer redirects back to `/callback?code=...&state=...`. The
//!    local server validates `state`, captures `code`, returns a tiny
//!    success page, and shuts down.
//! 5. POST the code to the token endpoint (`grant_type=authorization_code`)
//!    to exchange it for an access token.
//! 6. Persist the token to `~/.dtcloud-code/auth.json` via `dtcloud_code_core::auth`.
//!
//! Credentials resolution order for client_id/secret:
//!   CLI flag > env var (`<ISSUER>_CLIENT_ID` / `<ISSUER>_CLIENT_SECRET`)
//!   > built-in issuer defaults (none shipped — user must supply).

use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex};

/// Per-issuer OAuth endpoints and defaults.
#[derive(Clone)]
struct IssuerConfig {
    /// Human-readable name.
    name: String,
    /// `https://…/authorize`.
    authorize_url: String,
    /// `https://…/token`.
    token_url: String,
    /// Space-joined scopes.
    scope: String,
    /// Env var holding the client id (uppercase issuer prefix).
    client_id_env: String,
    /// Env var holding the client secret.
    client_secret_env: String,
}

/// Resolve issuer endpoints. Currently only `atomgit` is wired; unknown
/// issuers are rejected.
fn issuer_config(issuer: &str) -> anyhow::Result<IssuerConfig> {
    let upper = issuer.to_uppercase();
    match issuer {
        "atomgit" => Ok(IssuerConfig {
            name: "atomgit".into(),
            authorize_url: "https://atomgit.com/login/oauth/authorize".into(),
            token_url: "https://atomgit.com/login/oauth/token".into(),
            scope: "repo user".into(),
            client_id_env: format!("{}_CLIENT_ID", upper),
            client_secret_env: format!("{}_CLIENT_SECRET", upper),
        }),
        other => anyhow::bail!(
            "unknown issuer '{}'. Supported: atomgit. (Reach out if you want another wired in.)",
            other
        ),
    }
}

/// Resolve a credential: flag > env var. Empty/missing → None.
fn resolve_credential(flag: Option<String>, env_var: &str) -> Option<String> {
    flag.or_else(|| std::env::var(env_var).ok()).filter(|s| !s.is_empty())
}

/// Run the login flow.
pub async fn login(
    issuer: &str,
    client_id_flag: Option<String>,
    client_secret_flag: Option<String>,
    port: Option<u16>,
) -> anyhow::Result<()> {
    let cfg = issuer_config(issuer)?;

    let client_id = resolve_credential(client_id_flag, &cfg.client_id_env).ok_or_else(|| {
        anyhow::anyhow!(
            "missing client id. Set --client-id or export {}=...",
            cfg.client_id_env
        )
    })?;
    let client_secret = resolve_credential(client_secret_flag, &cfg.client_secret_env)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "missing client secret. Set --client-secret or export {}=...",
                cfg.client_secret_env
            )
        })?;

    // 1. Bind the callback server on an ephemeral (or user) port.
    let bind_addr: SocketAddr = match port {
        Some(p) => format!("127.0.0.1:{}", p).parse()?,
        None => "127.0.0.1:0".parse()?,
    };
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    let local_port = listener.local_addr()?.port();
    let redirect_uri = format!("http://127.0.0.1:{}/callback", local_port);

    // 2. Build the authorize URL with a random state.
    let state = random_state();
    let authorize_url = format!(
        "{}?client_id={}&redirect_uri={}&response_type=code&scope={}&state={}",
        cfg.authorize_url,
        urlencode(&client_id),
        urlencode(&redirect_uri),
        urlencode(&cfg.scope),
        urlencode(&state),
    );

    // 3. Channel to receive the code from the callback handler.
    let (code_tx, code_rx) = oneshot::channel::<Result<(String, String), String>>();
    let code_tx = Arc::new(Mutex::new(Some(code_tx)));
    let expected_state = state.clone();

    let app = axum::Router::new()
        .route(
            "/callback",
            axum::routing::get(move |q: axum::extract::Query<CallbackQuery>| {
                let code_tx = code_tx.clone();
                let expected_state = expected_state.clone();
                async move { handle_callback(q, code_tx, expected_state).await }
            }),
        );

    eprintln!("\x1b[1mDtcloudCode login — {}\x1b[0m", cfg.name);
    eprintln!("Callback listening on http://127.0.0.1:{}", local_port);

    // 4. Open the browser (best-effort). If we can't, print the URL.
    if !open_browser(&authorize_url) {
        eprintln!("\n\x1b[33mCould not open a browser automatically.\x1b[0m");
        eprintln!("Open this URL manually to authorize:\n");
        eprintln!("  {}\n", authorize_url);
    } else {
        eprintln!("Opened your browser to authorize. Waiting for callback…");
    }

    // 5. Serve the callback until we get the code (or the listener fails).
    let server = axum::serve(listener, app);
    let serve_fut = tokio::spawn(async move { server.await });

    // Wait for the callback to deliver the code.
    let (code, returned_state) = match code_rx.await {
        Ok(Ok((c, s))) => (c, s),
        Ok(Err(e)) => anyhow::bail!("authorization callback failed: {}", e),
        Err(_) => anyhow::bail!("authorization callback dropped before delivering a code"),
    };

    // Stop serving once we have the code.
    serve_fut.abort();

    // Validate state.
    if returned_state != state {
        anyhow::bail!("oauth state mismatch — possible CSRF. Aborting.");
    }

    eprintln!("\n\x1b[32m✓ Received authorization code. Exchanging for token…\x1b[0m");

    // 6. Exchange the code for an access token.
    let token = exchange_code(&cfg.token_url, &client_id, &client_secret, &code, &redirect_uri)
        .await?;

    let token = dtcloud_code_core::auth::AuthToken {
        issuer: cfg.name.clone(),
        access_token: token.access_token,
        refresh_token: token.refresh_token,
        token_type: token.token_type.unwrap_or_else(|| "Bearer".to_string()),
        scope: token.scope.unwrap_or_else(|| cfg.scope.clone()),
        expires_in: token.expires_in.unwrap_or(0),
        stored_at: dtcloud_code_core::auth::now_secs(),
    };

    dtcloud_code_core::auth::save_token(token.clone())?;

    eprintln!("\n\x1b[32m✓ Logged in as {}.\x1b[0m", cfg.name);
    eprintln!("  Token stored at ~/.dtcloud-code/auth.json (chmod 600).");
    if !token.scope.is_empty() {
        eprintln!("  scopes: {}", token.scope);
    }
    if token.expires_in > 0 {
        eprintln!("  expires in: {}s", token.expires_in);
    }
    Ok(())
}

/// Logout: drop the stored token for the issuer.
pub fn logout(issuer: &str) -> anyhow::Result<()> {
    let removed = dtcloud_code_core::auth::remove_token(issuer)?;
    if removed {
        eprintln!("\x1b[32m✓ Logged out of {}.\x1b[0m", issuer);
    } else {
        eprintln!("No stored token for '{}'. Nothing to log out.", issuer);
    }
    Ok(())
}

/// Query params on the callback URL.
#[derive(serde::Deserialize)]
struct CallbackQuery {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    state: Option<String>,
    /// Issuers put errors here when authorization fails.
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

/// Handle the `/callback` hit. Validates state, captures code (or error),
/// returns a tiny HTML page to the browser, and signals the waiting login.
async fn handle_callback(
    q: axum::extract::Query<CallbackQuery>,
    code_tx: Arc<Mutex<Option<oneshot::Sender<Result<(String, String), String>>>>>,
    expected_state: String,
) -> axum::response::Html<String> {
    let (body, signal) = if let Some(err) = &q.error {
        let desc = q.error_description.clone().unwrap_or_default();
        let html = format!(
            "<html><body><h2>Authorization failed</h2><p>{}: {}</p><p>You can close this tab.</p></body></html>",
            html_escape(err),
            html_escape(&desc)
        );
        (html, Err(format!("issuer error: {} — {}", err, desc)))
    } else if let (Some(code), Some(state)) = (q.code.clone(), q.state.clone()) {
        if state != expected_state {
            let html = "<html><body><h2>State mismatch</h2><p>CSRF check failed. Aborting.</p></body></html>".to_string();
            (html, Err("state mismatch".to_string()))
        } else {
            let html = "<html><body><h2>Authorized ✓</h2><p>You can close this tab and return to DtcloudCode.</p></body></html>".to_string();
            (html, Ok((code, state)))
        }
    } else {
        let html = "<html><body><h2>Missing code</h2><p>The callback did not include an authorization code.</p></body></html>".to_string();
        (html, Err("missing code or state".to_string()))
    };

    // Deliver the result to the waiting login (one-shot; ignore if already gone).
    if let Some(tx) = code_tx.lock().await.take() {
        let _ = tx.send(signal);
    }

    axum::response::Html(body)
}

/// Token endpoint response shape.
#[derive(serde::Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// POST the authorization code to the token endpoint.
async fn exchange_code(
    token_url: &str,
    client_id: &str,
    client_secret: &str,
    code: &str,
    redirect_uri: &str,
) -> anyhow::Result<TokenResponse> {
    let client = reqwest::Client::new();
    let resp = client
        .post(token_url)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("redirect_uri", redirect_uri),
        ])
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("token exchange request failed: {}", e))?;

    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        anyhow::bail!("token exchange failed ({}): {}", status, text);
    }

    serde_json::from_str::<TokenResponse>(&text)
        .map_err(|e| anyhow::anyhow!("could not parse token response: {} — body: {}", e, text))
}

/// Open a URL in the user's default browser. Returns false if no GUI/browser
/// is available (headless, SSH, etc.). Cross-platform dispatch.
fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let cmd = ("open", vec![url]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let cmd = ("xdg-open", vec![url]);
    #[cfg(target_os = "windows")]
    let cmd = ("cmd", vec!["/C", "start", "", url]);

    #[cfg(unix)]
    {
        match std::process::Command::new(cmd.0).args(&cmd.1).spawn() {
            Ok(_) => true,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        match std::process::Command::new(cmd.0).args(&cmd.1).spawn() {
            Ok(_) => true,
            Err(_) => false,
        }
    }
}

/// Random 16-byte hex state. Uses `OsRng` via std (no extra dep): we lean on
/// the platform RNG through a tiny /dev/urandom read on unix, and a
/// timestamp+counter fallback otherwise.
fn random_state() -> String {
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            let mut buf = [0u8; 16];
            if f.read_exact(&mut buf).is_ok() {
                return buf.iter().map(|b| format!("{:02x}", b)).collect();
            }
        }
    }
    // Fallback: timestamp + pid.
    format!(
        "{:x}{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        std::process::id()
    )
}

fn urlencode(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ' ' => "+".to_string(),
            c if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') => c.to_string(),
            c => format!("%{:02X}", c as u8),
        })
        .collect()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencode_handles_space_and_special() {
        assert_eq!(urlencode("repo user"), "repo+user");
        assert_eq!(urlencode("a&b=c"), "a%26b%3Dc");
        assert_eq!(urlencode("plain"), "plain");
    }

    #[test]
    fn random_state_is_nonempty_and_unique() {
        let a = random_state();
        let b = random_state();
        assert!(!a.is_empty());
        assert!(!b.is_empty());
        // Collisions are astronomically unlikely on unix (16 random bytes).
        // On the fallback path collisions are also practically impossible
        // because of the nanosecond component.
        assert_ne!(a, b);
    }

    #[test]
    fn html_escape_quotes() {
        assert_eq!(html_escape("<a>&\"x\""), "&lt;a&gt;&amp;&quot;x&quot;");
    }

    #[test]
    fn issuer_config_rejects_unknown() {
        assert!(issuer_config("github").is_err());
        assert!(issuer_config("atomgit").is_ok());
    }

    #[test]
    fn resolve_credential_prefers_flag_over_env() {
        std::env::set_var("TEST_REASONIX_CRED", "from-env");
        assert_eq!(
            resolve_credential(Some("from-flag".into()), "TEST_REASONIX_CRED"),
            Some("from-flag".into())
        );
        assert_eq!(
            resolve_credential(None, "TEST_REASONIX_CRED"),
            Some("from-env".into())
        );
        assert_eq!(resolve_credential(None, "TEST_REASONIX_NOPE"), None);
        std::env::remove_var("TEST_REASONIX_CRED");
    }
}
