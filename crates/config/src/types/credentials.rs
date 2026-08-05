/// Resolve the API key from the environment variable named in `api_key_env`.
#[must_use]
pub fn resolve_api_key(api_key_env: &str) -> Option<String> {
    std::env::var(api_key_env).ok()
}

/// Resolve Feishu credentials from environment variables.
/// Priority: environment variables > config file values.
/// Returns `Some((app_id, app_secret))` when both are configured.
pub fn resolve_feishu_creds(app_id: &str, app_secret: &str) -> Option<(String, String)> {
    let id = std::env::var("FEISHU_APP_ID").or_else(|_| {
        if app_id.is_empty() {
            Err(std::env::VarError::NotPresent)
        } else {
            Ok(app_id.to_string())
        }
    });
    let secret = std::env::var("FEISHU_APP_SECRET").or_else(|_| {
        if app_secret.is_empty() {
            Err(std::env::VarError::NotPresent)
        } else {
            Ok(app_secret.to_string())
        }
    });
    match (id, secret) {
        (Ok(id), Ok(secret)) if !id.is_empty() && !secret.is_empty() => Some((id, secret)),
        _ => None,
    }
}
