//! 公众号激活：免费网关的带参二维码 + 设备激活状态查询。
//!
//! 参考 dtcloud_work_buddy `desktop/src-tauri/src/activation.rs` 的网关契约
//! （`dt-ai-gateway` openapi）移植到 core，serve 与 desktop Tauri 两端共用：
//! - `GET /v1/qrcode?device_id=` → `{"url": "..."}`，应用自行渲染二维码；
//! - `GET /v1/activation?device_id=` → 激活状态、今日额度、有效期。
//!
//! 网关不回传 openid/昵称（隐私设计），前端只展示设备维度的激活与额度。
//! v1 范围见 docs/plans/official_account_batch5.md（profile/redeem 未移植）。

use crate::error::{CoreError, Result};
use std::time::Duration;

/// `GET /v1/qrcode` 响应：带参二维码的目标 URL（scene = 本机 device_id）。
#[derive(Debug, serde::Deserialize, serde::Serialize)]
pub struct QrUrl {
    pub url: String,
}

/// `GET /v1/activation` 响应（网关 openapi 定义；字段全部带默认值兼容旧网关）。
#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct GatewayActivation {
    pub activated: bool,
    /// 用户等级中文名（探索者/领航员/…）；旧网关未回传时缺失。
    #[serde(default)]
    pub tier: Option<String>,
    pub daily_limit: i64,
    pub used_today: i64,
    pub remaining_today: i64,
    /// 无限额度模式；旧网关缺失时视为 false。
    #[serde(default)]
    pub unlimited: bool,
    pub trial_ends_at: Option<String>,
    #[serde(default)]
    pub tokens_today: Option<TokensToday>,
}

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct TokensToday {
    pub prompt: i64,
    pub completion: i64,
}

/// 拼网关接口 URL：base 形如 `.../v1`，接口为 `/v1/qrcode`、`/v1/activation`。
fn endpoint(base_url: &str, path: &str) -> String {
    format!("{}/{path}", base_url.trim_end_matches('/'))
}

/// 带设备 ID 查询参数 GET 网关并解析 JSON；非 2xx 读 body 截断拼错误。
/// 失败以 `CoreError::ProviderError` 返回（调用方展示给前端面板）。
async fn gateway_get<T: serde::de::DeserializeOwned>(
    base_url: &str,
    path: &str,
    device_id: &str,
) -> Result<T> {
    let url = endpoint(base_url, path);
    let resp = reqwest::Client::new()
        .get(&url)
        .query(&[("device_id", device_id)])
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| CoreError::ProviderError(format!("请求网关失败：{e}")))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| CoreError::ProviderError(format!("读取网关响应失败：{e}")))?;
    if !status.is_success() {
        let brief: String = text.chars().take(200).collect();
        return Err(CoreError::ProviderError(format!(
            "网关返回 {status}：{brief}"
        )));
    }
    serde_json::from_str(&text)
        .map_err(|e| CoreError::ProviderError(format!("解析网关响应失败：{e}")))
}

/// 获取公众号带参二维码 URL（scene = 本机 device_id，扫码关注即绑定本设备）。
pub async fn fetch_qrcode(base_url: &str, device_id: &str) -> Result<QrUrl> {
    gateway_get(base_url, "qrcode", device_id)
        .await
        .map_err(|e| CoreError::ProviderError(format!("获取公众号二维码失败：{e}")))
}

/// 查询本机设备的激活状态与今日额度（前端 3s 轮询用）。
pub async fn fetch_activation(base_url: &str, device_id: &str) -> Result<GatewayActivation> {
    gateway_get(base_url, "activation", device_id)
        .await
        .map_err(|e| CoreError::ProviderError(format!("查询激活状态失败：{e}")))
}

/// 把二维码 URL 渲染成 SVG（前端 `<img src="data:image/svg+xml;utf8,…">`
/// 内联展示，无需前端二维码库）。
pub fn render_qr_svg(url: &str) -> Result<String> {
    let code = qrcode::QrCode::with_error_correction_level(url, qrcode::EcLevel::L)
        .map_err(|e| CoreError::ProviderError(format!("二维码渲染失败：{e}")))?;
    Ok(code
        .render()
        .min_dimensions(240, 240)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// URL 拼接：base 尾斜杠被规整，不产生双斜杠。
    #[test]
    fn endpoint_joins_and_trims_trailing_slash() {
        assert_eq!(
            endpoint("https://gw.example.com/v1/", "qrcode"),
            "https://gw.example.com/v1/qrcode"
        );
        assert_eq!(
            endpoint("https://gw.example.com/v1", "activation"),
            "https://gw.example.com/v1/activation"
        );
    }

    /// activation 未激活样例（trial_ends_at null，无 unlimited → 默认 false）。
    #[test]
    fn activation_parses_inactive_sample() {
        let dto: GatewayActivation = serde_json::from_str(
            r#"{"activated":false,"tier":"探索者","daily_limit":20,"used_today":3,
                "remaining_today":17,"trial_ends_at":null,
                "tokens_today":{"prompt":1200,"completion":800}}"#,
        )
        .unwrap();
        assert!(!dto.activated);
        assert_eq!(dto.daily_limit, 20);
        assert_eq!(dto.remaining_today, 17);
        assert_eq!(dto.trial_ends_at, None);
        assert!(!dto.unlimited);
        assert_eq!(dto.tokens_today.as_ref().unwrap().prompt, 1200);
    }

    /// 激活样例：tier/有效期有值、tokens_today 允许缺失（旧网关兼容）。
    #[test]
    fn activation_parses_active_sample_without_tokens() {
        let dto: GatewayActivation = serde_json::from_str(
            r#"{"activated":true,"tier":"领航员","daily_limit":200,"used_today":5,
                "remaining_today":195,"trial_ends_at":"2026-09-17T00:00:00Z"}"#,
        )
        .unwrap();
        assert!(dto.activated);
        assert_eq!(dto.tier.as_deref(), Some("领航员"));
        assert_eq!(dto.trial_ends_at.as_deref(), Some("2026-09-17T00:00:00Z"));
        assert!(dto.tokens_today.is_none());

        // 更旧的网关：无 tier 字段 → None（前端回退"试用中"），不报错。
        let legacy: GatewayActivation = serde_json::from_str(
            r#"{"activated":true,"daily_limit":200,"used_today":5,
                "remaining_today":195,"trial_ends_at":null}"#,
        )
        .unwrap();
        assert_eq!(legacy.tier, None);
    }

    /// unlimited 三形态：true / false / 缺失（默认 false）。
    #[test]
    fn activation_parses_unlimited_flag() {
        let unlimited: GatewayActivation = serde_json::from_str(
            r#"{"activated":true,"daily_limit":4294967295,"used_today":5,
                "remaining_today":4294967295,"unlimited":true,"trial_ends_at":null}"#,
        )
        .unwrap();
        assert!(unlimited.unlimited);
        let legacy: GatewayActivation = serde_json::from_str(
            r#"{"activated":true,"daily_limit":20,"used_today":2,
                "remaining_today":18,"trial_ends_at":null}"#,
        )
        .unwrap();
        assert!(!legacy.unlimited);
    }

    /// qrcode 响应样例 + SVG 渲染冒烟（含 <svg> 且无网络依赖）。
    #[test]
    fn qrcode_url_parses_and_renders_svg() {
        let raw: QrUrl =
            serde_json::from_str(r#"{"url":"https://mp.weixin.qq.com/mp/qrcode?scene=abc"}"#)
                .unwrap();
        assert_eq!(raw.url, "https://mp.weixin.qq.com/mp/qrcode?scene=abc");
        let svg = render_qr_svg(&raw.url).unwrap();
        assert!(svg.contains("<svg"), "应含 <svg> 元素");
        assert!(svg.contains("width="));
    }
}
