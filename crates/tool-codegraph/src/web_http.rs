//! 共享 HTTP 客户端与 SSRF 防护。
//!
//! 目标：阻止 agent 被 prompt-injection 诱导访问内网/云元数据地址，
//! 并对连接超时、请求超时、响应体大小做出硬性限制，避免慢速/超大响应
//! 导致 OOM 或无限阻塞。
//!
//! - 客户端禁用自动重定向，由 [`fetch_following_redirects`] 手动跟随
//!   并对每个 `Location` 目标重新做 SSRF 校验。
//! - SSRF 校验见 [`validate_url_ssrf`] / [`is_private_or_reserved`]。
//! - 响应体上限见 [`read_body_capped`]（流式读取，绝不一次性读入全部内容）。

use std::time::Duration;

use dtcloud_code_core::error::{CoreError, Result};
use std::sync::LazyLock;

/// 单个 URL 最多跟随的重定向次数（每次都会重新做 SSRF 校验）。
const MAX_REDIRECTS: usize = 5;

/// 响应体硬上限（5 MiB）。超过即截断并标记，防止恶意/被劫持服务器
/// 返回数 GB 响应把进程撑爆（OOM）。
pub const MAX_BODY_BYTES: usize = 5 * 1024 * 1024;

/// 共享 reqwest 客户端：禁用自动重定向，设置连接超时（10s）与请求总超时（30s）。
static HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .user_agent("Mozilla/5.0 (compatible; DTCode/0.1)")
        .build()
        .expect("failed to build shared reqwest client")
});

/// 获取共享 HTTP 客户端。
#[must_use]
pub fn shared_client() -> &'static reqwest::Client {
    &HTTP_CLIENT
}

pub use dtcloud_code_core::ssrf::{is_private_or_reserved, validate_url_ssrf};

/// 已读取的响应体（可能在 [`MAX_BODY_BYTES`] 处被截断）。
pub struct CappedBody {
    /// 响应体字节（最多 `cap` 字节）。
    pub bytes: Vec<u8>,
    /// 是否因超过上限而被截断。
    pub truncated: bool,
}

/// 以流式方式读取响应体，最多读取 `cap` 字节；超出即停止并标记 `truncated=true`。
///
/// **不**使用 `resp.bytes()`/`resp.text()`（会一次性把整个响应体读入内存），
/// 避免恶意/被劫持服务器返回超大响应导致 OOM。
pub async fn read_body_capped(mut resp: reqwest::Response, cap: usize) -> Result<CappedBody> {
    let mut buf: Vec<u8> = Vec::new();
    let mut truncated = false;
    loop {
        let chunk = match resp.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => {
                return Err(CoreError::ToolError(format!("read body failed: {e}")));
            }
        };
        let remaining = cap.saturating_sub(buf.len());
        if chunk.len() > remaining {
            if remaining > 0 {
                buf.extend_from_slice(&chunk[..remaining]);
            }
            truncated = true;
            break;
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(CappedBody {
        bytes: buf,
        truncated,
    })
}

/// 对 `start_url` 做 SSRF 校验后发起 GET，并在遇到 3xx 时手动跟随
/// （最多 `MAX_REDIRECTS` 次），每次对 `Location` 目标重新做 SSRF 校验。
///
/// 返回非重定向的最终响应（状态码是否成功由调用方判断）。
pub async fn fetch_following_redirects(start_url: &str) -> Result<reqwest::Response> {
    let mut current = validate_url_ssrf(start_url).await?;
    for _ in 0..MAX_REDIRECTS {
        let resp = HTTP_CLIENT
            .get(current.clone())
            .send()
            .await
            .map_err(|e| CoreError::ToolError(format!("request failed: {e}")))?;
        if resp.status().is_redirection() {
            let loc = resp
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    CoreError::ToolError("redirect response missing Location header".to_string())
                })?;
            let next = current
                .join(loc)
                .map_err(|e| CoreError::ToolError(format!("invalid redirect Location: {e}")))?;
            current = validate_url_ssrf(next.as_str()).await?;
            continue;
        }
        return Ok(resp);
    }
    Err(CoreError::ToolError(format!(
        "too many redirects (>{MAX_REDIRECTS})"
    )))
}
