//! Provider 错误分类——共享分类函数。
//!
//! 两个 provider（`provider-openai` / `provider-claude`）原本各自硬编码
//! `429/408/5xx` 的重试判断，且所有错误都塌缩成 `CoreError::ProviderError(String)`
//! ——上层无法结构化判断。本模块把"HTTP 状态码 + 响应体 → `ProviderErrorKind`"
//! 的映射集中成一套共享规则，两个 provider 共用。
//!
//! ## 防误杀的核心分类边界
//!
//! - **瞬态**（限流/网络/超时/5xx/过载）→ `is_retryable()=true`，
//!   `is_capability_issue()=false`：绝不污染能力卡
//! - **能力**（上下文超长/不支持多模态/不支持工具/内容审核）→
//!   `is_capability_issue()=true`：这是真能力问题，可写能力卡
//! - **配置**（鉴权失败/模型不存在/余额不足）→ `should_alert_user()=true`：
//!   提示用户修配置，不写能力卡
//!
//! 详见 [`ProviderErrorKind`](crate::error::ProviderErrorKind) 的方法文档。

use crate::error::{CoreError, ProviderErrorKind};
use crate::util::redact_secrets;

/// 把 HTTP 状态码 + 响应体映射成结构化 provider 错误。
///
/// 两个 provider（openai / claude）在拿到非 2xx 响应头时调用此函数，
/// 替代原来各自 `CoreError::ProviderError(format!("API error {status}: {text}"))`
/// 的字符串塌缩。响应体先经 [`redact_secrets`] 脱敏（防 API key 泄露到
/// LLM 上下文），再按状态码 + body 关键词细分到 [`ProviderErrorKind`]。
///
/// `provider` 参数填 provider 实例名（如 `"deepseek-flash"`），写入错误
/// 结构供降级链日志定位。
///
/// `retry_after_secs` 是 429 / 配额耗尽时服务器返回的 `Retry-After` 头
/// （秒）。provider 层已在重试时解析过它——这里透传给错误结构，熔断器
/// 据此动态决定冷却时长（商汤 1500 次/5h 窗口：Retry-After=18000 →
/// 熔断 5 小时，而非默认 60s）。传 `None` 表示服务器没给。
#[must_use]
pub fn classify_http_error(
    status: u16,
    body: &str,
    provider: &str,
    retry_after_secs: Option<u64>,
) -> CoreError {
    let kind = match status {
        429 => ProviderErrorKind::RateLimited,
        408 => ProviderErrorKind::Timeout,
        402 => ProviderErrorKind::InsufficientBalance,
        401 => ProviderErrorKind::AuthFailed,
        403 => classify_403_body(body),
        404 => ProviderErrorKind::ModelNotFound,
        400 => classify_400_body(body),
        413 => ProviderErrorKind::ContextTooLong, // Payload Too Large
        500 | 502 | 503 | 504 => ProviderErrorKind::ServerError,
        _ if (500..600).contains(&status) => ProviderErrorKind::ServerError,
        _ => ProviderErrorKind::Unknown,
    };
    let safe = redact_secrets(body);
    // 截断超长 body，避免错误消息本身吃掉上下文预算。
    let message: String = safe.chars().take(500).collect();
    // 只有 RateLimited / InsufficientBalance 才尊重 Retry-After——其它错误
    // 即使服务器附带该头，也用配置默认冷却（避免语义混淆）。
    let effective_retry_after = match kind {
        ProviderErrorKind::RateLimited | ProviderErrorKind::InsufficientBalance => retry_after_secs,
        _ => None,
    };
    CoreError::ProviderErrorTyped {
        kind,
        status: Some(status),
        message,
        provider: provider.to_string(),
        retry_after_secs: effective_retry_after,
    }
}

/// 把 reqwest 连接级错误映射成结构化 provider 错误。
///
/// provider 在 `client.post(...).send().await` 返回 `Err(reqwest::Error)` 时
/// 调用。reqwest 错误自带 `is_connect()` / `is_timeout()` 判断，据此细分到
/// [`ProviderErrorKind::Network`] 或 [`ProviderErrorKind::Timeout`]；无法
/// 细分的归 [`ProviderErrorKind::Network`]（连接级错误绝大多数是网络问题）。
#[must_use]
pub fn classify_connect_error(err: &reqwest::Error, provider: &str) -> CoreError {
    let kind = if err.is_timeout() {
        ProviderErrorKind::Timeout
    } else {
        // is_connect() / is_request() / DNS / TLS 全归 Network——
        // 它们的防误杀语义一致（瞬态、不写能力卡、可重试）。
        ProviderErrorKind::Network
    };
    // reqwest 错误的 Display 可能含 URL（带 key 形 query 参数），先脱敏。
    let raw = err.to_string();
    let safe = redact_secrets(&raw);
    let message: String = safe.chars().take(500).collect();
    CoreError::ProviderErrorTyped {
        kind,
        status: None, // 连接级错误没有 HTTP 状态码
        message,
        provider: provider.to_string(),
        retry_after_secs: None, // 连接级错误没有 Retry-After
    }
}

/// 流式阶段错误分类。
///
/// 拿到 2xx 响应头后，SSE 流中途的 `error` 事件（Anthropic 的
/// `rate_limit_error` / `overloaded_error` / `api_error`，OpenAI 的 stream
/// error）调用此函数。也用于"流非正常结束"（连接断开、产出为空）的场景。
///
/// `event_type` 是错误事件的 `type` 字段（如 `"rate_limit_error"`），
/// `message` 是错误消息。两者都无法匹配时按 `message` 关键词兜底。
#[must_use]
pub fn classify_stream_error(event_type: &str, message: &str, provider: &str) -> CoreError {
    let kind = classify_stream_kind(event_type, message);
    let safe = redact_secrets(message);
    let msg: String = safe.chars().take(500).collect();
    CoreError::ProviderErrorTyped {
        kind,
        status: None, // 流式错误通常没有 HTTP 状态码（已在 2xx 之后）
        message: msg,
        provider: provider.to_string(),
        retry_after_secs: None, // 流式 error 事件不带 Retry-After
    }
}

/// 流中断（连接断开、未正常结束）的分类。
///
/// 用于"流非正常结束但没有显式 error 事件"的场景。`produced_anything`
/// 区分 [`ProviderErrorKind::StreamInterrupted`]（有产出但中途断）和
/// [`ProviderErrorKind::EmptyStream`]（无任何产出）。
#[must_use]
pub fn classify_stream_disconnect(produced_anything: bool, provider: &str) -> CoreError {
    let kind = if produced_anything {
        ProviderErrorKind::StreamInterrupted
    } else {
        ProviderErrorKind::EmptyStream
    };
    CoreError::ProviderErrorTyped {
        kind,
        status: None,
        message: if produced_anything {
            "stream interrupted before completion".to_string()
        } else {
            "stream ended with no output".to_string()
        },
        provider: provider.to_string(),
        retry_after_secs: None,
    }
}

/// 400 的 body 千差万别，按关键词细分到能力错误或通用坏请求。
///
/// 各家厂商对"上下文超长""不支持图片""不支持工具"的 400 表述不一，
/// 这里用关键词匹配做 best-effort 分类。无法细分的安全回落到
/// [`ProviderErrorKind::BadRequest`]——它 `is_capability_issue()=false`，
/// 不会误写能力卡（防误杀的保守策略）。
fn classify_400_body(body: &str) -> ProviderErrorKind {
    let b = body.to_lowercase();
    // 上下文超长（各家说法不一）
    if b.contains("context length")
        || b.contains("too long")
        || b.contains("maximum context")
        || b.contains("token limit")
        || b.contains("context_too_long") // Anthropic
        || b.contains("maximum_tokens")
    // 部分厂商
    {
        return ProviderErrorKind::ContextTooLong;
    }
    // 不支持图片/多模态
    if b.contains("image")
        && (b.contains("not support")
            || b.contains("unsupported")
            || b.contains("invalid_image")
            || b.contains("multimodal"))
    {
        return ProviderErrorKind::ModalityNotSupported;
    }
    // 不支持工具调用
    if b.contains("tool")
        && (b.contains("not support") || b.contains("unsupported") || b.contains("tools are not"))
    {
        return ProviderErrorKind::ToolUseNotSupported;
    }
    // 内容审核
    if b.contains("content filter")
        || b.contains("safety")
        || b.contains("policy")
        || b.contains("content_policy")
    // Anthropic
    {
        return ProviderErrorKind::ContentFiltered;
    }
    ProviderErrorKind::BadRequest
}

/// 403 可能是余额/权限/额度——按 body 关键词区分。
///
/// 部分厂商（DeepSeek、智谱等）把"余额不足"也返回 403 而非 402，
/// 需看 body 关键词才能区分 `InsufficientBalance`（提示用户充值）
/// 和 `AuthFailed`（提示用户检查 key/权限）。
fn classify_403_body(body: &str) -> ProviderErrorKind {
    let b = body.to_lowercase();
    if b.contains("balance")
        || b.contains("payment")
        || b.contains("quota")
        || b.contains("充值")
        || b.contains("余额")
        || b.contains("欠费")
        || b.contains("insufficient")
    {
        ProviderErrorKind::InsufficientBalance
    } else {
        ProviderErrorKind::AuthFailed
    }
}

/// 流式 error 事件的类型 + 消息 → 分类（内部函数，无错误包装）。
fn classify_stream_kind(event_type: &str, message: &str) -> ProviderErrorKind {
    let m = message.to_lowercase();
    match event_type.to_lowercase().as_str() {
        "rate_limit_error" | "rate_limited" => ProviderErrorKind::RateLimited,
        "overloaded_error" | "overloaded" => ProviderErrorKind::Overloaded,
        "api_error" => ProviderErrorKind::ServerError,
        _ if m.contains("overloaded") => ProviderErrorKind::Overloaded,
        _ if m.contains("rate") && m.contains("limit") => ProviderErrorKind::RateLimited,
        _ => ProviderErrorKind::StreamInterrupted,
    }
}

/// 阶段 45：把错误 kind 的 snake_case 名映射成中文原因（供降级提示展示）。
/// 入参是 `ProviderErrorKind::to_string()` 的输出（如 "rate_limited"）。
/// 已知映射返回借用中文串；未识别的名称转为 Owned 原样返回。
#[must_use]
pub fn failover_reason_cn(kind_name: &str) -> std::borrow::Cow<'static, str> {
    match kind_name {
        "rate_limited" => "限流/配额窗口耗尽".into(),
        "insufficient_balance" => "余额不足".into(),
        "server_error" => "服务端故障".into(),
        "network" => "网络错误".into(),
        "timeout" => "请求超时".into(),
        "overloaded" => "服务过载".into(),
        "auth_failed" => "鉴权失败".into(),
        "bad_request" => "请求格式错误".into(),
        "model_not_found" => "模型不存在".into(),
        "context_too_long" => "上下文超长".into(),
        "modality_not_supported" => "不支持该模态（如图片）".into(),
        "tool_use_not_supported" => "不支持工具调用".into(),
        "content_filtered" => "内容被安全策略拒绝".into(),
        "stream_interrupted" => "流中途断开".into(),
        "empty_stream" => "无输出".into(),
        _ => kind_name.to_string().into(),
    }
}

/// 把既有 `CoreError` 结构化重分类为 `ProviderErrorTyped`。
///
/// 迁移 helper：历史上大量构造点塞 `ProviderError(String)`（不透明字符串），
/// 上层 `provider_kind()` 只能返回 `Unknown`——降级链无法区分瞬态/能力/配置，
/// 能力卡校准也会误判。本函数对已知语义的错误做确定性重分类：
///
/// - 已是 [`CoreError::ProviderErrorTyped`] → 原样返回（幂等）
/// - [`CoreError::Cancelled`] / 非 provider 错误 → 原样返回（非 provider 语义）
/// - [`CoreError::ProviderError(String)`] → 按消息关键词归类：
///   - 空流/无产出 → [`ProviderErrorKind::EmptyStream`]
///   - 流中断（stream error / 连接断开）→ [`ProviderErrorKind::StreamInterrupted`]
///   - 超时（timeout / 超时）→ [`ProviderErrorKind::Timeout`]
///   - 限流/配额（rate limit / 429 / quota）→ [`ProviderErrorKind::RateLimited`]
///   - 网络（connect / DNS / tls / 网络）→ [`ProviderErrorKind::Network`]
///   - 其余 → [`ProviderErrorKind::Unknown`]（保守：降级但不写能力卡）
///
/// `provider` 参数填 provider 实例名，写入错误结构供降级链日志定位。
#[must_use]
pub fn classify_provider_error(err: CoreError, provider: &str) -> CoreError {
    match &err {
        // 已结构化：幂等透传。
        CoreError::ProviderErrorTyped { .. } => err,
        // 非 provider 语义：不动。
        CoreError::Cancelled | CoreError::MaxStepsExceeded | CoreError::QuotaExceeded => err,
        CoreError::ProviderError(msg) => {
            let kind = classify_legacy_message(msg);
            let safe = redact_secrets(msg);
            let message: String = safe.chars().take(500).collect();
            CoreError::ProviderErrorTyped {
                kind,
                status: None, // legacy 字符串不带状态码
                message,
                provider: provider.to_string(),
                retry_after_secs: None,
            }
        }
        _ => err,
    }
}

/// legacy 字符串消息 → 分类。关键词匹配做 best-effort；无法识别回落
/// [`ProviderErrorKind::Unknown`]（保守策略：降级但不写能力卡）。
fn classify_legacy_message(msg: &str) -> ProviderErrorKind {
    let m = msg.to_lowercase();
    if m.contains("empty completion") || m.contains("zero content") || m.contains("no output") {
        return ProviderErrorKind::EmptyStream;
    }
    if m.contains("stream error")
        || m.contains("stream interrupted")
        || m.contains("connection closed")
    {
        return ProviderErrorKind::StreamInterrupted;
    }
    if m.contains("timeout") || m.contains("timed out") || m.contains("超时") {
        return ProviderErrorKind::Timeout;
    }
    if m.contains("rate limit")
        || m.contains("rate_limit")
        || m.contains("429")
        || m.contains("quota")
    {
        return ProviderErrorKind::RateLimited;
    }
    if m.contains("connect") || m.contains("dns") || m.contains("tls") || m.contains("网络") {
        return ProviderErrorKind::Network;
    }
    ProviderErrorKind::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROV: &str = "test-provider";

    // ── classify_http_error ──

    #[test]
    fn http_429_is_rate_limited() {
        let e = classify_http_error(429, "too many requests", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::RateLimited));
        assert!(e.is_retryable_provider_error());
        assert!(!e.is_capability_issue()); // 防误杀
    }

    #[test]
    fn http_402_is_insufficient_balance() {
        let e = classify_http_error(402, "payment required", PROV, None);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::InsufficientBalance)
        );
        assert!(!e.is_capability_issue()); // 防误杀
    }

    #[test]
    fn http_403_with_balance_keyword_is_insufficient_balance() {
        let e = classify_http_error(403, "账户余额不足", PROV, None);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::InsufficientBalance)
        );
    }

    #[test]
    fn http_403_without_balance_keyword_is_auth_failed() {
        let e = classify_http_error(403, "forbidden", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::AuthFailed));
    }

    #[test]
    fn http_401_is_auth_failed() {
        let e = classify_http_error(401, "unauthorized", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::AuthFailed));
        assert!(!e.is_capability_issue());
        assert!(e.should_failover());
    }

    #[test]
    fn http_404_is_model_not_found() {
        let e = classify_http_error(404, "model not found", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ModelNotFound));
    }

    #[test]
    fn http_400_context_length_is_capability_issue() {
        let e = classify_http_error(
            400,
            "This model's maximum context length is 8192 tokens",
            PROV,
            None,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ContextTooLong));
        assert!(e.is_capability_issue()); // 真能力问题
    }

    #[test]
    fn http_400_image_unsupported_is_modality_not_supported() {
        let e = classify_http_error(
            400,
            "image input is not supported by this model",
            PROV,
            None,
        );
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::ModalityNotSupported)
        );
        assert!(e.is_capability_issue());
    }

    #[test]
    fn http_400_anthropic_context_error_is_context_too_long() {
        // Anthropic 用 context_too_long 这个 type
        let e = classify_http_error(
            400,
            r#"{"type":"error","error":{"type":"context_too_long"}}"#,
            PROV,
            None,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ContextTooLong));
    }

    #[test]
    fn http_400_anthropic_invalid_image_is_modality() {
        let e = classify_http_error(400, "invalid_image: image format not supported", PROV, None);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::ModalityNotSupported)
        );
    }

    #[test]
    fn http_400_tool_unsupported_is_tool_use_not_supported() {
        let e = classify_http_error(400, "tools are not supported by this model", PROV, None);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::ToolUseNotSupported)
        );
    }

    #[test]
    fn http_400_content_filter_is_content_filtered() {
        let e = classify_http_error(400, "content_policy violation", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ContentFiltered));
    }

    #[test]
    fn http_400_generic_is_bad_request_not_capability() {
        let e = classify_http_error(400, "some random bad request", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::BadRequest));
        assert!(!e.is_capability_issue()); // 模糊 400 不写能力卡
    }

    #[test]
    fn http_413_is_context_too_long() {
        let e = classify_http_error(413, "payload too large", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ContextTooLong));
    }

    #[test]
    fn http_500_is_server_error_retryable() {
        let e = classify_http_error(500, "internal server error", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ServerError));
        assert!(e.is_retryable_provider_error());
        assert!(!e.is_capability_issue());
    }

    #[test]
    fn http_503_is_server_error() {
        let e = classify_http_error(503, "service unavailable", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ServerError));
    }

    #[test]
    fn http_unknown_status_is_unknown_kind() {
        let e = classify_http_error(418, "I'm a teapot", PROV, None);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::Unknown));
    }

    #[test]
    fn classify_redacts_secrets_from_body() {
        // redact_secrets 覆盖 sk- 前缀 token、Bearer 头、ENV=val 等。
        // 用一个确定会被脱敏的模式（sk- 开头的 token）。
        let e = classify_http_error(
            400,
            "error: invalid api key sk-1234567890abcdef1234567890abcdef",
            PROV,
            None,
        );
        let msg = e.provider_message().unwrap();
        assert!(
            !msg.contains("1234567890abcdef"),
            "secret leaked into error message: {msg}"
        );
    }

    #[test]
    fn classify_truncates_long_body() {
        let long_body = "x".repeat(10_000);
        let e = classify_http_error(400, &long_body, PROV, None);
        let msg = e.provider_message().unwrap();
        assert!(
            msg.chars().count() <= 500,
            "body not truncated: {} chars",
            msg.chars().count()
        );
    }

    #[test]
    fn classify_preserves_provider_name() {
        let e = classify_http_error(429, "rate limited", "my-deepseek", None);
        match e {
            CoreError::ProviderErrorTyped { provider, .. } => {
                assert_eq!(provider, "my-deepseek");
            }
            _ => panic!("expected typed error"),
        }
    }

    // ── classify_stream_error ──

    #[test]
    fn stream_rate_limit_event_classified() {
        let e = classify_stream_error("rate_limit_error", "Too many requests", PROV);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::RateLimited));
    }

    #[test]
    fn stream_overloaded_event_classified() {
        let e = classify_stream_error("overloaded_error", "Overloaded", PROV);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::Overloaded));
    }

    #[test]
    fn stream_api_error_is_server_error() {
        let e = classify_stream_error("api_error", "internal error", PROV);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::ServerError));
    }

    #[test]
    fn stream_unknown_falls_back_by_message() {
        let e = classify_stream_error("unknown", "rate limit exceeded", PROV);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::RateLimited));
    }

    #[test]
    fn stream_generic_is_stream_interrupted() {
        let e = classify_stream_error("unknown", "something went wrong", PROV);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::StreamInterrupted)
        );
    }

    // ── classify_stream_disconnect ──

    #[test]
    fn disconnect_with_output_is_stream_interrupted() {
        let e = classify_stream_disconnect(true, PROV);
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::StreamInterrupted)
        );
    }

    #[test]
    fn disconnect_without_output_is_empty_stream() {
        let e = classify_stream_disconnect(false, PROV);
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::EmptyStream));
    }

    // ── classify_provider_error ──

    #[test]
    fn legacy_empty_completion_is_empty_stream() {
        let e = classify_provider_error(
            CoreError::ProviderError(
                "empty completion (finish=stop, zero content); retrying".into(),
            ),
            PROV,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::EmptyStream));
        assert!(e.is_retryable_provider_error());
    }

    #[test]
    fn legacy_stream_error_is_stream_interrupted() {
        let e = classify_provider_error(
            CoreError::ProviderError("stream error: connection closed".into()),
            PROV,
        );
        assert_eq!(
            e.provider_kind(),
            Some(ProviderErrorKind::StreamInterrupted)
        );
    }

    #[test]
    fn legacy_timeout_message_is_timeout() {
        let e = classify_provider_error(
            CoreError::ProviderError("request timed out after 30s".into()),
            PROV,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::Timeout));
    }

    #[test]
    fn legacy_rate_limit_is_rate_limited() {
        let e = classify_provider_error(
            CoreError::ProviderError("429 too many requests".into()),
            PROV,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::RateLimited));
        assert!(!e.is_capability_issue()); // 防误杀
    }

    #[test]
    fn legacy_unknown_message_stays_unknown() {
        let e = classify_provider_error(
            CoreError::ProviderError("something odd happened".into()),
            PROV,
        );
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::Unknown));
    }

    #[test]
    fn classify_provider_error_is_idempotent_on_typed() {
        let typed = classify_http_error(429, "rate limited", PROV, None);
        let again = classify_provider_error(typed, PROV);
        // 已是 typed：原样透传，kind 不变。
        assert_eq!(again.provider_kind(), Some(ProviderErrorKind::RateLimited));
    }

    #[test]
    fn classify_provider_error_preserves_provider_name() {
        let e = classify_provider_error(
            CoreError::ProviderError("stream error: boom".into()),
            "my-provider",
        );
        match e {
            CoreError::ProviderErrorTyped { provider, .. } => {
                assert_eq!(provider, "my-provider");
            }
            _ => panic!("expected typed error"),
        }
    }

    #[test]
    fn classify_provider_error_passes_through_non_provider() {
        let e = classify_provider_error(CoreError::Cancelled, PROV);
        assert!(matches!(e, CoreError::Cancelled));
    }
}
