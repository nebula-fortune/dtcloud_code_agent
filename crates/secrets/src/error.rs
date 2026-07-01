//! Secrets error types.

use std::fmt;

/// Errors that can occur during secrets operations.
#[derive(Debug)]
pub enum SecretsError {
    /// Keyring operation failed.
    Keyring(String),

    /// No secret value was found in any source.
    NotFound {
        /// The keyring service name that was queried.
        service: String,
        /// The keyring account name that was queried.
        account: String,
        /// Ordered list of sources that were tried.
        sources: Vec<String>,
    },

    /// Keyring is not supported on this platform (e.g. WASM).
    WasmNotSupported {
        /// Ordered list of sources that were tried.
        sources: Vec<String>,
    },
}

impl fmt::Display for SecretsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretsError::Keyring(msg) => write!(f, "keyring error: {msg}"),
            SecretsError::NotFound {
                service,
                account,
                sources,
            } => {
                write!(
                    f,
                    "secret not found for service='{service}' account='{account}' (tried: {})",
                    sources.join(", ")
                )
            }
            SecretsError::WasmNotSupported { sources } => {
                write!(
                    f,
                    "keyring not supported on this platform (tried: {})",
                    sources.join(", ")
                )
            }
        }
    }
}

impl std::error::Error for SecretsError {}
