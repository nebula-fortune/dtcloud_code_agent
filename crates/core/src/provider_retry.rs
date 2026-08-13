//! Provider HTTP 重试/退避——共享实现。
//!
//! `provider-openai` / `provider-claude` 原本各自维护一份近乎逐行相同的
//! 重试逻辑（`MAX_RETRIES` / `parse_retry_after_ms` / 429·408·5xx 判定 /
//! 指数退避），历史上已出现过"改一处忘一处"的漂移。本模块把这套逻辑
//! 收敛成一份：
//!
//! - [`MAX_RETRIES`] / [`RETRY_BASE_MS`] / [`RETRY_MAX_MS`]：重试参数
//! - [`parse_retry_after_ms`]：解析 `Retry-After` 头（仅数字秒形式）
//! - [`is_retryable_status`]：可重试状态码判定（429 / 408 / 5xx）
//! - [`retry_backoff_ms`]：指数退避时长 `base * 2^(attempt-1)`，封顶 MAX
//! - [`send_with_retries`]：重试循环骨架——只对"建立请求/拿到响应头"
//!   阶段重试；拿到 2xx Response 即返回，交给上层流式解析（半截流无法重试）。
//!   `send()` 另套 [`RESPONSE_HEADER_TIMEOUT`]（等响应头，120s，与 SSE
//!   idle 超时对齐），错误响应读 body 套 [`ERROR_BODY_TIMEOUT`]（30s）——
//!   reqwest 的 connect_timeout 救不了"连上后不发数据"的半开连接。
//!
//! 错误分类复用 [`crate::provider_error_classify`]：重试耗尽 / 不可重试的
//! 响应产出带 `ProviderErrorKind` 的 typed error，供降级链决策。

use std::future::Future;
use std::time::Duration;

use crate::error::{CoreError, ProviderErrorKind, Result};
use crate::provider_error_classify::{classify_connect_error, classify_http_error};
use tokio_util::sync::CancellationToken;

/// 最多重试次数（不含首次尝试），即可重试错误最多再重试这么多次。
pub const MAX_RETRIES: u32 = 3;
/// 指数退避基准（毫秒），实际退避为 `base_ms * 2^(attempt-1)`。
pub const RETRY_BASE_MS: u64 = 500;
/// 指数退避封顶（毫秒）。
pub const RETRY_MAX_MS: u64 = 8_000;

/// 等待响应头的超时：reqwest 的 `connect_timeout` 只管 TCP/TLS 建立，
/// 连上之后服务器迟迟不发响应头（半开连接、provider 挂起）时 `send()`
/// 会永久挂起。与 SSE idle 超时（`crate::sse::DEFAULT_SSE_IDLE_TIMEOUT`
/// = 120s）对齐。
const RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(120);
/// 读取错误响应 body 的超时：非 2xx 时读 body 组装错误信息，body 流
/// 挂住不能再等——超时后只靠状态码分类。
const ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(30);

/// Parse the `Retry-After` header into a millisecond delay. Supports the
/// numeric form (`<seconds>`; `<http-date>` is also valid per RFC 7231
/// but we only consume the seconds form — http-date is rare in practice
/// from LLM providers). Returns `None` if the header is absent, malformed,
/// or would exceed `RETRY_MAX_MS` (so a misbehaving server can't lock us
/// out for hours).
///
/// 参数取 `HeaderMap` 而非整个 `reqwest::Response`，方便单测构造。
pub fn parse_retry_after_ms(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let raw = headers.get("retry-after")?.to_str().ok()?;
    let seconds: u64 = raw.trim().parse().ok()?;
    let ms = seconds.saturating_mul(1000).min(RETRY_MAX_MS);
    Some(ms)
}

/// 429（限流）/ 408（超时）/ 5xx（服务端错）才重试；其它 4xx 立即报错。
/// `is_server_error()` 覆盖 500/502/503/504 及其它 5xx；408 在 LLM
/// provider 上罕见，但判定代价极低。
pub fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    let code = status.as_u16();
    code == 429 || code == 408 || status.is_server_error()
}

/// 第 `attempt` 次尝试失败后的退避时长（毫秒），`attempt` 从 1 开始：
/// 500 → 1000 → 2000 → 4000 → 8000（封顶）。
pub fn retry_backoff_ms(attempt: u32) -> u64 {
    // saturating_* 防极大 attempt（理论上不会发生，重试次数有上限）溢出 panic。
    RETRY_BASE_MS
        .saturating_mul(2u64.saturating_pow(attempt.saturating_sub(1)))
        .min(RETRY_MAX_MS)
}

/// 带重试地发送一个 HTTP 请求，拿到 2xx 响应头即返回。
///
/// `send` 闭包每次被调用都会重建并发送一次请求（header/body 的构造差异
/// 留在各 provider 的闭包里）。重试策略：
///
/// - 连接级错误（`reqwest::Error`）：重试，耗尽后走 [`classify_connect_error`]
/// - 非 2xx 且 [`is_retryable_status`]：尊重 `Retry-After`，否则指数退避
/// - 非 2xx 且不可重试，或重试耗尽：读 body 后走 [`classify_http_error`]
///
/// 重试前显式 `drop(r)` 释放响应体，让底层连接能被下一次尝试复用
/// （两个 provider 统一此行为）。
pub async fn send_with_retries<F, Fut>(
    provider_name: &str,
    cancel: &CancellationToken,
    mut send: F,
) -> Result<reqwest::Response>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = std::result::Result<reqwest::Response, reqwest::Error>>,
{
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        // `send()` 只受 reqwest connect_timeout 保护——TCP 连上后服务器
        // 不发响应头会永久挂起（TUI「思考中」卡死的根因）。套一层等响应头
        // 超时，超时按可重试网络错误走退避。
        let response = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(CoreError::Cancelled),
            response = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, send()) => response,
        };
        match response {
            Ok(Ok(r)) if r.status().is_success() => return Ok(r),
            Ok(Ok(r)) => {
                let status = r.status();
                if !is_retryable_status(status) || attempt > MAX_RETRIES {
                    // 重试耗尽——在 drop 响应前先解析 Retry-After，
                    // 让熔断器能动态冷却（商汤 5h 窗口场景）。
                    let retry_after_secs = parse_retry_after_ms(r.headers()).map(|ms| ms / 1000);
                    // body 读取也可能挂住（服务器发了头不发体）——超时后
                    // 只靠状态码组装错误，不能再等。
                    let text = tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Err(CoreError::Cancelled),
                        body = tokio::time::timeout(ERROR_BODY_TIMEOUT, r.text()) => match body {
                            Ok(t) => t.unwrap_or_default(),
                            Err(_) => format!(
                                "<error body read timed out after {}s>",
                                ERROR_BODY_TIMEOUT.as_secs()
                            ),
                        },
                    };
                    // 结构化错误：把状态码 + body + Retry-After 交给
                    // 共享分类函数，产出带 ProviderErrorKind 的 typed error，
                    // 供降级链/能力卡校准做"该重试/该降级/该记能力卡"的决策。
                    // 脱敏 + 截断在 classify_http_error 内部完成。
                    return Err(classify_http_error(
                        status.as_u16(),
                        &text,
                        provider_name,
                        retry_after_secs,
                    ));
                }
                // Honor `Retry-After` if the server sent it (typically on
                // 429). Format is either `<seconds>` or `<http-date>`; we
                // accept the numeric form and fall back to exponential
                // backoff otherwise. Capped at RETRY_MAX_MS so a
                // misbehaving server can't lock us out for hours.
                let retry_after_ms = parse_retry_after_ms(r.headers());
                tracing::warn!(
                    %status,
                    attempt,
                    retry_after_ms = ?retry_after_ms,
                    "可重试的 API 错误，指数退避后重试"
                );
                // Drop the response body so the connection
                // can be reused for the next attempt.
                drop(r);
                let backoff_ms = retry_after_ms.unwrap_or_else(|| retry_backoff_ms(attempt));
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(CoreError::Cancelled),
                    () = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                }
            }
            Ok(Err(e)) => {
                if attempt > MAX_RETRIES {
                    // 结构化错误：reqwest 连接级错误统一走共享分类，
                    // 区分 Network / Timeout，供降级链判断。
                    return Err(classify_connect_error(&e, provider_name));
                }
                tracing::warn!(error = %e, attempt, "连接级错误，指数退避后重试");
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(CoreError::Cancelled),
                    () = tokio::time::sleep(Duration::from_millis(retry_backoff_ms(attempt))) => {}
                }
            }
            Err(_elapsed) => {
                if attempt > MAX_RETRIES {
                    // 等响应头超时：连接级错误里没有对应的 reqwest::Error
                    // 可借（tokio 的 Elapsed 不是 reqwest 错误），直接产出
                    // Timeout typed error，语义与 classify_connect_error 的
                    // is_timeout 分支一致（瞬态、不写能力卡、可降级）。
                    return Err(CoreError::ProviderErrorTyped {
                        kind: ProviderErrorKind::Timeout,
                        status: None,
                        message: format!(
                            "timed out waiting for response headers after {}s",
                            RESPONSE_HEADER_TIMEOUT.as_secs()
                        ),
                        provider: provider_name.to_string(),
                        retry_after_secs: None,
                    });
                }
                tracing::warn!(
                    attempt,
                    timeout_secs = RESPONSE_HEADER_TIMEOUT.as_secs(),
                    "等待响应头超时，指数退避后重试"
                );
                tokio::select! {
                    biased;
                    () = cancel.cancelled() => return Err(CoreError::Cancelled),
                    () = tokio::time::sleep(Duration::from_millis(retry_backoff_ms(attempt))) => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue};

    fn headers_with_retry_after(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_str(value).unwrap());
        h
    }

    // ── parse_retry_after_ms ──

    #[test]
    fn retry_after_absent_returns_none() {
        assert_eq!(parse_retry_after_ms(&HeaderMap::new()), None);
    }

    #[test]
    fn retry_after_numeric_seconds() {
        let h = headers_with_retry_after("5");
        assert_eq!(parse_retry_after_ms(&h), Some(5_000));
    }

    #[test]
    fn retry_after_trims_whitespace() {
        let h = headers_with_retry_after(" 3 ");
        assert_eq!(parse_retry_after_ms(&h), Some(3_000));
    }

    #[test]
    fn retry_after_zero_is_zero() {
        let h = headers_with_retry_after("0");
        assert_eq!(parse_retry_after_ms(&h), Some(0));
    }

    #[test]
    fn retry_after_capped_at_max() {
        // 100s > RETRY_MAX_MS(8s) → 封顶，防恶意服务器把我们锁死数小时。
        let h = headers_with_retry_after("100");
        assert_eq!(parse_retry_after_ms(&h), Some(RETRY_MAX_MS));
    }

    #[test]
    fn retry_after_malformed_returns_none() {
        let h = headers_with_retry_after("abc");
        assert_eq!(parse_retry_after_ms(&h), None);
    }

    #[test]
    fn retry_after_negative_returns_none() {
        let h = headers_with_retry_after("-1");
        assert_eq!(parse_retry_after_ms(&h), None);
    }

    #[test]
    fn retry_after_http_date_not_supported() {
        // RFC 7231 的 http-date 形式不消费——实践中 LLM provider 几乎不用。
        let h = headers_with_retry_after("Wed, 21 Oct 2015 07:28:00 GMT");
        assert_eq!(parse_retry_after_ms(&h), None);
    }

    // ── is_retryable_status ──

    #[test]
    fn retryable_statuses() {
        for code in [429u16, 408, 500, 502, 503, 504, 599] {
            let status = reqwest::StatusCode::from_u16(code).unwrap();
            assert!(is_retryable_status(status), "{code} should be retryable");
        }
    }

    #[test]
    fn non_retryable_statuses() {
        for code in [200u16, 400, 401, 402, 403, 404, 413, 418] {
            let status = reqwest::StatusCode::from_u16(code).unwrap();
            assert!(
                !is_retryable_status(status),
                "{code} should not be retryable"
            );
        }
    }

    // ── retry_backoff_ms ──

    #[test]
    fn backoff_sequence_doubles_and_caps() {
        let seq: Vec<u64> = (1..=6).map(retry_backoff_ms).collect();
        assert_eq!(seq, vec![500, 1_000, 2_000, 4_000, 8_000, 8_000]);
    }

    #[test]
    fn backoff_large_attempt_does_not_overflow() {
        assert_eq!(retry_backoff_ms(100), RETRY_MAX_MS);
        assert_eq!(retry_backoff_ms(u32::MAX), RETRY_MAX_MS);
    }

    // ── send_with_retries 超时路径 ──
    // start_paused 冻结 tokio 虚拟时钟：120s/30s 超时与退避 sleep 都立即
    // 到期，测试不需要真的等。

    #[tokio::test(start_paused = true)]
    async fn header_timeout_retries_then_fails_with_timeout_kind() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;

        let calls = Arc::new(AtomicU32::new(0));
        let calls_in_send = calls.clone();
        let cancel = CancellationToken::new();
        let err = send_with_retries("test-provider", &cancel, move || {
            calls_in_send.fetch_add(1, Ordering::SeqCst);
            // 服务器连上后永不发响应头——修复前这里会永久挂起。
            std::future::pending::<std::result::Result<reqwest::Response, reqwest::Error>>()
        })
        .await
        .unwrap_err();

        assert_eq!(err.provider_kind(), Some(ProviderErrorKind::Timeout));
        assert!(
            err.to_string().contains("timed out"),
            "错误信息必须含 timeout 语义: {err}"
        );
        // 首次尝试 + MAX_RETRIES 次重试，每次都触发头超时。
        assert_eq!(calls.load(Ordering::SeqCst), MAX_RETRIES + 1);
    }

    #[tokio::test(start_paused = true)]
    async fn error_body_read_timeout_falls_back_to_status_classification() {
        // 服务器发了 400 响应头但 body 流永不产出——`r.text()` 会挂住，
        // 超时后只靠状态码分类（400 无关键词 → BadRequest）。
        let cancel = CancellationToken::new();
        let err = send_with_retries("test-provider", &cancel, move || {
            let body = reqwest::Body::wrap_stream(futures::stream::pending::<
                std::result::Result<Vec<u8>, reqwest::Error>,
            >());
            let resp =
                reqwest::Response::from(http::Response::builder().status(400).body(body).unwrap());
            std::future::ready(Ok(resp))
        })
        .await
        .unwrap_err();

        assert_eq!(err.provider_kind(), Some(ProviderErrorKind::BadRequest));
        assert!(
            err.to_string().contains("timed out"),
            "应标注 body 读取超时: {err}"
        );
    }

    #[tokio::test]
    async fn cancellation_aborts_response_header_wait_immediately() {
        let cancel = CancellationToken::new();
        cancel.cancel();

        let err = send_with_retries("test-provider", &cancel, || {
            std::future::pending::<std::result::Result<reqwest::Response, reqwest::Error>>()
        })
        .await
        .unwrap_err();

        assert!(matches!(err, CoreError::Cancelled));
    }

    #[tokio::test(start_paused = true)]
    async fn cancellation_aborts_retry_backoff() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::sync::Arc;

        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let attempts = Arc::new(AtomicU32::new(0));
        let attempts_in_send = attempts.clone();
        let task = tokio::spawn(async move {
            send_with_retries("test-provider", &cancel, move || {
                attempts_in_send.fetch_add(1, Ordering::SeqCst);
                let response = reqwest::Response::from(
                    http::Response::builder().status(503).body("").unwrap(),
                );
                std::future::ready(Ok(response))
            })
            .await
        });
        tokio::task::yield_now().await;
        trigger.cancel();

        assert!(matches!(task.await.unwrap(), Err(CoreError::Cancelled)));
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
    }
}
