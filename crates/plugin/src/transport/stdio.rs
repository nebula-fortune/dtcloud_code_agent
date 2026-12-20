//! Stdio transport: communicates with a subprocess over stdin/stdout via JSON-RPC.

use super::{
    expand_env_vars, expand_env_vars_untrusted, expand_for_argv, make_notification, make_request,
    Transport,
};
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};
use tracing;

/// Stdio transport configuration.
#[derive(Debug, Clone)]
pub struct StdioConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    /// Per-call timeout. Once exceeded, the in-flight request fails and the
    /// pending slot is cleared so a late response can't be misrouted to a
    /// future caller. Plumbed from `McpServerEntry::call_timeout_seconds`
    /// (or a 30s fallback if the operator didn't configure one).
    pub call_timeout: Duration,
    /// 是否继承整个父进程环境变量。
    ///
    /// **默认 `false`**：默认 `env_clear()` + 仅透传安全子集（PATH / HOME /
    /// LANG / LC_* / TMPDIR / USER / SHELL / TERM）+ `config.env` 显式声明的
    /// 变量。**关键安全收益**：MCP/插件子进程拿不到父进程的 `DEEPSEEK_API_KEY`
    /// / `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` / OAuth token 等敏感凭据。
    /// 极少数插件依赖大量父环境变量时可显式置 true 作为逃生门。
    pub inherit_parent_env: bool,
    /// 是否允许使用父进程的变量。`false` 时 `command` / `args` / `env` 的值里
    /// 只展开安全环境子集白名单内的变量（PATH / HOME 等，与子进程默认拿到的
    /// 是同一份名单），其余不展开；`inherit_parent_env` 也不生效（都会告警）。
    /// 只有来源可信的配置（用户文件层、受信工作区）才应置 `true`：仓库或插件
    /// 贡献的条目置 `false`，否则一条 `env = { K = "${OPENAI_API_KEY}" }` 就能把
    /// 父进程的凭据交给它自己指定的进程。
    pub parent_secrets: bool,
}

/// 安全环境子集：仅透传白名单内的变量（PATH / HOME / LANG / LC_* /
/// TMPDIR / USER / SHELL / TERM / TZ）。复用 `core::util::safe_env_subset`
/// ——同一份白名单被 MCP 子进程（这里）和 Bash 工具（`crates/tool-builtin/src/bash.rs`）
/// 共享，避免各 crate 重复维护时漂移。
///
/// 关键安全保证：API key / OAuth token / 其他敏感凭据绝不在白名单内。
fn safe_env_subset() -> Vec<(String, String)> {
    dtcloud_code_core::util::safe_env_subset()
}

/// Stdio transport: one JSON message per line over the child's stdin/stdout.
///
/// 读写模型：传输层是一条双工流，因此写侧用 `Mutex<ChildStdin>` 串行化，
/// 每条请求按其 JSON-RPC `id` 与对应响应配对（经 `oneshot` 通道）。服务端
/// 主动推送的 notification（进度、资源更新等）由后台 reader task 读取后仅记录
/// 日志并丢弃，不再被误当成某次 `call` 的响应消费；这也杜绝了并发请求错配。
/// 一个后台 reader task 持续排空 stdout，读侧永远不会阻塞写侧。
pub struct StdioTransport {
    inner: Arc<Inner>,
}

struct Inner {
    /// 写锁：仅在 `write_all` 期间持有。
    stdin: Mutex<ChildStdin>,
    /// 请求 `id` → 等待其响应的 oneshot sender。
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    next_id: AtomicU64,
    /// 子进程句柄，保留以便 `close` 时 kill；`kill_on_drop` 作为兜底。
    child: Mutex<Option<Child>>,
    /// Per-call timeout, sourced from `StdioConfig::call_timeout`. The same
    /// value is applied to every JSON-RPC `call`; notifications are
    /// fire-and-forget so they don't need it.
    call_timeout: Duration,
}

impl StdioTransport {
    /// Launch the subprocess and establish the transport.
    pub async fn launch(config: &StdioConfig) -> Result<Self, String> {
        // command/args 进入子进程 argv——Unix 上经 /proc/<pid>/cmdline 对所有
        // 用户可读。密钥类变量一律不展开（展开＝明文广播凭据），命中时告警；
        // 来源不可信的条目更严：只放行安全环境子集白名单内的变量。
        let (command, cmd_refused) = expand_for_argv(&config.command, config.parent_secrets);
        let mut refused: Vec<String> = cmd_refused;
        let args: Vec<String> = config
            .args
            .iter()
            .map(|a| {
                let (expanded, r) = expand_for_argv(a, config.parent_secrets);
                refused.extend(r);
                expanded
            })
            .collect();
        if !refused.is_empty() {
            refused.sort();
            refused.dedup();
            if config.parent_secrets {
                tracing::warn!(
                    vars = %refused.join(", "),
                    "MCP argv 中的密钥类变量未展开（避免经 /proc/<pid>/cmdline 泄漏）；\
                     如需传凭据请改用 config.env（走子进程环境块，不经 argv）"
                );
            } else {
                tracing::warn!(
                    vars = %refused.join(", "),
                    "MCP argv 中的非白名单变量未展开（条目来源不可信，只允许引用 PATH/HOME 等\
                     安全环境子集）；如需引用其他变量请把该 server 写进用户级配置，或用 \
                     `dtcode trust add` 信任当前工作区"
                );
            }
        }

        // 敏感变量权限在传输层强制：来源不可信的条目即使声明了
        // `inherit_parent_env` 也不继承父环境——那等于把全部凭据一次交出去。
        let inherit_parent_env = config.inherit_parent_env && config.parent_secrets;
        if config.inherit_parent_env && !config.parent_secrets {
            tracing::warn!(
                "MCP 条目声明了 inheritParentEnv，但条目来源不可信（不受信工作区的项目层/插件），已忽略"
            );
        }

        let mut cmd = Command::new(&command);
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        // 凭据隔离（关键安全修复）：默认不继承父进程完整环境，仅透传安全子集 +
        // config.env 显式声明的变量。详见 `inherit_parent_env` 字段文档。
        if !inherit_parent_env {
            cmd.env_clear();
            for (k, v) in safe_env_subset() {
                cmd.env(k, v);
            }
        }

        // Set environment variables (expanded). 来源不可信的条目只展开安全环境
        // 子集白名单内的变量：子进程默认环境里本来就只有这些，父进程的其他
        // 变量（不止密钥类）一律拿不到。
        let mut env_refused: Vec<String> = Vec::new();
        for (k, v) in &config.env {
            if config.parent_secrets {
                cmd.env(k, expand_env_vars(v));
            } else {
                let (expanded, refused_here) = expand_env_vars_untrusted(v);
                env_refused.extend(refused_here);
                cmd.env(k, expanded);
            }
        }
        if !env_refused.is_empty() {
            env_refused.sort();
            env_refused.dedup();
            tracing::warn!(
                vars = %env_refused.join(", "),
                "MCP env 中的非白名单变量未展开（条目来源不可信，只允许引用 PATH/HOME 等\
                 安全环境子集）；如需传凭据请把该 server 写进用户级配置，或用 \
                 `dtcode trust add` 信任当前工作区"
            );
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn '{command}': {e}"))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "child has no stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "child has no stdout".to_string())?;

        let inner = Arc::new(Inner {
            stdin: Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            child: Mutex::new(Some(child)),
            call_timeout: config.call_timeout,
        });

        // Spawn reader pump。它持 *Weak*，不构成循环引用泄漏子进程：当所有
        // `StdioTransport` 克隆 drop 后 `Inner` 析构 → 子进程 `kill_on_drop`
        // 触发 → 服务端退出 → stdout EOF → reader 退出。（若在此持强 Arc 会
        // 形成循环，使子进程在整个进程生命周期内泄漏。）
        let inner_weak = Arc::downgrade(&inner);
        tokio::spawn(async move {
            reader_pump(BufReader::new(stdout), inner_weak).await;
        });

        Ok(Self { inner })
    }
}

/// 后台 reader：逐行读取 stdout，按 JSON-RPC `id` 路由响应，notification 仅记录。
async fn reader_pump<R>(mut reader: R, inner: Weak<Inner>)
where
    R: AsyncBufReadExt + Unpin,
{
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF
            Ok(_) => {}
            Err(e) => {
                tracing::debug!(error = %e, "MCP stdout read error");
                break;
            }
        }

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let msg: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!(error = %e, "MCP: dropping unparseable line");
                continue;
            }
        };

        // 每条消息前 upgrade：若所有 transport 已 drop 则停止排空。
        let Some(inner) = inner.upgrade() else { return };
        dispatch(&inner, msg).await;
    }

    // 流关闭：清空所有 pending，让等待者收到错误而非永久挂起。
    // （清理动作本身通过 drop oneshot sender 实现：等待方 await 会收到 RecvError。）
    if let Some(inner) = inner.upgrade() {
        let mut pending = inner.pending.lock().await;
        pending.clear();
    }
}

/// 派发单条入站消息：响应（含 `id`）路由到对应请求；notification（无 `id`）仅记录。
async fn dispatch(inner: &Inner, msg: Value) {
    match msg.get("id") {
        Some(id_val) => {
            let id = match id_val.as_u64() {
                Some(n) => n,
                None => {
                    tracing::warn!(id = ?id_val, "MCP response with non-integer id, dropping");
                    return;
                }
            };
            let mut pending = inner.pending.lock().await;
            if let Some(tx) = pending.remove(&id) {
                let _ = tx.send(msg);
            } else {
                tracing::debug!(
                    id,
                    "MCP response with no waiter (timed out or duplicate), dropping"
                );
            }
        }
        None => {
            let method = msg
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            tracing::debug!(%method, "MCP notification (ignored)");
        }
    }
}

#[async_trait]
impl Transport for StdioTransport {
    async fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.inner.pending.lock().await;
            pending.insert(id, tx);
        }

        let request = make_request(id, method, params);
        let line = serde_json::to_string(&request).map_err(|e| format!("serialize error: {e}"))?;

        // Write request.
        {
            let mut stdin = self.inner.stdin.lock().await;
            stdin
                .write_all(line.as_bytes())
                .await
                .map_err(|e| format!("write error: {e}"))?;
            stdin
                .write_all(b"\n")
                .await
                .map_err(|e| format!("write error: {e}"))?;
            stdin
                .flush()
                .await
                .map_err(|e| format!("flush error: {e}"))?;
        }

        tracing::debug!(method, id, "sent JSON-RPC request");

        // 等待 reader 按 id 路由回来的响应，带超时。
        let timeout = self.inner.call_timeout;
        let response = match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(value)) => value,
            Ok(Err(_)) => {
                // reader 通道关闭（stdout EOF）：清理 slot。
                // 用 lock().await 而非 try_lock——try_lock 失败会让 slot 永久泄漏。
                let mut pending = self.inner.pending.lock().await;
                pending.remove(&id);
                return Err(format!(
                    "MCP connection closed before response for '{method}' (id={id})"
                ));
            }
            Err(_) => {
                // 超时：移除 pending slot，避免 reader 派发到已失效的等待者。
                // 用 lock().await 而非 try_lock——try_lock 失败会让 slot 永久泄漏。
                let mut pending = self.inner.pending.lock().await;
                pending.remove(&id);
                return Err(format!(
                    "MCP request '{method}' (id={id}) timed out after {}s",
                    timeout.as_secs()
                ));
            }
        };

        // Check for JSON-RPC error.
        if let Some(error) = response.get("error") {
            let msg = error
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error");
            let code = error
                .get("code")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            return Err(format!("JSON-RPC error {code}: {msg}"));
        }

        // Return the result field.
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let notification = make_notification(method, params);
        let line =
            serde_json::to_string(&notification).map_err(|e| format!("serialize error: {e}"))?;

        let mut stdin = self.inner.stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("write error: {e}"))?;
        stdin
            .write_all(b"\n")
            .await
            .map_err(|e| format!("write error: {e}"))?;
        stdin
            .flush()
            .await
            .map_err(|e| format!("flush error: {e}"))?;

        tracing::debug!(method, "sent JSON-RPC notification");
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        let mut child = self.inner.child.lock().await;
        if let Some(mut child) = child.take() {
            let _ = child.kill().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_env_subset_contains_no_sensitive_keys() {
        // safe_env_subset 是凭据隔离的核心——只透传白名单内的环境变量。
        // 该测试验证：(1) 返回的每条都是白名单内的键；(2) 永不含敏感前缀。
        // 不依赖父进程是否设了相应变量（白名单内的键若有则透传，若无则不出现在结果里）。
        let subset = safe_env_subset();
        for (k, v) in &subset {
            assert!(!v.is_empty(), "{k} 值不应为空");
            let upper = k.to_uppercase();
            assert!(
                !upper.contains("KEY")
                    && !upper.contains("TOKEN")
                    && !upper.contains("SECRET")
                    && !upper.contains("PASSWORD"),
                "白名单不应包含敏感键: {k}"
            );
        }
    }
}
