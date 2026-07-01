//! Provider trait and registry.

use crate::error::Result;
use crate::message::{Message, ToolCall};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;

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

static FACTORIES: Lazy<Mutex<HashMap<String, Factory>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// Register a provider factory under a kind (e.g. "openai").
pub fn register_factory(kind: &str, factory: Factory) {
    FACTORIES.lock().unwrap().insert(kind.to_string(), factory);
}

/// Instantiate a provider from a config entry.
pub fn new_provider(cfg: ProviderConfig) -> Result<Box<dyn Provider>> {
    let factories = FACTORIES.lock().unwrap();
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
    FACTORIES.lock().unwrap().keys().cloned().collect()
}
