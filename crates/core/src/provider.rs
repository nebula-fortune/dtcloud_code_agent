//! Provider trait and registry.

use crate::error::Result;
use crate::message::{Message, ToolCall};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::LazyLock;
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
    /// Output hit the provider's max-token ceiling and was cut off
    /// (OpenAI `finish_reason == "length"`, Anthropic
    /// `stop_reason == "max_tokens"`). Normal completion state, NOT an
    /// error - the agent loop keeps the partial text and nudges the model
    /// to continue (bounded retries); never route into retry/failover
    /// error classification.
    OutputTruncated,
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
    /// 单请求生成上限覆盖。`None` = provider 默认(claude 侧为配置的
    /// max_tokens)。cache-warming 用 `Some(1)` 把保活请求的生成成本压到
    /// 最小——provider 默认值不适合逐请求定制,故走 Request 通道。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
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

/// compat flag 集（数据化方言表）——定义在 config crate（分层：core 依赖 config）。
pub use dtcloud_code_config::ModelCompat;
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
    /// OpenAI 兼容端点方言 flag（数据化 compat 表）。None = 全默认（标准行为）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compat: Option<ModelCompat>,
}

pub fn strip_model_date_suffix(model: &str) -> Cow<'_, str> {
    let is_digits = |value: &str, length: usize| {
        value.len() == length && value.bytes().all(|byte| byte.is_ascii_digit())
    };

    if let Some(day_start) = model.rfind('-') {
        let day = &model[day_start + 1..];
        if is_digits(day, 8) {
            return Cow::Borrowed(&model[..day_start]);
        }

        if is_digits(day, 2) {
            let month_end = day_start;
            if let Some(month_start) = model[..month_end].rfind('-') {
                let month = &model[month_start + 1..month_end];
                if is_digits(month, 2) {
                    let year_end = month_start;
                    if let Some(year_start) = model[..year_end].rfind('-') {
                        let year = &model[year_start + 1..year_end];
                        if is_digits(year, 4) {
                            return Cow::Borrowed(&model[..year_start]);
                        }
                    }
                }
            }
        }
    }

    Cow::Borrowed(model)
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
        let model = self.model();
        match strip_model_date_suffix(model) {
            Cow::Borrowed(alias) => alias,
            Cow::Owned(_) => model,
        }
    }

    /// 阶段 28：累计降级发生次数（仅 `FallbackProvider` 有意义，普通 provider 返回 0）。
    /// Agent 采集层在 turn 前后读差值，判断本 turn 是否降级，填入 `failed_over`。
    /// 默认返回 0（普通单 provider 无降级概念），FallbackProvider 覆盖。
    #[must_use]
    fn failed_over_count(&self) -> u64 {
        0
    }

    /// 阶段 45：取出最近一次降级信息（take 语义——消费后为 None）。
    /// 普通 provider 默认返回 None（无降级概念），FallbackProvider 覆盖。
    /// Agent 在 `provider.stream` 建立成功后调用，有值则 emit `StreamEvent::Failover`。
    #[must_use]
    fn take_last_failover(&self) -> Option<crate::provider_fallback::FailoverInfo> {
        None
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
    ///
    /// `cancel` is plumbed into [`Provider::stream`] so a caller holding the
    /// agent's cancellation token (auto-compaction, `/compact`) aborts the
    /// underlying HTTP read on Ctrl-C instead of hanging until the summary
    /// finishes. Callers without a token may pass
    /// `&CancellationToken::default()` (never cancelled).
    async fn complete(
        &self,
        request: Request,
        cancel: &CancellationToken,
    ) -> Result<CompleteResponse> {
        let mut rx = self.stream(request, cancel.clone()).await?;
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        let mut usage = (0u32, 0u32, 0u32);
        let mut truncated = false;
        while let Some(chunk) = rx.recv().await {
            match chunk? {
                Chunk::TextDelta(delta) => text.push_str(&delta),
                // `complete` is a one-shot accumulation — reasoning content is a
                // diagnostics side-channel not part of the assistant response, so
                // discard it here (callers wanting reasoning use `stream`).
                Chunk::ReasoningDelta(_) => {}
                Chunk::ToolCall(tc) => tool_calls.push(tc),
                Chunk::OutputTruncated => truncated = true,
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
            output_truncated: truncated,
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
    /// True when the provider cut the output at the max-token ceiling
    /// (`finish_reason=length` / `stop_reason=max_tokens`). Callers decide
    /// how to surface it (agent loop nudges a bounded continuation).
    pub output_truncated: bool,
}

// --- Provider factory registry ---

/// A factory function that builds a Provider from config.
pub type Factory = Box<dyn Fn(ProviderConfig) -> Result<Box<dyn Provider>> + Send + Sync>;

static FACTORIES: LazyLock<RwLock<HashMap<String, Factory>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// Register a provider factory under a kind (e.g. "openai").
pub fn register_factory(kind: &str, factory: Factory) {
    FACTORIES
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(kind.to_string(), factory);
}

/// `ProviderEntry`（config 层）→ `ProviderConfig` 的统一转换。
///
/// 内置免费通道（DT-AI-Free）附带设备身份 extra（`device_id` /
/// `device_name`——网关按设备限额、管理后台认设备用），由 provider 层
/// 透传为 `x-device-id` / `x-device-name` 请求头。**所有装配点**
/// （provider_setup 主装配、`/model` 热切换、desktop 直连命令）统一走
/// 这里，防止设备头在某条路径上漂移丢失导致配额身份失效。
///
/// 注意：`device_id()` 首次调用有落盘副作用（生成并持久化 UUID），故
/// 本函数只在 provider 装配时调用，配置加载路径不得触碰。
pub fn provider_config_from_entry(entry: &dtcloud_code_config::ProviderEntry) -> ProviderConfig {
    let mut extra = entry.extra.clone();
    if dtcloud_code_config::is_builtin_free(entry) {
        if let Some(id) = dtcloud_code_config::device_id() {
            extra.insert("device_id".to_string(), serde_json::json!(id));
        }
        let name = dtcloud_code_config::effective_device_name();
        if !name.is_empty() {
            extra.insert("device_name".to_string(), serde_json::json!(name));
        }
    }
    ProviderConfig {
        name: entry.name.clone(),
        kind: entry.kind.clone(),
        base_url: entry.base_url.clone(),
        model: entry.model.clone(),
        api_key: entry.api_key.clone(),
        api_key_env: entry.api_key_env.clone(),
        extra,
        model_alias: entry.model_alias.clone(),
        compat: entry.compat.clone(),
    }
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
            compat: None,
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
            compat: None,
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
            max_tokens: None,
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
            output_truncated: false,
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
            max_tokens: None,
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

    /// Round-2 review fix: provider date suffixes are removed from aliases.
    #[test]
    fn short_alias_strips_provider_date_suffixes() {
        let p = MockProvider::new("anthropic", "claude-3-5-sonnet-20240620");
        assert_eq!(p.short_alias(), "claude-3-5-sonnet");
        let p = MockProvider::new("openai", "gpt-4o-2024-08-06");
        assert_eq!(p.short_alias(), "gpt-4o");
    }

    #[test]
    fn short_alias_passthrough_when_no_date() {
        let p = MockProvider::new("deepseek", "deepseek-chat");
        assert_eq!(p.short_alias(), "deepseek-chat");
        let p = MockProvider::new("openai", "gpt-4o");
        assert_eq!(p.short_alias(), "gpt-4o");
        let p = MockProvider::new("anthropic", "claude-3-5-sonnet-latest");
        assert_eq!(p.short_alias(), "claude-3-5-sonnet-latest");
        let p = MockProvider::new("anything", "model-2024abcd");
        assert_eq!(p.short_alias(), "model-2024abcd");
    }
}
