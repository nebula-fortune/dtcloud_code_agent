//! Secrets management with keyring-based API key retrieval fallback.
//!
//! Retrieval order:
//! 1. Direct value (if provided)
//! 2. Environment variable
//! 3. System keyring (via `keyring` crate)

#![deny(missing_docs)]

mod error;

pub use error::SecretsError;

/// Attempts to retrieve a secret value with fallback chain:
/// 1. Returns `direct` if it is non-empty.
/// 2. Returns the value of environment variable `env_var`.
/// 3. Falls back to keyring entry `service`/`account` (non-WASM only).
///
/// # Errors
///
/// Returns [`SecretsError`] if none of the sources yield a value.
#[cfg(not(target_arch = "wasm32"))]
pub fn get_secret(
    direct: &str,
    env_var: &str,
    service: &str,
    account: &str,
) -> Result<String, SecretsError> {
    // 1. Direct value takes precedence
    if !direct.is_empty() {
        tracing::debug!("using direct secret value");
        return Ok(direct.to_string());
    }

    // 2. Environment variable
    if !env_var.is_empty() {
        if let Ok(val) = std::env::var(env_var) {
            tracing::debug!(env = %env_var, "using secret from environment variable");
            return Ok(val);
        }
    }

    // 3. Keyring fallback
    let entry =
        keyring::Entry::new(service, account).map_err(|e| SecretsError::Keyring(e.to_string()))?;

    match entry.get_password() {
        Ok(password) => {
            tracing::debug!(service = %service, account = %account, "using secret from keyring");
            Ok(password)
        }
        Err(keyring::Error::NoEntry) => Err(not_found(service, account, env_var)),
        Err(e) => {
            // Store 不可达（如 headless Linux 无 secret-service 守护进程）时，
            // get_password 返回平台/dbus 错误而非 NoEntry。对调用方而言该密钥
            // "取不到"等价于未配置，归为 NotFound（带 warn 便于诊断），而不是
            // 把内部平台错误冒泡成致命错误。
            tracing::warn!(error = %e, service = %service, account = %account, "keyring get failed; treating as not found");
            Err(not_found(service, account, env_var))
        }
    }
}

/// Build the canonical "not found across all sources" error.
fn not_found(service: &str, account: &str, env_var: &str) -> SecretsError {
    SecretsError::NotFound {
        service: service.to_string(),
        account: account.to_string(),
        sources: vec![
            "direct".to_string(),
            env_var.to_string(),
            "keyring".to_string(),
        ],
    }
}

/// WASM stub: only supports direct value and environment variable.
#[cfg(target_arch = "wasm32")]
pub fn get_secret(
    direct: &str,
    env_var: &str,
    _service: &str,
    _account: &str,
) -> Result<String, SecretsError> {
    if !direct.is_empty() {
        return Ok(direct.to_string());
    }
    if !env_var.is_empty() {
        if let Ok(val) = std::env::var(env_var) {
            return Ok(val);
        }
    }
    Err(SecretsError::WasmNotSupported {
        sources: vec!["direct".to_string(), env_var.to_string()],
    })
}

/// Sets a secret in the system keyring.
#[cfg(not(target_arch = "wasm32"))]
pub fn set_secret(service: &str, account: &str, password: &str) -> Result<(), SecretsError> {
    let entry =
        keyring::Entry::new(service, account).map_err(|e| SecretsError::Keyring(e.to_string()))?;
    entry
        .set_password(password)
        .map_err(|e| SecretsError::Keyring(e.to_string()))?;
    tracing::info!(service = %service, account = %account, "secret stored in keyring");
    Ok(())
}

/// Deletes a secret from the system keyring.
#[cfg(not(target_arch = "wasm32"))]
pub fn delete_secret(service: &str, account: &str) -> Result<(), SecretsError> {
    let entry =
        keyring::Entry::new(service, account).map_err(|e| SecretsError::Keyring(e.to_string()))?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {
            tracing::info!(service = %service, account = %account, "secret deleted from keyring");
            Ok(())
        }
        Err(e) => Err(SecretsError::Keyring(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_secret_direct() {
        let result = get_secret("my-secret", "SHOULD_NOT_BE_SET", "svc", "acct");
        assert_eq!(result.unwrap(), "my-secret");
    }

    #[test]
    fn test_get_secret_empty_all_returns_err() {
        let result = get_secret("", "", "nonexistent-service", "nonexistent-account");
        assert!(result.is_err());
    }

    #[test]
    fn test_get_secret_env_var_preferred_over_keyring() {
        // When env var is set and direct is empty, env var should win.
        // Use a temp env var that won't exist in the real keyring.
        unsafe {
            std::env::set_var("DTCLOUD_TEST_SECRET", "from-env");
        }
        let result = get_secret("", "DTCLOUD_TEST_SECRET", "svc", "acct");
        unsafe {
            std::env::remove_var("DTCLOUD_TEST_SECRET");
        }
        assert_eq!(result.unwrap(), "from-env");
    }

    #[test]
    fn test_get_secret_direct_beats_env() {
        // Direct value should take precedence over environment variable.
        unsafe {
            std::env::set_var("DTCLOUD_TEST_SECRET2", "from-env");
        }
        let result = get_secret("direct-value", "DTCLOUD_TEST_SECRET2", "svc", "acct");
        unsafe {
            std::env::remove_var("DTCLOUD_TEST_SECRET2");
        }
        assert_eq!(result.unwrap(), "direct-value");
    }

    #[test]
    fn test_get_secret_env_var_not_set_returns_err() {
        // An env var name that doesn't exist should not cause a panic;
        // it should fall through to keyring (which also fails → error).
        let result = get_secret(
            "",
            "DTCLOUD_NONEXISTENT_VAR_12345",
            "nonexistent-svc",
            "nonexistent-acct",
        );
        assert!(result.is_err());
        match result {
            Err(SecretsError::NotFound { .. }) => {} // expected
            _ => panic!("expected NotFound error"),
        }
    }

    #[test]
    fn test_get_secret_empty_env_var_is_skipped() {
        // Empty env_var string should be skipped (no attempt to read it).
        let result = get_secret("", "", "nonexistent-svc", "nonexistent-acct");
        assert!(result.is_err());
    }

    #[test]
    fn test_set_secret_direct_only_no_keyring_roundtrip() {
        // We can't test the keyring without a keyring daemon, but we can
        // verify the direct/env paths are correct.
        let result = get_secret("inline", "MISSING_VAR", "svc", "acct");
        assert_eq!(result.unwrap(), "inline");
    }

    #[test]
    fn test_error_display() {
        let err = SecretsError::NotFound {
            service: "svc".into(),
            account: "acct".into(),
            sources: vec!["direct".into(), "ENV".into(), "keyring".into()],
        };
        let msg = format!("{err}");
        assert!(msg.contains("svc"));
        assert!(msg.contains("acct"));
        assert!(msg.contains("direct") || msg.contains("ENV") || msg.contains("keyring"));
    }

    #[test]
    fn test_error_is_std_error() {
        // Verify SecretsError implements std::error::Error.
        use std::error::Error;
        let err = SecretsError::NotFound {
            service: "s".into(),
            account: "a".into(),
            sources: vec![],
        };
        assert!(err.source().is_none());
    }
}
