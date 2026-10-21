//! MCP 远程 server 的 OAuth 凭据存储：持久化到
//! `~/.dtcloud-code/mcp-credentials.json`，供 HTTP transport 取 bearer。
//!
//! 与 [`crate::auth`] 同构——本模块只负责磁盘形状与存储；OAuth 流程
//! （metadata 发现 + 本地回调 server + PKCE 授权码交换 + 刷新）在 CLI crate，
//! 因为 CLI 拥有 reqwest 与 axum。
//!
//! 凭据契约：access/refresh token 绝不进 `config.toml`、不进日志、不进错误
//! 输出。为此 [`McpCredential`] 的 `Debug` 实现把全部密文字段打码，写入走
//! [`atomic_write`]（unix 下 0600，临时文件即受限，避免半写/可读窗口）。

use crate::util::atomic_write;
use crate::util::paths::home_dir;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// 提前多少秒视为过期：避免请求与时钟赛跑。60s 是常见的 OAuth 时钟偏移
/// 容忍量级。
pub const EXPIRY_SKEW_SECS: u64 = 60;

/// 单个远程 MCP server 的 OAuth 凭据。
#[derive(Clone, Serialize, Deserialize)]
pub struct McpCredential {
    /// `[mcp_servers]` 里的 server 名，也是 store 的 key。
    pub server: String,
    /// metadata 发现所用的 issuer origin（仅用于诊断展示）。
    pub issuer: String,
    /// Bearer token。
    pub access_token: String,
    /// 刷新用 token（issuer 未返回时为空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// Token 类型（几乎总是 "Bearer"）。
    #[serde(default = "default_token_type")]
    pub token_type: String,
    /// 授予的 scope（空格分隔）。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub scope: String,
    /// 绝对过期时间（unix 秒）。`None` = issuer 未告知，不主动刷新。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// 最近一次落盘的 unix 秒。
    pub stored_at: u64,
    /// 预注册 OAuth client id（slice 2 的 DCR/CIMD 会回填）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// 预注册 client secret（PKCE 公共客户端留空）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// 刷新用的 token endpoint；登录时来自 SSRF 校验过的 metadata。
    pub token_endpoint: String,
}

/// `Debug` 打码：任何 `tracing::debug!("{:?}", cred)` 都不能泄漏 bearer。
impl fmt::Debug for McpCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpCredential")
            .field("server", &self.server)
            .field("issuer", &self.issuer)
            .field("access_token", &"<redacted>")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "<redacted>"),
            )
            .field("token_type", &self.token_type)
            .field("scope", &self.scope)
            .field("expires_at", &self.expires_at)
            .field("stored_at", &self.stored_at)
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "<redacted>"),
            )
            .field("token_endpoint", &self.token_endpoint)
            .finish()
    }
}

fn default_token_type() -> String {
    "Bearer".to_string()
}

/// 磁盘格式：server 名 → 凭据，一个文件容纳多个远程 server。
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct McpCredentialStore {
    #[serde(default)]
    pub credentials: BTreeMap<String, McpCredential>,
}

/// 凭据文件路径：`~/.dtcloud-code/mcp-credentials.json`。
#[must_use]
pub fn credential_store_path() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".dtcloud-code").join("mcp-credentials.json"))
}

/// 读取默认路径的 store；文件缺失 → 空 store。
#[must_use]
pub fn load_store() -> McpCredentialStore {
    match credential_store_path() {
        Some(path) => load_store_from(&path),
        None => McpCredentialStore::default(),
    }
}

/// 读取指定路径的 store。解析失败时告警并把坏文件改名为
/// `mcp-credentials.json.bak.<unix_secs>` 保留现场，返回空 store——
/// 与 `auth::load_store` 的恢复策略一致，避免下一次写入把待排查的
/// 内容直接覆盖掉。
#[must_use]
pub fn load_store_from(path: &Path) -> McpCredentialStore {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(_) => return McpCredentialStore::default(),
    };
    match serde_json::from_str(&text) {
        Ok(store) => store,
        Err(e) => {
            tracing::warn!(
                error = %e,
                path = %path.display(),
                "MCP credential store is corrupt; renaming to .bak and starting fresh"
            );
            let backup = path.with_extension(format!("json.bak.{}", crate::auth::now_secs()));
            let _ = std::fs::rename(path, &backup);
            McpCredentialStore::default()
        }
    }
}

/// 写入默认路径（目录按需创建）。
pub fn save_store(store: &McpCredentialStore) -> std::io::Result<()> {
    let path = credential_store_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "$HOME not set"))?;
    save_store_to(&path, store)
}

/// 写入指定路径：atomic（临时文件 + fsync + rename），unix 下 0600。
/// 路径注入版本供测试与诊断使用，避免测试触碰真实用户凭据。
pub fn save_store_to(path: &Path, store: &McpCredentialStore) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let text = serde_json::to_string_pretty(store)?;
    atomic_write(path, text.as_bytes())
}

/// 按 server 名取凭据。
#[must_use]
pub fn get_credential(server: &str) -> Option<McpCredential> {
    load_store().credentials.get(server).cloned()
}

/// 按路径 + server 名取凭据。
#[must_use]
pub fn get_credential_from(path: &Path, server: &str) -> Option<McpCredential> {
    load_store_from(path).credentials.get(server).cloned()
}

/// 写入/覆盖单条凭据。
pub fn save_credential(credential: &McpCredential) -> std::io::Result<()> {
    let path = credential_store_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "$HOME not set"))?;
    save_credential_to(&path, credential)
}

/// 写入/覆盖指定路径下的单条凭据。
pub fn save_credential_to(path: &Path, credential: &McpCredential) -> std::io::Result<()> {
    let mut store = load_store_from(path);
    store
        .credentials
        .insert(credential.server.clone(), credential.clone());
    save_store_to(path, &store)
}

/// 删除单条凭据。返回是否确有删除。
pub fn remove_credential(server: &str) -> std::io::Result<bool> {
    let path = credential_store_path()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "$HOME not set"))?;
    remove_credential_from(&path, server)
}

/// 删除指定路径下的单条凭据。
pub fn remove_credential_from(path: &Path, server: &str) -> std::io::Result<bool> {
    let mut store = load_store_from(path);
    let removed = store.credentials.remove(server).is_some();
    if removed {
        save_store_to(path, &store)?;
    }
    Ok(removed)
}

/// 是否应视为过期：留 [`EXPIRY_SKEW_SECS`] 余量；未知过期时间不算过期。
#[must_use]
pub fn is_expired(credential: &McpCredential, now: u64) -> bool {
    credential
        .expires_at
        .is_some_and(|expires_at| now.saturating_add(EXPIRY_SKEW_SECS) >= expires_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(server: &str, access: &str) -> McpCredential {
        McpCredential {
            server: server.into(),
            issuer: "https://mcp.example.com".into(),
            access_token: access.into(),
            refresh_token: Some("refresh-secret".into()),
            token_type: "Bearer".into(),
            scope: "mcp".into(),
            expires_at: Some(2_000_000_000),
            stored_at: 1_900_000_000,
            client_id: Some("client-abc".into()),
            client_secret: Some("client-secret-value".into()),
            token_endpoint: "https://mcp.example.com/token".into(),
        }
    }

    #[test]
    fn credential_round_trips_through_json() {
        let cred = fixture("linear", "tok");
        let json = serde_json::to_string(&cred).unwrap();
        let back: McpCredential = serde_json::from_str(&json).unwrap();
        assert_eq!(back.server, "linear");
        assert_eq!(back.access_token, "tok");
        assert_eq!(back.refresh_token.as_deref(), Some("refresh-secret"));
        assert_eq!(back.expires_at, Some(2_000_000_000));
    }

    #[test]
    fn store_serializes_empty_map() {
        let store = McpCredentialStore::default();
        let json = serde_json::to_string(&store).unwrap();
        assert_eq!(json, "{\"credentials\":{}}");
        let back: McpCredentialStore = serde_json::from_str(&json).unwrap();
        assert!(back.credentials.is_empty());
    }

    #[test]
    fn store_handles_multiple_servers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-credentials.json");
        save_credential_to(&path, &fixture("linear", "a")).unwrap();
        save_credential_to(&path, &fixture("notion", "b")).unwrap();

        let store = load_store_from(&path);
        assert_eq!(store.credentials.len(), 2);
        assert_eq!(
            get_credential_from(&path, "notion").map(|c| c.access_token),
            Some("b".into())
        );
        assert!(remove_credential_from(&path, "linear").unwrap());
        assert!(!remove_credential_from(&path, "linear").unwrap());
        assert_eq!(load_store_from(&path).credentials.len(), 1);
    }

    #[test]
    fn corrupt_store_is_renamed_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-credentials.json");
        std::fs::write(&path, "{not json").unwrap();

        assert!(load_store_from(&path).credentials.is_empty());
        assert!(!path.exists());
        let backups: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("mcp-credentials.json.bak.")
            })
            .collect();
        assert_eq!(backups.len(), 1, "corrupt file should be preserved as .bak");
    }

    #[test]
    fn debug_output_never_leaks_tokens() {
        let cred = fixture("linear", "super-secret-access");
        let debug = format!("{cred:?}");
        assert!(!debug.contains("super-secret-access"));
        assert!(!debug.contains("refresh-secret"));
        assert!(!debug.contains("client-secret-value"));
        assert!(debug.contains("<redacted>"));
    }

    #[test]
    fn expiry_honours_skew_and_unknown_expiry() {
        let mut cred = fixture("linear", "tok");
        assert!(!is_expired(&cred, 1_999_989_999));
        // 60s 余量内即视为过期，避免请求卡在边界上。
        assert!(is_expired(&cred, 1_999_999_950));
        assert!(is_expired(&cred, 2_000_000_100));
        cred.expires_at = None;
        assert!(!is_expired(&cred, u64::MAX));
    }

    #[cfg(unix)]
    #[test]
    fn saved_store_is_owner_only_and_leaves_no_tmp_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp-credentials.json");
        save_credential_to(&path, &fixture("linear", "tok")).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "credential file must be owner-only");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(std::result::Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "atomic write must not leave temp files"
        );
    }
}
