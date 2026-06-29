//! OAuth login: persist AtomGit (or any OAuth2 Authorization Code) tokens
//! to `~/.dtcloud-code/auth.json`, and look them up later so providers can use
//! them instead of a static API key env var.
//!
//! The actual OAuth HTTP dance (browser launch + local callback server +
//! token exchange) lives in the CLI crate, which owns reqwest and axum.
//! This module only owns the on-disk token shape and storage.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Persisted OAuth token bundle.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthToken {
    /// Issuer identifier (e.g. "atomgit"). Lets multiple issuers coexist.
    pub issuer: String,
    /// Access token, used as the API bearer.
    pub access_token: String,
    /// Refresh token (optional — not all issuers return one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Token type (almost always "Bearer").
    #[serde(default = "default_token_type")]
    pub token_type: String,
    /// Granted scopes (space-joined, e.g. "repo user").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// Seconds until expiry (0 / absent = no expiry).
    #[serde(default)]
    pub expires_in: u64,
    /// Unix timestamp (seconds) of when this token was stored.
    pub stored_at: u64,
}

fn default_token_type() -> String {
    "Bearer".to_string()
}

/// On-disk wrapper: a map of issuer → token, so we can hold credentials
/// for several issuers in one file.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AuthStore {
    /// Keyed by issuer name.
    #[serde(default)]
    pub tokens: std::collections::BTreeMap<String, AuthToken>,
}

/// Path to the auth store: `~/.dtcloud-code/auth.json`.
pub fn auth_store_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".dtcloud-code").join("auth.json"))
}

/// Load the auth store from disk. Missing file → empty store.
pub fn load_store() -> AuthStore {
    let path = match auth_store_path() {
        Some(p) => p,
        None => return AuthStore::default(),
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(s) => s,
            Err(_) => AuthStore::default(),
        },
        Err(_) => AuthStore::default(),
    }
}

/// Save the auth store to disk (creates `~/.dtcloud-code` if missing).
/// Permissions are tightened to 0600 on unix so the bearer isn't world-readable.
pub fn save_store(store: &AuthStore) -> std::io::Result<()> {
    let path = auth_store_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "$HOME not set"))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(store)?;
    std::fs::write(&path, text)?;
    restrict_perms(&path);
    Ok(())
}

/// Upsert a token (keyed by issuer) and persist.
pub fn save_token(token: AuthToken) -> std::io::Result<()> {
    let mut store = load_store();
    store.tokens.insert(token.issuer.clone(), token);
    save_store(&store)
}

/// Look up a token by issuer.
pub fn get_token(issuer: &str) -> Option<AuthToken> {
    load_store().tokens.get(issuer).cloned()
}

/// Remove a token by issuer (logout). Returns true if a token was removed.
pub fn remove_token(issuer: &str) -> std::io::Result<bool> {
    let mut store = load_store();
    let removed = store.tokens.remove(issuer).is_some();
    if removed {
        save_store(&store)?;
    }
    Ok(removed)
}

#[cfg(unix)]
fn restrict_perms(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_mode(0o600);
        let _ = std::fs::set_permissions(path, perms);
    }
}

#[cfg(not(unix))]
fn restrict_perms(_path: &Path) {}

/// Current unix timestamp in seconds (best-effort; falls back to 0).
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn token_round_trips_through_json() {
        let t = AuthToken {
            issuer: "atomgit".into(),
            access_token: "abc".into(),
            refresh_token: Some("xyz".into()),
            token_type: "Bearer".into(),
            scope: "repo user".into(),
            expires_in: 3600,
            stored_at: 1234,
        };
        let json = serde_json::to_string(&t).unwrap();
        let back: AuthToken = serde_json::from_str(&json).unwrap();
        assert_eq!(back.issuer, "atomgit");
        assert_eq!(back.refresh_token.as_deref(), Some("xyz"));
    }

    #[test]
    fn store_serializes_empty_map() {
        let s = AuthStore::default();
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, "{\"tokens\":{}}");
        let back: AuthStore = serde_json::from_str(&json).unwrap();
        assert!(back.tokens.is_empty());
    }

    #[test]
    fn store_handles_multiple_issuers() {
        let mut map = BTreeMap::new();
        map.insert(
            "atomgit".into(),
            AuthToken {
                issuer: "atomgit".into(),
                access_token: "a".into(),
                refresh_token: None,
                token_type: "Bearer".into(),
                scope: "".into(),
                expires_in: 0,
                stored_at: 1,
            },
        );
        map.insert(
            "gitcode".into(),
            AuthToken {
                issuer: "gitcode".into(),
                access_token: "b".into(),
                refresh_token: None,
                token_type: "Bearer".into(),
                scope: "".into(),
                expires_in: 0,
                stored_at: 2,
            },
        );
        let s = AuthStore { tokens: map };
        let json = serde_json::to_string(&s).unwrap();
        let back: AuthStore = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tokens.len(), 2);
        assert_eq!(back.tokens["gitcode"].access_token, "b");
    }
}
