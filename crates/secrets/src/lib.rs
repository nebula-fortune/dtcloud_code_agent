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
        Err(keyring::Error::NoEntry) => Err(SecretsError::NotFound {
            service: service.to_string(),
            account: account.to_string(),
            sources: vec![
                "direct".to_string(),
                env_var.to_string(),
                "keyring".to_string(),
            ],
        }),
        Err(e) => Err(SecretsError::Keyring(e.to_string())),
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
}
