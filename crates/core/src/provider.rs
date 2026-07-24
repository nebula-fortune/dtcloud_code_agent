//! Provider trait and registry.

use crate::error::Result;
use crate::message::{Message, ToolCall};
use async_trait::async_trait;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::RwLock;
use tokio_util::sync::CancellationToken;

/// A chunk of streaming response from the provider.
#[derive(Debug, Clone)]
pub enum Chunk {
    /// A text delta from the model.
    TextDelta(String),
    /// A reasoning/thinking content delta from the model — emitted
    /// separately from the final response by thinking models
    /// (DeepSeek-R1 / GLM-zhipu / Qwen-thinking / Anthropic Claude
    /// `thinking` block). UIs may optionally surface this in verbose
    /// mode; the agent loop does NOT fold it into the assistant
    /// `text` field. Mirrors `StreamEvent::ReasoningDelta`.
    ReasoningDelta(String),
    /// A complete tool call (accumulated from deltas).
    ToolCall(ToolCall),
    /// Usage stats at the end of the stream.
    Usage {
        prompt_tokens: u32,
        completion_tokens: u32,
        /// Prompt tokens served from the provider's prompt cache
        /// (DeepSeek's `prompt_cache_hit_tokens`). 0 when unreported.
        cached_tokens: u32,
    },
}

/// A request to send to a provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub messages: Arc<Vec<Message>>,
    /// Tool schemas to include in the request.
    ///
    /// Stored as an `Arc<Vec<_>>` so the agent can hand off a cached snapshot
    /// (built once per tool-set change) to each round without cloning every
    /// `ToolSchema` (each holds a `serde_json::Value`) on the hot path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Arc<Vec<ToolSchema>>,
    /// Model override for this request (empty = use provider default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Reasoning effort hint (the `/effort` slash command). Translated per
    /// provider: OpenAI-compatible endpoints get `reasoning_effort`
    /// (low/medium/high, used by DeepSeek-R1 / OpenAI o-series / Qwen / GLM);
    /// Anthropic gets `thinking.budget_tokens`. `None` = provider default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
}

/// How hard the model should think before answering. Mirrors OpenAI's
/// `reasoning_effort` enum (DeepSeek-R1 / Qwen / GLM all accept the same
/// field name and values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    Low,
    Medium,
    High,
}

impl ReasoningEffort {
    /// Parse from a user-facing string (case-insensitive). Used by the
    /// `/effort low|medium|high` slash command.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "low" | "l" | "min" => Some(Self::Low),
            "medium" | "med" | "m" => Some(Self::Medium),
            "high" | "h" | "max" => Some(Self::High),
            _ => None,
        }
    }

    /// Lowercase name as expected by OpenAI-compatible `reasoning_effort`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    /// Anthropic `thinking.budget_tokens` mapping. Low≈2k / Medium≈8k /
    /// High≈20k — enough spread to feel different without blowing the
    /// `max_tokens` ceiling (8192 default), since Anthropic requires
    /// `budget_tokens < max_tokens`.
    #[must_use]
    pub fn anthropic_budget(self) -> u32 {
        match self {
            Self::Low => 2000,
            Self::Medium => 4000,
            Self::High => 6000,
        }
    }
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
    /// User-facing short alias for the model (e.g. `claude-3-5-sonnet`). When
    /// set, providers expose it via `Provider::short_alias()` and the
    /// `Chunk::Usage` handler writes it into `UsageEntry.model_alias`. The
    /// wire-level `model` is still used for the API call. Defaults to
    /// `self.model()` when unset. Fixes the Bug C2 mismatch between
    /// `[quota.X]` short names and the full wire model id.
    #[serde(default)]
    pub model_alias: Option<String>,
}

/// A model provider (e.g. OpenAI-compatible endpoint).
#[async_trait]
pub trait Provider: Send + Sync {
    /// The instance name (e.g. "deepseek-flash").
    fn name(&self) -> &str;

    /// The model identifier (e.g. "deepseek-chat").
    fn model(&self) -> &str;

    /// The user-facing short alias the model is configured under
    /// (e.g. `claude-3-5-sonnet` rather than the wire-level
    /// `claude-3-5-sonnet-20240620`). Defaults to `self.model()` so
    /// providers that don't override it behave unchanged; concrete providers
    /// (OpenAI / Claude) override this when the user sets a
    /// `model_alias = "..."` in their `[[providers]]` config. The
    /// `Chunk::Usage` handler writes this into `UsageEntry.model_alias` and
    /// `aggregate_from` matches on either `model` or `model_alias`, which is
    /// what makes `check_quota` survive the
    /// "user wrote `[quota.X]` with a short name" mismatch (Bug C2).
    ///
    /// Heuristic for backwards compat (round-2 review fix): when the
    /// wire-level model id ends with an 8-digit date suffix (Anthropic's
    /// `claude-3-5-sonnet-20240620`, OpenAI's `gpt-4o-2024-08-06`, etc.),
    /// strip it so existing users without an explicit `model_alias`
    /// config entry still get a usable alias. Falls back to `self.model()`
    /// when no date suffix matches (preserves the round-1 default).
    fn short_alias(&self) -> &str {
        let m = self.model();
        if let Some(idx) = m.rfind('-') {
            let suffix = &m[idx + 1..];
            if suffix.len() == 8 && suffix.bytes().all(|b| b.is_ascii_digit()) {
                return &m[..idx];
            }
        }
        m
    }

    /// Stream a chat completion request.
    ///
    /// `cancel` is plumbed through from the agent loop (`Agent::cancel`).
    /// When the agent is cancelled (Ctrl-C, programmatic abort, …), the
    /// provider's background stream task must observe the cancellation and
    /// abort the read loop instead of draining the entire response from the
    /// network. Default callers may pass [`CancellationToken::default`] (a
    /// never-cancelled token) when they don't have one.
    async fn stream(
        &self,
        request: Request,
        cancel: CancellationToken,
    ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>>;

    /// Non-streaming convenience: collect the full response.
    async fn complete(&self, request: Request) -> Result<CompleteResponse> {
        let mut rx = self.stream(request, CancellationToken::default()).await?;
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        let mut usage = (0u32, 0u32, 0u32);
        while let Some(chunk) = rx.recv().await {
            match chunk? {
                Chunk::TextDelta(delta) => text.push_str(&delta),
                // `complete` is a one-shot accumulation — reasoning content is a
                // diagnostics side-channel not part of the assistant response, so
                // discard it here (callers wanting reasoning use `stream`).
                Chunk::ReasoningDelta(_) => {}
                Chunk::ToolCall(tc) => tool_calls.push(tc),
                Chunk::Usage {
                    prompt_tokens,
                    completion_tokens,
                    cached_tokens,
                } => {
                    usage = (prompt_tokens, completion_tokens, cached_tokens);
                }
            }
        }
        Ok(CompleteResponse {
            text,
            tool_calls,
            prompt_tokens: usage.0,
            completion_tokens: usage.1,
            cached_tokens: usage.2,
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
    pub cached_tokens: u32,
}

// --- Provider factory registry ---

/// A factory function that builds a Provider from config.
pub type Factory = Box<dyn Fn(ProviderConfig) -> Result<Box<dyn Provider>> + Send + Sync>;

static FACTORIES: Lazy<RwLock<HashMap<String, Factory>>> =
    Lazy::new(|| RwLock::new(HashMap::new()));

/// Register a provider factory under a kind (e.g. "openai").
pub fn register_factory(kind: &str, factory: Factory) {
    FACTORIES
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(kind.to_string(), factory);
}

/// Instantiate a provider from a config entry.
pub fn new_provider(cfg: ProviderConfig) -> Result<Box<dyn Provider>> {
    let factories = FACTORIES.read().unwrap_or_else(|e| e.into_inner());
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
    FACTORIES
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .keys()
        .cloned()
        .collect()
}

/// Testing utilities for providers. **Not for production use.**
#[cfg(test)]
pub mod testing {
    use super::*;
    use crate::error::Result;
    use async_trait::async_trait;

    /// A mock provider for testing the registry.
    #[allow(dead_code)]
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
            _cancel: CancellationToken,
        ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>> {
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let _ = tx
                .send(Ok(Chunk::Usage {
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    cached_tokens: 0,
                }))
                .await;
            Ok(rx)
        }
    }
}

/// A mock provider for testing the registry.
#[cfg(any(test, feature = "test-utils"))]
pub struct MockProvider {
    pub name: String,
    pub model: String,
}

#[async_trait]
#[cfg(any(test, feature = "test-utils"))]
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
        _cancel: CancellationToken,
    ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        let _ = tx
            .send(Ok(Chunk::Usage {
                prompt_tokens: 0,
                completion_tokens: 0,
                cached_tokens: 0,
            }))
            .await;
        Ok(rx)
    }
}

#[cfg(any(test, feature = "test-utils"))]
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
            model_alias: None,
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
            model_alias: None,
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
            messages: Arc::new(vec![Message::user("hello")]),
            tools: Arc::new(vec![ToolSchema {
                name: "bash".into(),
                description: "Shell".into(),
                parameters: serde_json::json!({"type": "object"}),
            }]),
            model: Some("deepseek-chat".into()),
            reasoning_effort: None,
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
            cached_tokens: 0,
        };
        assert_eq!(resp.text, "hello");
        assert_eq!(resp.prompt_tokens, 10);
    }

    #[test]
    fn test_reasoning_effort_parse_accepts_aliases() {
        assert_eq!(ReasoningEffort::parse("low"), Some(ReasoningEffort::Low));
        assert_eq!(ReasoningEffort::parse("M"), Some(ReasoningEffort::Medium));
        assert_eq!(ReasoningEffort::parse("MAX"), Some(ReasoningEffort::High));
        assert_eq!(ReasoningEffort::parse("bogus"), None);
    }

    #[test]
    fn test_reasoning_effort_as_str_lowercase() {
        assert_eq!(ReasoningEffort::Low.as_str(), "low");
        assert_eq!(ReasoningEffort::Medium.as_str(), "medium");
        assert_eq!(ReasoningEffort::High.as_str(), "high");
    }

    #[test]
    fn test_reasoning_effort_anthropic_budget_under_max_tokens() {
        // All budgets must stay below the default 8192 max_tokens, otherwise
        // Anthropic rejects the request ("budget_tokens must be < max_tokens").
        for e in [
            ReasoningEffort::Low,
            ReasoningEffort::Medium,
            ReasoningEffort::High,
        ] {
            assert!(e.anthropic_budget() < 8192, "{e:?} budget too large");
        }
        assert_eq!(ReasoningEffort::Low.anthropic_budget(), 2000);
        assert!(ReasoningEffort::High.anthropic_budget() > ReasoningEffort::Low.anthropic_budget());
    }

    #[test]
    fn test_request_with_reasoning_effort_serde() {
        let req = Request {
            messages: Arc::new(vec![Message::user("think hard")]),
            tools: Arc::new(Vec::new()),
            model: None,
            reasoning_effort: Some(ReasoningEffort::High),
        };
        let json = serde_json::to_string(&req).unwrap();
        assert!(
            json.contains(r#""reasoning_effort":"high""#),
            "json: {json}"
        );
        let back: Request = serde_json::from_str(&json).unwrap();
        assert_eq!(back.reasoning_effort, Some(ReasoningEffort::High));
    }

    /// Bug C2: `Provider::short_alias` must default to `self.model()` so
    /// providers that don't override it (e.g. `MockProvider`) keep the same
    /// behaviour. This is the backwards-compat contract; concrete providers
    /// that take a `model_alias` config field override it. Round-2 review
    /// note: this assertion now uses a model id *without* the Anthropic
    /// date suffix so the default passthrough path is exercised in
    /// isolation from the new heuristic.
    #[test]
    fn test_short_alias_defaults_to_model() {
        // The test mock provider does not override `short_alias`, so the
        // default trait impl applies and returns `self.model()`.
        let p = MockProvider::new("test", "deepseek-chat");
        assert_eq!(p.short_alias(), "deepseek-chat");
        assert_eq!(p.short_alias(), p.model());
    }

    /// Round-2 review fix: an Anthropic-style `claude-3-5-sonnet-20240620`
    /// model id must strip the `-YYYYMMDD` suffix so existing users without
    /// `model_alias = "..."` in their config still get a usable alias and
    /// `check_quota` can match `[quota.claude-3-5-sonnet]`. The heuristic
    /// looks for an 8-digit ASCII-numeric suffix after the *last* `-`, so
    /// hyphens inside the date (e.g. OpenAI's `gpt-4o-2024-08-06`) are not
    /// confused with the suffix delimiter — only Anthropic's compact
    /// `-YYYYMMDD` form qualifies.
    #[test]
    fn short_alias_strips_anthropic_date_suffix() {
        // Standard Anthropic form (single 8-digit date block).
        let p = MockProvider::new("anthropic", "claude-3-5-sonnet-20240620");
        assert_eq!(p.short_alias(), "claude-3-5-sonnet");
        // Older Anthropic alias with a different version boundary.
        let p = MockProvider::new("anthropic", "claude-3-haiku-20240307");
        assert_eq!(p.short_alias(), "claude-3-haiku");
        // claude-opus variant.
        let p = MockProvider::new("anthropic", "claude-opus-4-20250514");
        assert_eq!(p.short_alias(), "claude-opus-4");
    }

    /// Round-2 review fix: passthrough must hold for ids without a trailing
    /// 8-digit date — `deepseek-chat`, `gpt-4o` (no date), older family
    /// names. Stripping must only fire when the suffix actually matches.
    #[test]
    fn short_alias_passthrough_when_no_date() {
        let p = MockProvider::new("deepseek", "deepseek-chat");
        assert_eq!(p.short_alias(), "deepseek-chat");
        let p = MockProvider::new("openai", "gpt-4o");
        assert_eq!(p.short_alias(), "gpt-4o");
        // OpenAI-style date has hyphens *inside* the date (`-2024-08-06`),
        // so the heuristic sees `06` after the last `-` — length 2, not 8.
        // Must NOT be stripped (would risk stripping parts of a real name).
        let p = MockProvider::new("openai", "gpt-4o-2024-08-06");
        assert_eq!(p.short_alias(), "gpt-4o-2024-08-06");
        // Non-digit trailing token: `claude-3-5-sonnet-latest` must NOT be
        // touched even though there's a hyphen near the end.
        let p = MockProvider::new("anthropic", "claude-3-5-sonnet-latest");
        assert_eq!(p.short_alias(), "claude-3-5-sonnet-latest");
        // 8 chars but contains a letter — refuse to strip.
        let p = MockProvider::new("anything", "model-2024abcd");
        assert_eq!(p.short_alias(), "model-2024abcd");
    }
}
