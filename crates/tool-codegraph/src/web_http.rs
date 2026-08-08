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

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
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
        .user_agent("Mozilla/5.0 (compatible; DTCloud Code Agent/0.1)")
        .build()
        .expect("failed to build shared reqwest client")
});

/// 获取共享 HTTP 客户端。
#[must_use]
pub fn shared_client() -> &'static reqwest::Client {
    &HTTP_CLIENT
}

/// 判断一个 IP 是否属于内网/保留/链路本地等 agent 不应访问的范围。
///
/// 拒绝范围：
/// - 回环：`127.0.0.0/8`、`::1`
/// - 链路本地：`169.254.0.0/16`（含云元数据 `169.254.169.254`）、`fe80::/10`
/// - 私网：`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`
/// - 唯一本地地址（ULA）：`fc00::/7`
/// - 未指定地址、广播、多播、`0.0.0.0/8`、文档用途地址等
/// - IPv4 映射的 IPv6 地址（`::ffff:a.b.c.d`）按其内嵌 IPv4 判定
#[must_use]
pub fn is_private_or_reserved(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_v4_private_or_reserved(v4),
        IpAddr::V6(v6) => is_v6_private_or_reserved(&v6),
    }
}

fn is_v4_private_or_reserved(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_loopback() // 127.0.0.0/8
        || ip.is_private() // 10/8、172.16/12、192.168/16
        || ip.is_link_local() // 169.254/16（云元数据）
        || ip.is_unspecified() // 0.0.0.0
        || ip.is_broadcast() // 255.255.255.255
        || ip.is_documentation()
        || o[0] == 0 // 0.0.0.0/8 "this network"
}

fn is_v6_private_or_reserved(ip: &Ipv6Addr) -> bool {
    let s = ip.segments();
    if ip.is_loopback() // ::1
        || ip.is_unspecified() // ::
        || ip.is_multicast() // ff00::/8
        || (s[0] & 0xffc0) == 0xfe80 // fe80::/10 链路本地
        || (s[0] & 0xfe00) == 0xfc00
    // fc00::/7 ULA
    {
        return true;
    }
    // IPv4-mapped (::ffff:a.b.c.d)：按内嵌的 IPv4 判定。
    let o = ip.octets();
    let is_v4_mapped = o[0] == 0
        && o[1] == 0
        && o[2] == 0
        && o[3] == 0
        && o[4] == 0
        && o[5] == 0
        && o[6] == 0
        && o[7] == 0
        && o[8] == 0
        && o[9] == 0
        && o[10] == 0xff
        && o[11] == 0xff;
    if is_v4_mapped {
        return is_v4_private_or_reserved(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    false
}

/// 对原始 URL 做解析与 SSRF 校验，返回校验通过的 [`reqwest::Url`]。
///
/// 校验内容：
/// - 协议必须为 `http`/`https`（否则返回与历史一致的 "Only http/https" 错误）。
/// - 主机若为 IP 字面量，直接判定；否则解析 DNS 得到全部 A/AAAA 记录，
///   任一落入 [`is_private_or_reserved`] 的禁止范围即拒绝（防 DNS rebinding
///   到内网/元数据）。DNS 解析通过 `spawn_blocking` 调用同步
///   `ToSocketAddrs`，避免阻塞异步运行时。
pub async fn validate_url_ssrf(raw: &str) -> Result<reqwest::Url> {
    let url =
        reqwest::Url::parse(raw).map_err(|e| CoreError::ToolError(format!("invalid URL: {e}")))?;

    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(CoreError::ToolError(
            "Only http/https URLs are allowed".to_string(),
        ));
    }

    let host = url
        .host_str()
        .ok_or_else(|| CoreError::ToolError("URL has no host".to_string()))?;

    // IP 字面量：直接判定，无需 DNS。
    if let Ok(ip) = host.parse::<IpAddr>() {
        if is_private_or_reserved(ip) {
            return Err(CoreError::ToolError(format!(
                "URL host {ip} is a private/loopback/link-local address; access denied"
            )));
        }
        return Ok(url);
    }

    // 域名：解析全部 A/AAAA 记录，任一落入禁止范围即拒绝。
    let port = url.port_or_known_default().unwrap_or(80);
    let lookup = format!("{host}:{port}");
    let resolved = tokio::task::spawn_blocking(move || {
        std::net::ToSocketAddrs::to_socket_addrs(lookup.as_str())
    })
    .await
    .map_err(|e| CoreError::ToolError(format!("DNS resolution task failed: {e}")))?
    .map_err(|e| CoreError::ToolError(format!("DNS resolution failed for {host}: {e}")))?;

    let mut any = false;
    for sa in resolved {
        any = true;
        if is_private_or_reserved(sa.ip()) {
            return Err(CoreError::ToolError(format!(
                "{host} resolves to private/loopback/link-local address {}; access denied",
                sa.ip()
            )));
        }
    }
    if !any {
        return Err(CoreError::ToolError(format!(
            "DNS resolution returned no addresses for {host}"
        )));
    }
    Ok(url)
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    #[test]
    fn ipv4_loopback_blocked() {
        assert!(is_private_or_reserved("127.0.0.1".parse().unwrap()));
        assert!(is_private_or_reserved("127.255.255.254".parse().unwrap()));
    }

    #[test]
    fn ipv4_link_local_blocked() {
        // 云元数据端点。
        assert!(is_private_or_reserved("169.254.169.254".parse().unwrap()));
        assert!(is_private_or_reserved("169.254.0.1".parse().unwrap()));
    }

    #[test]
    fn ipv4_private_ranges_blocked() {
        assert!(is_private_or_reserved("10.0.0.1".parse().unwrap()));
        assert!(is_private_or_reserved("10.255.255.255".parse().unwrap()));
        assert!(is_private_or_reserved("172.16.0.1".parse().unwrap()));
        assert!(is_private_or_reserved("172.31.255.254".parse().unwrap()));
        assert!(is_private_or_reserved("192.168.1.1".parse().unwrap()));
        assert!(is_private_or_reserved("192.168.0.0".parse().unwrap()));
    }

    #[test]
    fn ipv4_misc_reserved_blocked() {
        assert!(is_private_or_reserved("0.0.0.0".parse().unwrap()));
        assert!(is_private_or_reserved("0.1.2.3".parse().unwrap())); // 0.0.0.0/8
        assert!(is_private_or_reserved("255.255.255.255".parse().unwrap()));
    }

    #[test]
    fn ipv6_special_blocked() {
        assert!(is_private_or_reserved(IpAddr::V6(Ipv6Addr::LOCALHOST))); // ::1
        assert!(is_private_or_reserved(IpAddr::V6(Ipv6Addr::UNSPECIFIED))); // ::
        assert!(is_private_or_reserved("fe80::1".parse().unwrap())); // 链路本地
        assert!(is_private_or_reserved("fc00::1".parse().unwrap())); // ULA
        assert!(is_private_or_reserved("fd00::1".parse().unwrap())); // ULA
        assert!(is_private_or_reserved("ff02::1".parse().unwrap())); // 多播
    }

    #[test]
    fn ipv4_mapped_ipv6_blocked() {
        // ::ffff:127.0.0.1 必须按内嵌 IPv4 判定为禁止。
        let mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
        assert!(is_private_or_reserved(mapped));
        let mapped_meta: IpAddr = "::ffff:169.254.169.254".parse().unwrap();
        assert!(is_private_or_reserved(mapped_meta));
    }

    #[test]
    fn public_addresses_allowed() {
        // 8.8.8.8（Google DNS）、1.1.1.1（Cloudflare）等公网地址不应被拦截。
        assert!(!is_private_or_reserved("8.8.8.8".parse().unwrap()));
        assert!(!is_private_or_reserved("1.1.1.1".parse().unwrap()));
        assert!(!is_private_or_reserved("172.15.0.1".parse().unwrap())); // 紧邻私网边界外侧
        assert!(!is_private_or_reserved("172.32.0.1".parse().unwrap())); // 紧邻私网边界外侧
        assert!(!is_private_or_reserved("11.0.0.1".parse().unwrap()));
        // 公网 IPv6（Cloudflare 2606:4700::）。
        assert!(!is_private_or_reserved("2606:4700::1".parse().unwrap()));
    }

    #[tokio::test]
    async fn validate_rejects_non_http_scheme() {
        let err = validate_url_ssrf("ftp://example.com/x").await.unwrap_err();
        assert!(err.to_string().contains("Only http/https"), "{err}");
        let err = validate_url_ssrf("file:///etc/passwd").await.unwrap_err();
        assert!(err.to_string().contains("Only http/https"), "{err}");
    }

    #[tokio::test]
    async fn validate_blocks_ip_literal_loopback() {
        let err = validate_url_ssrf("http://127.0.0.1/").await.unwrap_err();
        assert!(err.to_string().contains("access denied"), "{err}");
    }

    #[tokio::test]
    async fn validate_blocks_ip_literal_metadata() {
        let err = validate_url_ssrf("http://169.254.169.254/latest/meta-data/")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("access denied"), "{err}");
    }

    #[tokio::test]
    async fn validate_blocks_ipv6_loopback_literal() {
        let err = validate_url_ssrf("http://[::1]/").await.unwrap_err();
        assert!(err.to_string().contains("access denied"), "{err}");
    }
}
