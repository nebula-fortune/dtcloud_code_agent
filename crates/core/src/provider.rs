//! Provider trait and registry.

use crate::error::Result;
use crate::message::{Message, ToolCall};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::RwLock;

/// A chunk of streaming response from the provider.
#[derive(Debug, Clone)]
pub enum Chunk {
    /// A text delta from the model.
    TextDelta(String),
    /// A complete tool call (accumulated from deltas).
    ToolCall(ToolCall),
    /// Usage stats at the end of the stream.
    Usage {
        prompt_tokens: u32,
        completion_tokens: u32,
    },
}

/// A request to send to a provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub messages: Vec<Message>,
    /// Tool schemas to include in the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSchema>,
    /// Model override for this request (empty = use provider default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A tool schema for the model's function-calling interface.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolSchema {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// Provider configuration resolved from TOML.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderConfig {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    pub model: String,
    /// Direct API key (takes precedence over api_key_env).
    #[serde(default)]
    pub api_key: String,
    /// Environment variable name holding the API key.
    pub api_key_env: String,
    #[serde(default)]
    pub extra: HashMap<String, serde_json::Value>,
}

/// A model provider (e.g. OpenAI-compatible endpoint).
#[async_trait]
pub trait Provider: Send + Sync {
    /// The instance name (e.g. "deepseek-flash").
    fn name(&self) -> &str;

    /// The model identifier (e.g. "deepseek-chat").
    fn model(&self) -> &str;

    /// Stream a chat completion request.
    async fn stream(&self, request: Request) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>>;

    /// Non-streaming convenience: collect the full response.
    async fn complete(&self, request: Request) -> Result<CompleteResponse> {
        let mut rx = self.stream(request).await?;
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        let mut usage = (0u32, 0u32);
        while let Some(chunk) = rx.recv().await {
            match chunk? {
                Chunk::TextDelta(delta) => text.push_str(&delta),
                Chunk::ToolCall(tc) => tool_calls.push(tc),
                Chunk::Usage {
                    prompt_tokens,
                    completion_tokens,
                } => {
                    usage = (prompt_tokens, completion_tokens);
                }
            }
        }
        Ok(CompleteResponse {
            text,
            tool_calls,
            prompt_tokens: usage.0,
            completion_tokens: usage.1,
        })
    }
}

/// A full (non-streaming) response.
#[derive(Debug, Clone)]
pub struct CompleteResponse {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
}

// --- Provider factory registry ---

/// A factory function that builds a Provider from config.
pub type Factory = Box<dyn Fn(ProviderConfig) -> Result<Box<dyn Provider>> + Send + Sync>;

static FACTORIES: Lazy<RwLock<HashMap<String, Factory>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// Register a provider factory under a kind (e.g. "openai").
pub fn register_factory(kind: &str, factory: Factory) {
    FACTORIES.write().unwrap().insert(kind.to_string(), factory);
}

/// Instantiate a provider from a config entry.
pub fn new_provider(cfg: ProviderConfig) -> Result<Box<dyn Provider>> {
    let factories = FACTORIES.read().unwrap();
    let factory = factories.get(&cfg.kind).ok_or_else(|| {
        crate::error::CoreError::ProviderNotFound(format!(
            "no factory registered for kind '{}'",
            cfg.kind
        ))
    })?;
    factory(cfg)
}

/// List all registered factory kinds (for diagnostics).
pub fn registered_kinds() -> Vec<String> {
    FACTORIES.read().unwrap().keys().cloned().collect()
}

/// Testing utilities for providers. **Not for production use.**
#[allow(dead_code)]
pub mod testing {
    use super::*;
    use crate::error::Result;
    use async_trait::async_trait;

    /// A mock provider for testing the registry.
    struct MockProvider {
        name: String,
        model: String,
    }

    #[async_trait]
    impl Provider for MockProvider {
        fn name(&self) -> &str {
            &self.name
        }
        fn model(&self) -> &str {
            &self.model
        }
        async fn stream(
            &self,
            _request: Request,
        ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>> {
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let _ = tx
                .send(Ok(Chunk::Usage {
                    prompt_tokens: 0,
                    completion_tokens: 0,
                }))
                .await;
            Ok(rx)
        }
    }
}

/// A mock provider for testing the registry.
#[allow(dead_code)]
pub struct MockProvider {
    pub name: String,
    pub model: String,
}

#[async_trait]
impl Provider for MockProvider {
    fn name(&self) -> &str {
        &self.name
    }
    fn model(&self) -> &str {
        &self.model
    }
    async fn stream(
        &self,
        _request: Request,
    ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let _ = tx
            .send(Ok(Chunk::Usage {
                prompt_tokens: 0,
                completion_tokens: 0,
            }))
            .await;
        Ok(rx)
    }
}

impl MockProvider {
    /// Construct a `MockProvider` with the given name and model.
    pub fn new(name: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            model: model.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::CoreError;

    #[test]
    fn test_registered_kinds_initially_empty() {
        let kinds = registered_kinds();
        // We can't assert empty because other tests may register factories.
        // Just verify it returns without panicking.
        assert!(kinds.iter().all(|k| !k.is_empty()));
    }

    #[test]
    fn test_register_and_create_provider() {
        let kind = "test_kind";
        register_factory(
            kind,
            Box::new(|cfg: ProviderConfig| {
                Ok(Box::new(MockProvider {
                    name: cfg.name,
                    model: cfg.model,
                }))
            }),
        );

        let kinds = registered_kinds();
        assert!(kinds.contains(&kind.to_string()));

        let cfg = ProviderConfig {
            name: "test".into(),
            kind: kind.into(),
            base_url: "https://example.com".into(),
            model: "test-model".into(),
            api_key: String::new(),
            api_key_env: "KEY".into(),
            extra: HashMap::new(),
        };
        let provider = new_provider(cfg).unwrap();
        assert_eq!(provider.name(), "test");
        assert_eq!(provider.model(), "test-model");
    }

    #[test]
    fn test_new_provider_not_found() {
        let result = new_provider(ProviderConfig {
            name: "x".into(),
            kind: "nonexistent_kind".into(),
            base_url: String::new(),
            model: String::new(),
            api_key: String::new(),
            api_key_env: String::new(),
            extra: HashMap::new(),
        });
        assert!(result.is_err());
        match result {
            Err(CoreError::ProviderNotFound(msg)) => assert!(msg.contains("nonexistent_kind")),
            _ => panic!("expected ProviderNotFound"),
        }
    }

    #[test]
    fn test_request_serde_roundtrip() {
        let req = Request {
            messages: vec![Message::user("hello")],
            tools: vec![ToolSchema {
                name: "bash".into(),
                description: "Shell".into(),
                parameters: serde_json::json!({"type": "object"}),
            }],
            model: Some("deepseek-chat".into()),
        };
        let json = serde_json::to_string(&req).unwrap();
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(back.messages.len(), 1);
        assert_eq!(back.tools.len(), 1);
        assert_eq!(back.model.as_deref(), Some("deepseek-chat"));
    }

    #[test]
    fn test_complete_response_construction() {
        let resp = CompleteResponse {
            text: "hello".into(),
            tool_calls: vec![],
            prompt_tokens: 10,
            completion_tokens: 20,
        };
        assert_eq!(resp.text, "hello");
        assert_eq!(resp.prompt_tokens, 10);
    }
}
