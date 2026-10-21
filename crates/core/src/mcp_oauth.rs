//! 远程 MCP server 的 OAuth 客户端（Authorization Code + PKCE）。
//!
//! 覆盖 MCP 授权规范要求的发现链与令牌生命周期：
//! 1. 探测 server 的 401，从 `WWW-Authenticate` 的 `resource_metadata` 参数
//!    取受保护资源元数据地址（RFC 9728 §5）；
//! 2. 无提示时按 RFC 9728 的 well-known 路径插入变体探测
//!    `/.well-known/oauth-protected-resource`，取 `authorization_servers`；
//! 3. 对 issuer 依次尝试 `/.well-known/openid-configuration` 与
//!    `/.well-known/oauth-authorization-server`（RFC 8414，同样先路径插入）；
//! 4. 客户端身份：配置里预注册的 `oauth_client_id` 优先，否则对
//!    `registration_endpoint` 做动态注册（DCR，RFC 7591）；
//! 5. 本地回调 server 收授权码（PKCE S256，RFC 7636），交换/刷新令牌，
//!    凭据经 [`crate::mcp_auth`] 落盘。
//!
//! CIMD（RFC client-id metadata documents，draft 阶段）不实现：issuer 支持
//! 面窄且规范未定稿；预注册 client_id + DCR 已覆盖现网场景，后续按 issuer
//! 支持情况再评估。
//!
//! 与 [`crate::mcp_auth`] 的分工：那边只管磁盘形状与存储，这里只管流程。

use crate::auth::now_secs;
use crate::mcp_auth::{self, McpCredential};
use crate::util::redact_secrets;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

/// 授权回调整体等待上限。浏览器授权是人工步骤，10 分钟覆盖扫码/二步验证，
/// 超时后明确报错让用户重跑，而不是挂着连接。
const CALLBACK_DEADLINE: Duration = Duration::from_secs(600);

/// 授权探测用的 initialize 请求体协议版本。
const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// 登录入参。
#[derive(Debug, Clone)]
pub struct McpOAuthOptions {
    /// `[mcp_servers]` 里的 server 名（凭据存储的 key）。
    pub server_name: String,
    /// 远程 MCP server URL（http transport 的 `url` 字段）。
    pub server_url: String,
    /// 预注册 client id；`None` 时对 issuer 尝试 DCR。
    pub client_id: Option<String>,
    /// 覆盖 scope；`None` 时用 metadata 里的 `scopes_supported`。
    pub scope: Option<String>,
}

/// OAuth issuer（authorization server）元数据的本仓库所需子集。
#[derive(Debug, Clone, Deserialize)]
pub struct AuthorizationServerMetadata {
    pub issuer: String,
    #[serde(rename = "authorization_endpoint")]
    pub authorization_endpoint: String,
    #[serde(rename = "token_endpoint")]
    pub token_endpoint: String,
    #[serde(rename = "registration_endpoint")]
    pub registration_endpoint: Option<String>,
    #[serde(default, rename = "scopes_supported")]
    pub scopes_supported: Vec<String>,
}

/// token 端点响应（交换与刷新共用同一形状，RFC 6749 §5.1）。
#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub expires_in: Option<u64>,
}

/// RFC 9728 受保护资源元数据的所需子集。
#[derive(Debug, Deserialize)]
struct ProtectedResourceMetadata {
    #[serde(default, rename = "authorization_servers")]
    authorization_servers: Vec<String>,
    #[serde(default, rename = "scopes_supported")]
    scopes_supported: Vec<String>,
}

/// DCR 响应（RFC 7591 §3.2.1）。secret 仅在 issuer 强制签发时出现。
#[derive(Debug, Deserialize)]
struct RegistrationResponse {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
}

/// 完整登录流程：发现 → 客户端注册 → 浏览器授权（PKCE）→ 交换 → 落盘。
///
/// 成功返回落盘后的凭据；失败返回人类可读错误（含失败环节）。
pub async fn login(opts: &McpOAuthOptions) -> Result<McpCredential, String> {
    let client = http_client()?;
    let (meta, resource_scopes) = discover_authorization_server(&client, &opts.server_url).await?;

    // 先绑定回调端口再做 DCR：redirect_uri 用精确端口注册。RFC 8252 §7.3 允许
    // loopback 任意端口，但并非所有 issuer 实现都遵守；精确注册兼容严格校验
    // redirect_uri 的实现。
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("binding local OAuth callback listener failed: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("reading callback listener address failed: {e}"))?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let (client_id, client_secret) = match opts.client_id.as_deref() {
        Some(id) if !id.is_empty() => (id.to_string(), None),
        _ => {
            let reg = dynamic_register(&client, &meta, &redirect_uri).await?;
            (reg.client_id, reg.client_secret)
        }
    };

    let verifier = pkce_verifier();
    let challenge = pkce_challenge(&verifier);
    let state = oauth_state();

    // scope 优先级：显式配置 > 受保护资源声明 > issuer 声明 > 空。
    let scope = opts
        .scope
        .clone()
        .filter(|s| !s.is_empty())
        .or_else(|| non_empty_joined(&resource_scopes))
        .or_else(|| non_empty_joined(&meta.scopes_supported))
        .unwrap_or_default();

    let authorize_url = build_authorize_url(
        &meta.authorization_endpoint,
        &client_id,
        &redirect_uri,
        &scope,
        &state,
        &challenge,
        &opts.server_url,
    );
    eprintln!(
        "\n正在为 MCP server '{}' 向 issuer {} 请求授权。\n若浏览器未自动打开，请手动访问：\n  {authorize_url}\n",
        opts.server_name, meta.issuer
    );
    if !open_browser(&authorize_url) {
        eprintln!("（无法自动打开浏览器，请复制上面的地址到浏览器完成授权）");
    }

    let code = match tokio::time::timeout(
        CALLBACK_DEADLINE,
        wait_for_authorization_code(listener, state),
    )
    .await
    {
        Ok(result) => result?,
        Err(_) => {
            return Err(format!(
                "timed out after {CALLBACK_DEADLINE:?} waiting for the OAuth callback; re-run `mcp login` to retry"
            ))
        }
    };

    let token = exchange_authorization_code(
        &client,
        &meta.token_endpoint,
        &client_id,
        client_secret.as_deref(),
        &code,
        &redirect_uri,
        &verifier,
        &opts.server_url,
    )
    .await?;

    let credential = credential_from_token(
        &opts.server_name,
        &meta,
        &client_id,
        client_secret.as_deref(),
        &token,
    );
    mcp_auth::save_credential(&credential)
        .map_err(|e| format!("saving MCP credential failed: {e}"))?;
    eprintln!(
        "✓ MCP '{}' 已登录（issuer {}）{}",
        opts.server_name,
        credential.issuer,
        match credential.expires_at {
            Some(expires_at) => format!("，token 过期时间 {expires_at}（unix 秒）"),
            None => String::new(),
        }
    );
    Ok(credential)
}

/// 用凭据里的 refresh_token 换新令牌（RFC 6749 §6）。
///
/// 只做网络请求与凭据拼装，不落盘——调用方（CLI 登录、plugin 适配器）
/// 决定持久化路径。
pub async fn refresh_tokens(
    client: &Client,
    credential: &McpCredential,
) -> Result<McpCredential, String> {
    let refresh_token = credential.refresh_token.as_deref().ok_or_else(|| {
        format!(
            "credential for '{}' has no refresh_token; re-run `dtcode mcp login {}`",
            credential.server, credential.server
        )
    })?;
    let client_id = credential.client_id.as_deref().ok_or_else(|| {
        format!(
            "credential for '{}' has no client_id; re-run `dtcode mcp login {}`",
            credential.server, credential.server
        )
    })?;
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", refresh_token.to_string()),
        ("client_id", client_id.to_string()),
    ];
    if let Some(secret) = credential.client_secret.as_deref() {
        form.push(("client_secret", secret.to_string()));
    }
    let token = post_token_request(client, &credential.token_endpoint, &form).await?;
    Ok(McpCredential {
        server: credential.server.clone(),
        issuer: credential.issuer.clone(),
        access_token: token.access_token,
        // RFC 6749 §6：刷新响应未携带新 refresh_token 时保留旧值。
        refresh_token: token
            .refresh_token
            .or_else(|| credential.refresh_token.clone()),
        token_type: token
            .token_type
            .unwrap_or_else(|| credential.token_type.clone()),
        scope: token.scope.unwrap_or_else(|| credential.scope.clone()),
        expires_at: token.expires_in.map(|s| now_secs().saturating_add(s)),
        stored_at: now_secs(),
        token_endpoint: credential.token_endpoint.clone(),
        client_id: credential.client_id.clone(),
        client_secret: credential.client_secret.clone(),
    })
}

/// 发现 authorization server 并返回其元数据 + 受保护资源声明的 scopes。
pub async fn discover_authorization_server(
    client: &Client,
    server_url: &str,
) -> Result<(AuthorizationServerMetadata, Vec<String>), String> {
    let server = checked_url(server_url).await?;

    // ① 401 的 WWW-Authenticate 提示优先（RFC 9728 §5），server 明确告知
    //    metadata 地址时不必再猜 well-known 变体。
    let hint = probe_resource_metadata_hint(client, &server).await;
    let mut resource_scopes = Vec::new();
    let issuer = match hint.as_deref() {
        Some(hint_url) => {
            let protected = fetch_protected_resource_metadata(client, hint_url).await?;
            resource_scopes = protected.scopes_supported;
            protected.authorization_servers.into_iter().next()
        }
        None => {
            // ② 无提示：按 RFC 9728 路径插入变体探测；都失败不硬报错，
            //    走回落 issuer（部分部署没有受保护资源元数据）。
            let mut found = None;
            for candidate in well_known_candidates(server.as_str(), "oauth-protected-resource") {
                match fetch_protected_resource_metadata(client, &candidate).await {
                    Ok(protected) => {
                        found = Some(protected);
                        break;
                    }
                    Err(e) => {
                        tracing::debug!(candidate = %candidate, error = %e, "no protected-resource metadata here")
                    }
                }
            }
            match found {
                Some(protected) => {
                    resource_scopes = protected.scopes_supported;
                    protected.authorization_servers.into_iter().next()
                }
                None => {
                    // 宽松取舍：单域名部署（MCP server 自身即 issuer）常无
                    // 受保护资源元数据，回落 server origin。该回落仍受
                    // [`checked_url`] 约束，不会扩大到内网/云 metadata 地址。
                    Some(server.origin().ascii_serialization())
                }
            }
        }
    };
    let Some(issuer) = issuer else {
        return Err(
            "protected-resource metadata contains no authorization_servers; cannot determine the OAuth issuer"
                .to_string(),
        );
    };

    let meta = fetch_authorization_server_metadata(client, &issuer).await?;
    Ok((meta, resource_scopes))
}

/// 读取 issuer 元数据：openid-configuration 优先，oauth-authorization-server
/// 兜底；每个 well-known 段先试 RFC 8414 路径插入变体再试 origin 级。
pub async fn fetch_authorization_server_metadata(
    client: &Client,
    issuer: &str,
) -> Result<AuthorizationServerMetadata, String> {
    let mut last_error = String::from("no candidate tried");
    for segment in ["openid-configuration", "oauth-authorization-server"] {
        for candidate in well_known_candidates(issuer, segment) {
            match fetch_json(client, &candidate).await {
                Ok(value) => match serde_json::from_value::<AuthorizationServerMetadata>(value) {
                    Ok(meta) => return Ok(meta),
                    Err(e) => {
                        last_error = format!("metadata at {candidate} has unexpected shape: {e}")
                    }
                },
                Err(e) => last_error = e,
            }
        }
    }
    Err(format!(
        "no OAuth/OpenID metadata found for issuer '{issuer}' (tried openid-configuration and oauth-authorization-server): {last_error}"
    ))
}

/// DCR：POST registration_endpoint。预注册 client_id 与 DCR 二选一，两者
/// 都不可用时给出可操作的错误。
async fn dynamic_register(
    client: &Client,
    meta: &AuthorizationServerMetadata,
    redirect_uri: &str,
) -> Result<RegistrationResponse, String> {
    let Some(endpoint) = meta.registration_endpoint.as_deref() else {
        return Err(format!(
            "issuer '{}' exposes no registration_endpoint and no pre-registered client id is configured; \
             register a public client at the issuer and set `oauth_client_id` on this [mcp_servers] entry",
            meta.issuer
        ));
    };
    let payload = serde_json::json!({
        "client_name": "dtcloud-code",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "application_type": "web",
    });
    let endpoint = checked_url(endpoint).await?;
    let response = client
        .post(endpoint.as_str())
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("dynamic client registration request failed: {e}"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!(
            "dynamic client registration at {endpoint} returned {status}: {}",
            redacted(&body)
        ));
    }
    serde_json::from_str::<RegistrationResponse>(&body).map_err(|e| {
        format!(
            "registration response at {endpoint} is not parseable: {e} (body: {})",
            redacted(&body)
        )
    })
}

/// 授权码交换（PKCE S256）。`resource` 携带 MCP server URL（RFC 8707）。
#[allow(clippy::too_many_arguments)] // form-encoded OAuth params; a params struct adds no clarity
async fn exchange_authorization_code(
    client: &Client,
    token_endpoint: &str,
    client_id: &str,
    client_secret: Option<&str>,
    code: &str,
    redirect_uri: &str,
    code_verifier: &str,
    resource: &str,
) -> Result<TokenResponse, String> {
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
        ("client_id", client_id.to_string()),
        ("redirect_uri", redirect_uri.to_string()),
        ("code_verifier", code_verifier.to_string()),
        ("resource", resource.to_string()),
    ];
    if let Some(secret) = client_secret {
        form.push(("client_secret", secret.to_string()));
    }
    post_token_request(client, token_endpoint, &form).await
}

/// token 端点请求的公共出口：SSRF 校验、错误体脱敏、空 access_token 拒收。
async fn post_token_request(
    client: &Client,
    token_endpoint: &str,
    form: &[(&str, String)],
) -> Result<TokenResponse, String> {
    let endpoint = checked_url(token_endpoint).await?;
    let response = client
        .post(endpoint.as_str())
        .form(form)
        .send()
        .await
        .map_err(|e| format!("token endpoint {endpoint} request failed: {e}"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        // Never surface the response body: OAuth error bodies may echo
        // code/token fragments and the shared redaction heuristic cannot
        // cover every real key shape. Over-redact on purpose.
        return Err(token_failure_error(&endpoint, status, &body));
    }
    let token: TokenResponse = serde_json::from_str(&body)
        .map_err(|e| format!("token endpoint {endpoint} returned unparseable JSON: {e}"))?;
    if token.access_token.is_empty() {
        return Err(format!(
            "token endpoint {endpoint} returned no access_token"
        ));
    }
    Ok(token)
}

/// 读取受保护资源元数据并解析。
async fn fetch_protected_resource_metadata(
    client: &Client,
    url: &str,
) -> Result<ProtectedResourceMetadata, String> {
    let value = fetch_json(client, url).await?;
    serde_json::from_value::<ProtectedResourceMetadata>(value)
        .map_err(|e| format!("protected-resource metadata at {url} has unexpected shape: {e}"))
}

/// GET 一个 JSON 文档（SSRF 校验 + 状态码 + 脱敏错误）。
async fn fetch_json(client: &Client, url: &str) -> Result<Value, String> {
    let url = checked_url(url).await?;
    let response = client
        .get(url.as_str())
        .send()
        .await
        .map_err(|e| format!("GET {url} failed: {e}"))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("GET {url} returned {status}: {}", redacted(&body)));
    }
    serde_json::from_str(&body).map_err(|e| format!("GET {url} returned invalid JSON: {e}"))
}

/// 向 server 发一个最小 initialize 请求，401 时从 `WWW-Authenticate` 里
/// 提取 `resource_metadata` 提示。非 401/无提示返回 `None`（不视为失败，
/// 由调用方走 well-known 探测）。
async fn probe_resource_metadata_hint(client: &Client, server: &Url) -> Option<String> {
    let probe = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "dtcloud-code", "version": env!("CARGO_PKG_VERSION") },
        },
    });
    let response = client
        .post(server.as_str())
        .json(&probe)
        .send()
        .await
        .ok()?;
    if response.status() != StatusCode::UNAUTHORIZED {
        return None;
    }
    let header = response
        .headers()
        .get(reqwest::header::WWW_AUTHENTICATE)?
        .to_str()
        .ok()?
        .to_string();
    parse_resource_metadata_hint(&header)
}

/// `WWW-Authenticate: Bearer realm="…", resource_metadata="https://…"` 中
/// 提取 resource_metadata 参数（带引号或裸 token 两种形式）。
fn parse_resource_metadata_hint(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    let idx = lower.find("resource_metadata")?;
    let rest = header[idx + "resource_metadata".len()..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let value = if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        &quoted[..end]
    } else {
        rest.split(',').next().unwrap_or("").trim()
    };
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// SSRF 边界：所有出网 URL 都要过这里。
///
/// 业务取舍：本地 MCP server（127.0.0.1/::1）是合法部署目标，而
/// [`crate::ssrf::validate_url_ssrf`] 一律拒绝 loopback，会让本机场景无法
/// 登录；故 loopback 字面量直接放行，其余主机全部走严格校验（内网、链路
/// 本地、云 metadata 地址仍然被拒）。issuer/token 端点来自 server 返回的
/// metadata，是潜在的 SSRF 跳板，正因如此不能跳过校验。
async fn checked_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|e| format!("invalid URL '{raw}': {e}"))?;
    let host = url
        .host_str()
        .ok_or_else(|| format!("URL '{raw}' has no host"))?
        .trim_matches(|c| c == '[' || c == ']');
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        if ip.is_loopback() {
            return Ok(url);
        }
    }
    crate::ssrf::validate_url_ssrf(raw)
        .await
        .map_err(|e| format!("SSRF check rejected '{raw}': {e}"))
}

/// 元客户端：元数据请求有 30s 上限，登录流程不应在无响应 server 上无限挂起。
fn http_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("building HTTP client failed: {e}"))
}

/// 构造 well-known 候选地址（RFC 8414 §2 / RFC 9728 §3.1 的路径插入规则）：
/// 带路径的 base 先试插入变体再试 origin 级；无路径只有 origin 级。
fn well_known_candidates(base: &str, segment: &str) -> Vec<String> {
    let Ok(url) = Url::parse(base) else {
        return Vec::new();
    };
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_matches('/');
    if path.is_empty() {
        vec![format!("{origin}/.well-known/{segment}")]
    } else {
        vec![
            format!("{origin}/.well-known/{segment}/{path}"),
            format!("{origin}/.well-known/{segment}"),
        ]
    }
}

/// RFC 7636 verifier：3 枚 UUIDv4 去连字符 = 96 个 `[0-9a-f]` 字符，
/// 熵约 366 bit，满足规范要求的 ≥256 bit；复用 uuid 依赖避免引入 rand。
fn pkce_verifier() -> String {
    (0..3)
        .map(|_| Uuid::new_v4().simple().to_string())
        .collect()
}

/// RFC 7636 S256 challenge：BASE64URL-ENCODE(SHA256(ASCII(verifier)))，无 padding。
fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// state：2 枚 UUIDv4 去连字符，64 字符，够 CSRF 强度。
fn oauth_state() -> String {
    (0..2)
        .map(|_| Uuid::new_v4().simple().to_string())
        .collect()
}

fn build_authorize_url(
    authorization_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
    state: &str,
    code_challenge: &str,
    resource: &str,
) -> String {
    let mut url = format!(
        "{}?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        authorization_endpoint,
        urlencode(client_id),
        urlencode(redirect_uri),
        urlencode(state),
        urlencode(code_challenge),
    );
    if !scope.is_empty() {
        url.push_str("&scope=");
        url.push_str(&urlencode(scope));
    }
    // RFC 8707 resource indicator：MCP 规范要求把 MCP server URL 作为
    // resource 传给 issuer，让签发的 token audience 绑定到该资源。
    url.push_str("&resource=");
    url.push_str(&urlencode(resource));
    url
}

fn credential_from_token(
    server_name: &str,
    meta: &AuthorizationServerMetadata,
    client_id: &str,
    client_secret: Option<&str>,
    token: &TokenResponse,
) -> McpCredential {
    McpCredential {
        server: server_name.to_string(),
        issuer: meta.issuer.clone(),
        access_token: token.access_token.clone(),
        refresh_token: token.refresh_token.clone(),
        token_type: token
            .token_type
            .clone()
            .unwrap_or_else(|| "Bearer".to_string()),
        scope: token.scope.clone().unwrap_or_default(),
        expires_at: token.expires_in.map(|s| now_secs().saturating_add(s)),
        stored_at: now_secs(),
        client_id: Some(client_id.to_string()),
        client_secret: client_secret.map(str::to_string),
        token_endpoint: meta.token_endpoint.clone(),
    }
}

/// 一次性本地回调 server：收 `GET /callback?code=…&state=…`（或 error）。
///
/// 首个落在 /callback 的请求决定结果（成功/授权失败/state 不匹配都终结
/// 等待，与 `login.rs` 的行为一致）；其余路径回 404/405 后继续等。
async fn wait_for_authorization_code(
    listener: TcpListener,
    expected_state: String,
) -> Result<String, String> {
    loop {
        let (mut stream, _) = listener
            .accept()
            .await
            .map_err(|e| format!("callback listener failed: {e}"))?;
        let request_line = read_request_line(&mut stream).await?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let (path, query) = match target.split_once('?') {
            Some((p, q)) => (p, q),
            None => (target, ""),
        };
        if !method.eq_ignore_ascii_case("GET") {
            respond(
                &mut stream,
                "405 Method Not Allowed",
                "only GET is expected",
            )
            .await;
            continue;
        }
        if path != "/callback" {
            respond(
                &mut stream,
                "404 Not Found",
                "unknown path; expecting /callback",
            )
            .await;
            continue;
        }

        let mut code: Option<String> = None;
        let mut state: Option<String> = None;
        let mut error: Option<String> = None;
        let mut error_description: Option<String> = None;
        for pair in query.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (key, value) = match pair.split_once('=') {
                Some((k, v)) => (k, v),
                None => (pair, ""),
            };
            match percent_decode(key).as_str() {
                "code" => code = Some(percent_decode(value)),
                "state" => state = Some(percent_decode(value)),
                "error" => error = Some(percent_decode(value)),
                "error_description" => error_description = Some(percent_decode(value)),
                _ => {}
            }
        }

        let outcome = match (error, code, state) {
            (Some(err), _, _) => {
                let description = error_description.unwrap_or_default();
                respond(
                    &mut stream,
                    "400 Bad Request",
                    &format!("Authorization failed: {err} {description}"),
                )
                .await;
                Err(format!("authorization failed: {err} ({description})"))
            }
            (None, Some(code), Some(state)) if state == expected_state => {
                respond(
                    &mut stream,
                    "200 OK",
                    "Authorized ✓ — you can close this window and return to the terminal.",
                )
                .await;
                Ok(code)
            }
            (None, Some(_), _) => {
                respond(
                    &mut stream,
                    "400 Bad Request",
                    "State mismatch — possible CSRF; authorization rejected.",
                )
                .await;
                Err("OAuth state mismatch (possible CSRF); authorization rejected".to_string())
            }
            (None, None, _) => {
                respond(&mut stream, "400 Bad Request", "Missing code parameter.").await;
                Err("callback carried no authorization code".to_string())
            }
        };
        return outcome;
    }
}

/// 读请求头（截断于首个空行或 8 KiB），返回请求行。
async fn read_request_line(stream: &mut TcpStream) -> Result<String, String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream
            .read(&mut chunk)
            .await
            .map_err(|e| format!("reading callback request failed: {e}"))?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|window| window == b"\r\n\r\n") || buf.len() > 8192 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&buf);
    Ok(text.lines().next().unwrap_or("").to_string())
}

/// 写一段最小 HTML 响应。写失败不传播——连接可能已被浏览器侧关闭。
async fn respond(stream: &mut TcpStream, status: &str, message: &str) {
    let html = format!(
        "<html><body><h2>{message}</h2><p>You can close this window and return to the terminal.</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.flush().await;
}

/// query 值解码：`+` 视为空格，`%XX` 按字节还原；非法序列原样保留。
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(h), Some(l)) => {
                        out.push(((h << 4) | l) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// RFC 3986 unreserved 之外的字符全部百分号编码（空格用 %20，不用 +）。
fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Failure text for token-endpoint calls: HTTP status plus the standard
/// `error` short code only. The response body is never surfaced - OAuth
/// error bodies may echo code/token fragments and redact_secrets' length
/// heuristic (sk- tail >= 20) cannot cover every real key shape; we
/// would rather over-redact here.
fn token_failure_error(endpoint: &reqwest::Url, status: reqwest::StatusCode, body: &str) -> String {
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.get("error")
                .and_then(|e| e.as_str())
                .map(|s| s.to_string())
        })
        .map(|code| format!(" (error: {code})"))
        .unwrap_or_default();
    format!("token endpoint {endpoint} returned {status}{code}")
}
fn redacted(body: &str) -> String {
    redact_secrets(body).into_owned()
}

/// scope 列表非空时按空格拼接，否则 None（让上层回退到下一优先级）。
fn non_empty_joined(scopes: &[String]) -> Option<String> {
    let joined = scopes.join(" ");
    if joined.is_empty() {
        None
    } else {
        Some(joined)
    }
}

/// 打开默认浏览器（尽力而为；headless 环境返回 false，用户走手抄 URL）。
/// `Command::spawn` 不等待进程，异步上下文里不会阻塞。
fn open_browser(url: &str) -> bool {
    #[cfg(target_os = "macos")]
    let command = ("open", vec![url]);
    #[cfg(all(unix, not(target_os = "macos")))]
    let command = ("xdg-open", vec![url]);
    #[cfg(target_os = "windows")]
    let command = ("cmd", vec!["/C", "start", "", url]);
    std::process::Command::new(command.0)
        .args(&command.1)
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[test]
    fn pkce_challenge_matches_rfc7636_vector() {
        // RFC 7636 Appendix B 的官方测试向量。
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        assert_eq!(
            pkce_challenge(verifier),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn verifier_meets_rfc7636_shape() {
        let verifier = pkce_verifier();
        assert_eq!(verifier.len(), 96);
        assert!(verifier.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(verifier, pkce_verifier());
    }

    #[test]
    fn well_known_candidates_insert_path_then_fall_back() {
        assert_eq!(
            well_known_candidates("https://a.example.com/mcp/v1", "oauth-protected-resource"),
            vec![
                "https://a.example.com/.well-known/oauth-protected-resource/mcp/v1",
                "https://a.example.com/.well-known/oauth-protected-resource",
            ]
        );
        assert_eq!(
            well_known_candidates("https://a.example.com", "openid-configuration"),
            vec!["https://a.example.com/.well-known/openid-configuration"]
        );
    }

    #[test]
    fn resource_metadata_hint_parses_quoted_and_bare_values() {
        assert_eq!(
            parse_resource_metadata_hint(
                r#"Bearer realm="mcp", resource_metadata="https://x.example.com/.well-known/oauth-protected-resource""#
            ),
            Some("https://x.example.com/.well-known/oauth-protected-resource".to_string())
        );
        assert_eq!(
            parse_resource_metadata_hint(
                "Bearer resource_metadata=https://x/.well-known/oauth-protected-resource"
            ),
            Some("https://x/.well-known/oauth-protected-resource".to_string())
        );
        assert_eq!(parse_resource_metadata_hint("Bearer realm=\"mcp\""), None);
    }

    #[test]
    fn authorize_url_carries_pkce_and_resource() {
        let url = build_authorize_url(
            "https://idp.example.com/authorize",
            "cid",
            "http://127.0.0.1:9/callback",
            "mcp read",
            "st",
            "chal",
            "https://mcp.example.com/mcp",
        );
        assert!(url.starts_with("https://idp.example.com/authorize?"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=cid"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A9%2Fcallback"));
        assert!(url.contains("code_challenge=chal"));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains("scope=mcp%20read"));
        assert!(url.contains("resource=https%3A%2F%2Fmcp.example.com%2Fmcp"));
    }

    #[test]
    fn percent_decode_handles_plus_and_escapes() {
        assert_eq!(percent_decode("a%20b+c"), "a b c");
        assert_eq!(percent_decode("%E4%B8%AD"), "中");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[tokio::test]
    async fn discovery_follows_www_authenticate_hint_to_issuer_metadata() {
        let issuer = MockServer::start().await;
        let resource = MockServer::start().await;

        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401).insert_header(
                "WWW-Authenticate",
                format!(
                    r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource/mcp""#,
                    resource.uri()
                ),
            ))
            .mount(&resource)
            .await;
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-protected-resource/mcp"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "resource": format!("{}/mcp", resource.uri()),
                "authorization_servers": [issuer.uri()],
                "scopes_supported": ["mcp:read", "mcp:write"],
            })))
            .mount(&resource)
            .await;
        Mock::given(method("GET"))
            .and(path("/.well-known/openid-configuration"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": issuer.uri(),
                "authorization_endpoint": format!("{}/authorize", issuer.uri()),
                "token_endpoint": format!("{}/token", issuer.uri()),
                "registration_endpoint": format!("{}/register", issuer.uri()),
                "scopes_supported": ["openid"],
            })))
            .mount(&issuer)
            .await;

        let (meta, scopes) = discover_authorization_server(
            &http_client().unwrap(),
            &format!("{}/mcp", resource.uri()),
        )
        .await
        .unwrap();
        assert_eq!(meta.issuer, issuer.uri());
        assert_eq!(
            meta.authorization_endpoint,
            format!("{}/authorize", issuer.uri())
        );
        assert_eq!(meta.token_endpoint, format!("{}/token", issuer.uri()));
        assert_eq!(scopes, vec!["mcp:read", "mcp:write"]);
    }

    #[tokio::test]
    async fn discovery_falls_back_to_origin_issuer_without_protected_resource() {
        let server = MockServer::start().await;
        // 401 但不带 WWW-Authenticate；protected-resource well-known 未挂载（404）。
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/.well-known/oauth-authorization-server"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "issuer": server.uri(),
                "authorization_endpoint": format!("{}/authorize", server.uri()),
                "token_endpoint": format!("{}/token", server.uri()),
            })))
            .mount(&server)
            .await;

        let (meta, scopes) = discover_authorization_server(
            &http_client().unwrap(),
            &format!("{}/mcp", server.uri()),
        )
        .await
        .unwrap();
        assert_eq!(meta.issuer, server.uri());
        assert_eq!(meta.token_endpoint, format!("{}/token", server.uri()));
        assert!(scopes.is_empty());
    }

    #[tokio::test]
    async fn dynamic_register_posts_client_metadata_and_returns_secret() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/register"))
            .and(body_partial_json(serde_json::json!({
                "redirect_uris": ["http://127.0.0.1:9/callback"],
                "grant_types": ["authorization_code", "refresh_token"],
                "token_endpoint_auth_method": "none",
            })))
            .respond_with(ResponseTemplate::new(201).set_body_json(serde_json::json!({
                "client_id": "dc-1",
                "client_secret": "dc-secret",
            })))
            .mount(&server)
            .await;
        let meta = AuthorizationServerMetadata {
            issuer: server.uri(),
            authorization_endpoint: format!("{}/authorize", server.uri()),
            token_endpoint: format!("{}/token", server.uri()),
            registration_endpoint: Some(format!("{}/register", server.uri())),
            scopes_supported: Vec::new(),
        };
        let registration = dynamic_register(
            &http_client().unwrap(),
            &meta,
            "http://127.0.0.1:9/callback",
        )
        .await
        .unwrap();
        assert_eq!(registration.client_id, "dc-1");
        assert_eq!(registration.client_secret.as_deref(), Some("dc-secret"));
    }

    #[tokio::test]
    async fn dynamic_register_without_endpoint_names_the_config_fix() {
        let meta = AuthorizationServerMetadata {
            issuer: "https://idp.example.com".to_string(),
            authorization_endpoint: "https://idp.example.com/authorize".to_string(),
            token_endpoint: "https://idp.example.com/token".to_string(),
            registration_endpoint: None,
            scopes_supported: Vec::new(),
        };
        let error = dynamic_register(
            &http_client().unwrap(),
            &meta,
            "http://127.0.0.1:9/callback",
        )
        .await
        .unwrap_err();
        assert!(error.contains("oauth_client_id"), "got: {error}");
    }

    #[tokio::test]
    async fn exchange_authorization_code_sends_pkce_and_parses_token() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=the-code"))
            .and(body_string_contains("code_verifier=the-verifier"))
            .and(body_string_contains(
                "resource=https%3A%2F%2Fmcp.example.com%2Fmcp",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "at-1",
                "refresh_token": "rt-1",
                "token_type": "Bearer",
                "expires_in": 3600,
                "scope": "mcp",
            })))
            .mount(&server)
            .await;

        let token = exchange_authorization_code(
            &http_client().unwrap(),
            &format!("{}/token", server.uri()),
            "cid",
            None,
            "the-code",
            "http://127.0.0.1:9/callback",
            "the-verifier",
            "https://mcp.example.com/mcp",
        )
        .await
        .unwrap();
        assert_eq!(token.access_token, "at-1");
        assert_eq!(token.refresh_token.as_deref(), Some("rt-1"));
        assert_eq!(token.expires_in, Some(3600));
    }

    #[tokio::test]
    async fn refresh_posts_refresh_grant_and_keeps_old_refresh_token_when_absent() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=rt-old"))
            .and(body_string_contains("client_id=cid"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "at-2",
                "token_type": "Bearer",
                "expires_in": 60,
            })))
            .mount(&server)
            .await;

        let credential = McpCredential {
            server: "linear".to_string(),
            issuer: server.uri(),
            access_token: "old-at".to_string(),
            refresh_token: Some("rt-old".to_string()),
            token_type: "Bearer".to_string(),
            scope: "mcp".to_string(),
            expires_at: Some(now_secs().saturating_sub(10)),
            stored_at: 1,
            client_id: Some("cid".to_string()),
            client_secret: None,
            token_endpoint: format!("{}/token", server.uri()),
        };
        let updated = refresh_tokens(&http_client().unwrap(), &credential)
            .await
            .unwrap();
        assert_eq!(updated.access_token, "at-2");
        assert_eq!(updated.refresh_token.as_deref(), Some("rt-old"));
        assert_eq!(updated.client_id.as_deref(), Some("cid"));
        let expires_at = updated.expires_at.unwrap_or(0);
        assert!(
            expires_at > now_secs(),
            "expires_at {expires_at} should be in the future"
        );
    }

    #[tokio::test]
    async fn refresh_without_refresh_token_or_client_id_errors_clearly() {
        let credential = McpCredential {
            server: "linear".to_string(),
            issuer: "https://idp.example.com".to_string(),
            access_token: "old-at".to_string(),
            refresh_token: None,
            token_type: "Bearer".to_string(),
            scope: String::new(),
            expires_at: None,
            stored_at: 1,
            client_id: Some("cid".to_string()),
            client_secret: None,
            token_endpoint: "https://idp.example.com/token".to_string(),
        };
        let error = refresh_tokens(&http_client().unwrap(), &credential)
            .await
            .unwrap_err();
        assert!(error.contains("refresh_token"), "got: {error}");
    }

    #[tokio::test]
    async fn token_error_bodies_are_redacted() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_string(
                r#"{"error":"invalid_grant","error_description":"code=sk-live-abcdef123456"}"#,
            ))
            .mount(&server)
            .await;
        let error = exchange_authorization_code(
            &http_client().unwrap(),
            &format!("{}/token", server.uri()),
            "cid",
            None,
            "the-code",
            "http://127.0.0.1:9/callback",
            "the-verifier",
            "https://mcp.example.com/mcp",
        )
        .await
        .unwrap_err();
        assert!(!error.contains("sk-live-abcdef123456"), "got: {error}");
    }
}
