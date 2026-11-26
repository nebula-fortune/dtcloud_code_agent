//! `dtcode mcp` — 远程 MCP server 的 OAuth 凭据管理（Batch 6.1）。
//!
//! 三个子命令：
//! - `mcp login <server>`：对 config 里 `[mcp_servers]` 的 http 条目跑
//!   完整 OAuth 流程（metadata 发现 + PKCE + 本地回调），凭据落
//!   `~/.dtcloud-code/mcp-auth.json`（由 [`dtcloud_code_core::mcp_oauth`] 执行）。
//! - `mcp status`：列出已存凭据与过期状态（不打印 token——凭据值永不出日志）。
//! - `mcp logout <server>`：删除指定 server 的凭据。
//!
//! 启动连接侧的消费在 `plugin_tools.rs::CredentialTokenSource`：磁盘上命中
//! 凭据的 http server 自动带 token source，过期自动刷新并回写。

use clap::Subcommand;
use dtcloud_code_core::mcp_oauth::McpOAuthOptions;

/// Subcommands for `dtcode mcp`.
#[derive(Subcommand, Debug, Clone)]
pub enum McpAction {
    /// 对远程 MCP server 执行 OAuth 登录（浏览器授权 + 本地回调）。
    Login {
        /// `[mcp_servers]` 中 transport = "http" 的 server 名。
        server: String,
    },
    /// 列出已持久化的 MCP OAuth 凭据与过期状态。
    Status,
    /// 删除指定 server 的 OAuth 凭据（下次连接回落匿名/静态头）。
    Logout {
        /// 要登出的 server 名（与 `mcp login` 的参数一致）。
        server: String,
    },
    /// 作为 MCP server 运行（stdio）：只读工具面暴露给上游宿主（batch11）。
    Serve,
}

/// Run an `mcp` subcommand.
pub async fn run(action: McpAction) -> anyhow::Result<()> {
    match action {
        McpAction::Login { server } => login(&server).await,
        McpAction::Status => status(),
        McpAction::Logout { server } => logout(&server),
        McpAction::Serve => super::mcp_serve::serve().await,
    }
}

/// 找到目标 server 条目并执行 OAuth 流程。stdio server 拒绝（无 OAuth 面）；
/// 条目级 `oauth_client_id`（预注册）优先，缺省走 issuer metadata 自动发现/DCR。
async fn login(server: &str) -> anyhow::Result<()> {
    let config = dtcloud_code_config::loader::load_or_auto(None);
    let entry = config
        .mcp_servers
        .iter()
        .find(|s| s.name == server)
        .ok_or_else(|| {
            let known: Vec<&str> = config.mcp_servers.iter().map(|s| s.name.as_str()).collect();
            if known.is_empty() {
                anyhow::anyhow!(
                    "MCP server '{server}' not found; config has no mcp_servers entries"
                )
            } else {
                anyhow::anyhow!(
                    "MCP server '{server}' not found; configured servers: {}",
                    known.join(", ")
                )
            }
        })?;
    if entry.transport != "http" {
        anyhow::bail!(
            "MCP server '{server}' uses transport '{}' — OAuth login only applies to http servers",
            entry.transport
        );
    }
    if entry.url.is_empty() {
        anyhow::bail!("MCP server '{server}' has no url configured");
    }

    let options = McpOAuthOptions {
        server_name: entry.name.clone(),
        server_url: entry.url.clone(),
        client_id: entry.oauth_client_id.clone(),
        scope: None,
    };
    dtcloud_code_core::mcp_oauth::login(&options)
        .await
        .map_err(|e| anyhow::anyhow!(e))?;
    eprintln!("✓ mcp '{server}' is now authorized — reconnect (restart dtcode) to pick it up");
    Ok(())
}

/// 列出凭据快照。只展示元数据（issuer/scope/过期），token 值不落输出。
fn status() -> anyhow::Result<()> {
    let store = dtcloud_code_core::mcp_auth::load_store();
    let now = dtcloud_code_core::auth::now_secs();
    if store.credentials.is_empty() {
        println!("No MCP OAuth credentials stored. Run `dtcode mcp login <server>` to authorize a remote MCP server.");
        return Ok(());
    }
    println!("MCP OAuth credentials ({}):", store.credentials.len());
    for (server, cred) in &store.credentials {
        let state = if dtcloud_code_core::mcp_auth::is_expired(cred, now) {
            "expired"
        } else {
            "valid"
        };
        let expires = match cred.expires_at {
            None => "unknown expiry".to_string(),
            Some(ts) => format!(
                "{state}, expires_at {ts} ({}s from now)",
                ts.saturating_sub(now)
            ),
        };
        let refreshable = if cred.refresh_token.is_some() {
            "yes"
        } else {
            "no"
        };
        println!(
            "  {:<24} issuer={} scope={} refreshable={} {}",
            server,
            cred.issuer,
            if cred.scope.is_empty() {
                "-"
            } else {
                &cred.scope
            },
            refreshable,
            expires,
        );
    }
    Ok(())
}

/// 删除凭据。目标不存在时提示但不报错（幂等语义，便于脚本清理）。
fn logout(server: &str) -> anyhow::Result<()> {
    let removed = dtcloud_code_core::mcp_auth::remove_credential(server)?;
    if removed {
        println!("✓ removed OAuth credential for '{server}'");
    } else {
        println!("no stored OAuth credential for '{server}'");
    }
    Ok(())
}
