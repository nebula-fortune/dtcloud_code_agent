//! Error types for dtcloud-code-core.

use thiserror::Error;

#[derive(Error, Debug)]
pub enum CoreError {
    #[error("provider not found: {0}")]
    ProviderNotFound(String),

    #[error("tool not found: {0}")]
    ToolNotFound(String),

    #[error("provider error: {0}")]
    ProviderError(String),

    #[error("tool error: {0}")]
    ToolError(String),

    #[error("config error: {0}")]
    ConfigError(String),

    #[error("max steps exceeded")]
    MaxStepsExceeded,

    #[error("cancelled")]
    Cancelled,

    #[error("JSON error: {0}")]
    JsonError(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;
