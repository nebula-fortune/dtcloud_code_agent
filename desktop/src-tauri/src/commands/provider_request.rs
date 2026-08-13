//! 桌面端轻量 OpenAI 兼容请求的公共客户端。
//!
//! 完整 Agent 走 core provider 的重试链；补全、审查和 Figma 等轻量命令
//! 直接请求兼容端点，因此至少共享连接与总时长边界，避免 UI 无期限等待。

use std::sync::LazyLock;
use std::time::Duration;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

static API_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .expect("构建桌面 API HTTP 客户端失败")
});

pub(super) fn api_client() -> &'static reqwest::Client {
    &API_CLIENT
}

/// 向 OpenAI 兼容端点发送 JSON 请求，复用核心的重试和错误分类逻辑。
pub(super) async fn post_openai_request(
    provider_name: &str,
    base_url: &str,
    api_key: &str,
    body: &serde_json::Value,
) -> Result<reqwest::Response, String> {
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let cancel = tokio_util::sync::CancellationToken::new();
    dtcloud_code_core::provider_retry::send_with_retries(provider_name, &cancel, || {
        api_client()
            .post(&url)
            .header("Authorization", format!("Bearer {api_key}"))
            .header("Content-Type", "application/json")
            .json(body)
            .send()
    })
    .await
    .map_err(|e| e.to_string())
}
