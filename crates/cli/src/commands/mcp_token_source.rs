//! MCP OAuth 凭据适配器（Batch 6.1 接线）：把 `mcp_auth` 的磁盘凭据接到
//! plugin http transport 要求的 [`McpTokenSource`]。
//!
//! 构造条件：启动连接时按 server 名查到磁盘凭据才构造（见
//! [`credential_token_source`]）；没有凭据的 server 保持匿名/静态头行为不变。
//! 刷新成功后回写凭据文件，下次进程启动直接复用新 token，无需重新登录。
//!
//! 并发约束：同一 server 的并发 401 会并发进入刷新——不加锁时两个刷新
//! 都拿同一个旧 refresh_token，issuer 轮换策略下第二次必然失败。用互斥锁
//! 把「读凭据 → 刷新 → 回写」串成临界区，锁内重读（double-check：前一个
//! 任务可能已经刷新并落盘）。

use dtcloud_code_core::mcp_auth::{self, McpCredential};
use dtcloud_code_plugin::transport::http::McpTokenSource;
use std::sync::Arc;
use tokio::sync::Mutex;

/// 单个 server 的凭据适配器。每次调用都从磁盘读最新凭据——多进程场景下
/// 手动 `dtcode mcp login` / `logout` 的变更即时生效，无需进程内缓存失效逻辑。
pub struct CredentialTokenSource {
    server: String,
    /// 串行化「刷新→回写」临界区，防止并发 401 双花 refresh token。
    refresh_lock: Mutex<()>,
}

impl CredentialTokenSource {
    fn new(server: &str) -> Self {
        Self {
            server: server.to_string(),
            refresh_lock: Mutex::new(()),
        }
    }

    /// 磁盘读凭据。异步路径里不直接做阻塞文件 I/O——凭据是小 JSON 文件，
    /// 放 `spawn_blocking`；加载失败如实传播，让 transport 层上报为 token error。
    async fn load_credential(&self) -> Result<Option<McpCredential>, String> {
        let server = self.server.clone();
        let credential = tokio::task::spawn_blocking(move || mcp_auth::get_credential(&server))
            .await
            .map_err(|e| format!("MCP credential load task failed: {e}"))?;
        Ok(credential)
    }

    /// 刷新并回写。回写失败只告警不失败——本次请求仍可用内存中的新 token
    /// 完成，下次 401 会再刷一次；改成硬失败反而会把「凭据已到手」的请求
    /// 一并打掉。刷新本身的失败（网络/issuer 拒绝）如实传播。
    async fn refresh_and_store(&self, credential: McpCredential) -> Result<Option<String>, String> {
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| format!("building MCP refresh client failed: {e}"))?;
        let updated = dtcloud_code_core::mcp_oauth::refresh_tokens(&client, &credential).await?;
        let for_save = updated.clone();
        let saved = tokio::task::spawn_blocking(move || mcp_auth::save_credential(&for_save)).await;
        match saved {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                server = %self.server,
                %error,
                "刷新后的 MCP 凭据回写失败；本次会话继续使用内存中的新 token"
            ),
            Err(error) => tracing::warn!(
                server = %self.server,
                %error,
                "MCP 凭据回写任务执行失败；本次会话继续使用内存中的新 token"
            ),
        }
        Ok(Some(updated.access_token))
    }
}

#[async_trait::async_trait]
impl McpTokenSource for CredentialTokenSource {
    /// 当前访问凭据；已知过期先刷新。凭据不存在（未登录/已 logout）返回
    /// `Ok(None)`——匿名 server 必须继续工作，这不是错误。
    async fn access_token(&self) -> Result<Option<String>, String> {
        let Some(credential) = self.load_credential().await? else {
            return Ok(None);
        };
        if !mcp_auth::is_expired(&credential, dtcloud_code_core::auth::now_secs()) {
            return Ok(Some(credential.access_token));
        }
        // 已知过期：进临界区刷新；锁内重读——并发任务可能已刷新并回写，
        // 直接采用它的结果，避免双花 refresh token。
        let _guard = self.refresh_lock.lock().await;
        let Some(credential) = self.load_credential().await? else {
            return Ok(None);
        };
        if !mcp_auth::is_expired(&credential, dtcloud_code_core::auth::now_secs()) {
            return Ok(Some(credential.access_token));
        }
        if credential.refresh_token.is_none() {
            return Err(format!(
                "MCP server '{}' credential expired and not refreshable; re-run `dtcode mcp login {}`",
                self.server, self.server
            ));
        }
        self.refresh_and_store(credential).await
    }

    /// 401 后强制刷新一次；无刷新凭据返回 `Ok(None)`，transport 层回落
    /// 报告原始 401（与 trait 约定一致）。
    async fn refresh(&self) -> Result<Option<String>, String> {
        let _guard = self.refresh_lock.lock().await;
        let Some(credential) = self.load_credential().await? else {
            return Ok(None);
        };
        if credential.refresh_token.is_none() {
            return Ok(None);
        }
        self.refresh_and_store(credential).await
    }
}

/// 启动连接时按 server 名探测磁盘凭据：命中才构造适配器，否则 `None`
/// 保持匿名/静态头行为（stdio server 不会走到 http 分支）。探测本身放
/// `spawn_blocking`（读凭据文件）；探测任务异常时降级为无凭据并告警，
/// 不让单个 server 的凭据问题阻塞整个 MCP 连接。
pub async fn credential_token_source(server: &str) -> Option<Arc<dyn McpTokenSource>> {
    let name = server.to_string();
    let probe =
        tokio::task::spawn_blocking(move || mcp_auth::get_credential(&name).is_some()).await;
    match probe {
        Ok(true) => Some(Arc::new(CredentialTokenSource::new(server)) as Arc<dyn McpTokenSource>),
        Ok(false) => None,
        Err(error) => {
            tracing::warn!(
                server = %server,
                %error,
                "MCP 凭据探测失败；本次连接不带 OAuth token source（匿名/静态头）"
            );
            None
        }
    }
}
