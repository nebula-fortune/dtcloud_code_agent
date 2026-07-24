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

    #[error("quota exceeded")]
    QuotaExceeded,

    #[error("cancelled")]
    Cancelled,

    #[error("JSON error: {0}")]
    JsonError(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_display_provider_not_found() {
        let e = CoreError::ProviderNotFound("openai".into());
        assert_eq!(e.to_string(), "provider not found: openai");
    }

    #[test]
    fn test_error_display_tool_not_found() {
        let e = CoreError::ToolNotFound("bash".into());
        assert_eq!(e.to_string(), "tool not found: bash");
    }

    #[test]
    fn test_error_display_max_steps() {
        let e = CoreError::MaxStepsExceeded;
        assert_eq!(e.to_string(), "max steps exceeded");
    }

    #[test]
    fn test_error_display_cancelled() {
        let e = CoreError::Cancelled;
        assert_eq!(e.to_string(), "cancelled");
    }

    #[test]
    fn test_error_debug() {
        let e = CoreError::ToolError("oops".into());
        let debug = format!("{e:?}");
        assert!(debug.contains("ToolError"));
        assert!(debug.contains("oops"));
    }
}
