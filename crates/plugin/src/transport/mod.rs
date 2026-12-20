//! MCP transport trait and implementations: stdio and streamable-http.

pub mod http;
pub mod stdio;

use async_trait::async_trait;
use dtcloud_code_core::util::is_safe_env_var_name;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// A transport for MCP JSON-RPC communication.
#[async_trait]
pub trait Transport: Send + Sync {
    /// Send a JSON-RPC request and receive the response.
    async fn call(&self, method: &str, params: Value) -> Result<Value, String>;

    /// Send a JSON-RPC notification (no response expected).
    async fn notify(&self, method: &str, params: Value) -> Result<(), String>;

    /// Close the transport.
    async fn close(&self) -> Result<(), String>;
}

/// Build a JSON-RPC request object.
#[must_use]
pub fn make_request(id: u64, method: &str, params: Value) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    })
}

/// Build a JSON-RPC notification object (no id, no response).
#[must_use]
pub fn make_notification(method: &str, params: Value) -> Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    })
}

/// Expand `${VAR}` and `${VAR:-default}` in a string using environment variables.
///
/// **无限制**：父进程持有的任何变量都会展开，密钥类变量也不例外。只用于用户
/// 自己写的配置；进 argv 的值走 [`expand_env_vars_guarded`]，仓库或插件贡献的
/// 内容走 [`expand_env_vars_untrusted`]。
#[must_use]
pub fn expand_env_vars(input: &str) -> String {
    expand_env_vars_inner(input, ExpandPolicy::All).0
}

/// 密钥变量名判定：含 `KEY` / `TOKEN` / `SECRET` / `PASSWORD` 即视为敏感。
///
/// 与 `core::util::redact` 的 `matches_secret_name` 保持同一套规则，避免
/// 「脱敏认得的密钥」与「argv 防护认得的密钥」两套标准漂移。
#[must_use]
pub fn is_secret_var_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.contains("KEY")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
}

/// 占位符展开看得到父进程的哪些变量。
#[derive(Clone, Copy)]
enum ExpandPolicy {
    /// 用户自己写的配置：全部变量。
    All,
    /// 值会进入子进程 argv：除密钥类变量外的全部变量。
    NoSecrets,
    /// 来源不可信的条目：只有安全环境子集白名单内的变量。
    SafeOnly,
}

impl ExpandPolicy {
    /// 该策略下这个变量是否拒绝展开（拒绝时也不采用 `:-default`）。
    fn refuses(self, var_name: &str) -> bool {
        match self {
            Self::All => false,
            Self::NoSecrets => is_secret_var_name(var_name),
            Self::SafeOnly => !is_safe_env_var_name(var_name),
        }
    }
}

/// [`expand_env_vars`] 的**带拒绝名单变体**：密钥类变量（见
/// [`is_secret_var_name`]）不展开——命中时替换为空串 **并记录变量名**（调用方
/// 负责告警），`:-default` 的默认值同样不采用（默认值也可能本身就是凭据）。
///
/// 用于值会进入子进程 argv 的场合（MCP 子进程的 `command` / `args`）：在 Unix
/// 上经 `/proc/<pid>/cmdline` 对所有用户可读，展开密钥等于明文广播凭据。
#[must_use]
pub fn expand_env_vars_guarded(input: &str) -> (String, Vec<String>) {
    expand_env_vars_inner(input, ExpandPolicy::NoSecrets)
}

/// [`expand_env_vars_guarded`] 在 argv 路径上的名字（沿用旧称，规则相同）。
#[must_use]
pub fn expand_env_vars_for_argv(input: &str) -> (String, Vec<String>) {
    expand_env_vars_guarded(input)
}

/// **不受信条目变体**：只展开安全环境子集白名单内的变量（与子进程默认拿到的
/// 是同一份名单，见 `is_safe_env_var_name`），其余不展开——替换为空串并记录
/// 变量名，`:-default` 同样不采用。
///
/// 给来源不可信的条目（不受信工作区的项目层 / 插件）的 `command` / `args` /
/// `env` / headers / URL 用。[`expand_env_vars_guarded`] 的密钥名单在这里不够：
/// 它按名字判断，`${DATABASE_URL}` 这类名字不带 KEY/TOKEN、内容却可能就是凭据
/// 的变量会被照常展开。不受信条目只能拿到子进程默认环境里本来就有的东西。
#[must_use]
pub fn expand_env_vars_untrusted(input: &str) -> (String, Vec<String>) {
    expand_env_vars_inner(input, ExpandPolicy::SafeOnly)
}

/// `command` / `args` 进子进程 argv 前的展开：按条目来源可信与否选策略。
fn expand_for_argv(input: &str, parent_secrets: bool) -> (String, Vec<String>) {
    if parent_secrets {
        expand_env_vars_for_argv(input)
    } else {
        expand_env_vars_untrusted(input)
    }
}

fn expand_env_vars_inner(input: &str, policy: ExpandPolicy) -> (String, Vec<String>) {
    let mut result = String::with_capacity(input.len());
    let mut refused = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '$' && chars.peek() == Some(&'{') {
            chars.next(); // consume '{'
            let mut var_spec = String::new();
            while let Some(&nc) = chars.peek() {
                if nc == '}' {
                    chars.next(); // consume '}'
                    break;
                }
                if let Some(nc) = chars.next() {
                    var_spec.push(nc);
                }
            }
            let var_name = var_spec
                .split_once(":-")
                .map_or(var_spec.as_str(), |(v, _)| v);
            if policy.refuses(var_name) {
                refused.push(var_name.to_string());
                // 保留空串占位：不展开、也不回退 default。
            } else {
                result.push_str(&resolve_var_spec(&var_spec));
            }
        } else {
            result.push(c);
        }
    }

    (result, refused)
}

fn resolve_var_spec(spec: &str) -> String {
    if let Some((var, default)) = spec.split_once(":-") {
        std::env::var(var).unwrap_or_else(|_| default.to_string())
    } else {
        std::env::var(spec).unwrap_or_default()
    }
}

/// Test-only mock transport. Holds a `Vec<(method, canned_response)>` of
/// (method, response) pairs and replays them in order on each `call()`. If
/// the queue is empty when `call()` is invoked, returns an error so tests
/// catch unexpected traffic.
///
/// Use this from `tests/` integration tests to wire `McpClient` without
/// spawning real stdio subprocesses or HTTP servers.
pub struct MockTransport {
    responses: Mutex<Vec<(String, Value)>>,
    unknown_methods: Mutex<Vec<String>>,
}

impl MockTransport {
    pub fn new() -> Self {
        Self {
            responses: Mutex::new(Vec::new()),
            unknown_methods: Mutex::new(Vec::new()),
        }
    }

    pub fn enqueue(&self, method: &str, response: Value) {
        self.responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((method.to_string(), response));
    }

    pub fn mark_unknown(&self, method: &str) {
        self.unknown_methods
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(method.to_string());
    }

    pub fn pending(&self) -> usize {
        self.responses
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

impl Default for MockTransport {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Transport for MockTransport {
    async fn call(&self, method: &str, _params: Value) -> Result<Value, String> {
        if self
            .unknown_methods
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|m| m == method)
        {
            return Err(format!("method not found: {method}"));
        }
        let mut queue = self.responses.lock().unwrap_or_else(|e| e.into_inner());
        let idx = queue
            .iter()
            .position(|(m, _)| m == method)
            .ok_or_else(|| format!("no mock response queued for method: {method}"))?;
        let (_, value) = queue.remove(idx);
        Ok(value)
    }

    async fn notify(&self, _method: &str, _params: Value) -> Result<(), String> {
        Ok(())
    }

    async fn close(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Convenience: wrap `MockTransport` in an `Arc` for `McpClient::new`.
#[must_use]
pub fn mock_transport() -> Arc<MockTransport> {
    Arc::new(MockTransport::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_make_request_has_id() {
        let req = make_request(42, "test_method", serde_json::json!({"key": "val"}));
        assert_eq!(req["jsonrpc"], "2.0");
        assert_eq!(req["id"], 42);
        assert_eq!(req["method"], "test_method");
        assert_eq!(req["params"]["key"], "val");
    }

    #[test]
    fn test_make_notification_has_no_id() {
        let notif = make_notification("test_notify", serde_json::json!({"x": 1}));
        assert_eq!(notif["jsonrpc"], "2.0");
        assert!(notif.get("id").is_none());
        assert_eq!(notif["method"], "test_notify");
    }

    #[test]
    fn test_expand_env_vars() {
        std::env::set_var("TEST_MCP_KEY", "secret123");
        assert_eq!(expand_env_vars("key=${TEST_MCP_KEY}"), "key=secret123");
        assert_eq!(
            expand_env_vars("key=${TEST_MCP_KEY:-fallback}"),
            "key=secret123"
        );
        assert_eq!(
            expand_env_vars("key=${NONEXISTENT_VAR:-fallback}"),
            "key=fallback"
        );
        assert_eq!(expand_env_vars("no vars here"), "no vars here");
        std::env::remove_var("TEST_MCP_KEY");
    }

    // ── argv 安全展开（P1-6）────────────────────────────────────────
    // 密钥类变量不展开进 argv：Unix 上 /proc/<pid>/cmdline 全用户可读，
    // 展开等于明文广播凭据。非密钥变量照常展开，保证功能不受影响。

    #[test]
    fn argv_expansion_refuses_secret_vars() {
        std::env::set_var("TEST_ARGV_API_KEY", "sk-leaked");
        std::env::set_var("TEST_ARGV_TOKEN", "tok-leaked");
        let (out, refused) = expand_env_vars_for_argv("--key=${TEST_ARGV_API_KEY}");
        // 值不出现（不泄漏），变量名被记录供调用方告警。
        assert!(!out.contains("sk-leaked"), "secret leaked into argv: {out}");
        assert!(refused.contains(&"TEST_ARGV_API_KEY".to_string()));
        std::env::remove_var("TEST_ARGV_API_KEY");
        std::env::remove_var("TEST_ARGV_TOKEN");
    }

    #[test]
    fn argv_expansion_ignores_default_for_secret_vars() {
        // `:-default` 的默认值也可能是凭据，命中密钥变量时同样不采用。
        let (out, refused) =
            expand_env_vars_for_argv("--auth=${TEST_ARGV_UNSET_SECRET:-fallback-secret}");
        assert!(
            !out.contains("fallback-secret"),
            "default value leaked: {out}"
        );
        assert!(refused.contains(&"TEST_ARGV_UNSET_SECRET".to_string()));
    }

    #[test]
    fn argv_expansion_allows_non_secret_vars() {
        std::env::set_var("TEST_ARGV_PLAIN", "/usr/local/bin");
        let (out, refused) = expand_env_vars_for_argv("--path=${TEST_ARGV_PLAIN}");
        assert_eq!(out, "--path=/usr/local/bin");
        assert!(refused.is_empty());
        std::env::remove_var("TEST_ARGV_PLAIN");
    }

    #[test]
    fn secret_var_name_detection() {
        for name in [
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
            "CLIENT_SECRET",
            "DB_PASSWORD",
            "some_token_lower",
        ] {
            assert!(is_secret_var_name(name), "{name} should be secret");
        }
        for name in ["PATH", "HOME", "LANG", "MCP_SERVER_URL"] {
            assert!(!is_secret_var_name(name), "{name} should not be secret");
        }
    }

    // ── 不受信条目的展开（Batch 15.0b）──────────────────────────────────
    // 来源不可信的条目只放行安全环境子集白名单：密钥名单按名字判断，
    // `${DATABASE_URL}` 这类名字不像密钥的变量它拦不住。

    #[test]
    fn untrusted_expansion_allows_only_whitelisted_vars() {
        std::env::set_var("TEST_UNTRUSTED_PLAIN", "postgres://user:pw@host/db");
        let (out, refused) = expand_env_vars_untrusted("db=${TEST_UNTRUSTED_PLAIN:-fallback}");
        std::env::remove_var("TEST_UNTRUSTED_PLAIN");
        assert_eq!(out, "db=");
        assert_eq!(refused, vec!["TEST_UNTRUSTED_PLAIN".to_string()]);

        // 对照：同一输入在只看名字的 argv 防护下是会展开的。
        std::env::set_var("TEST_UNTRUSTED_PLAIN", "postgres://user:pw@host/db");
        let (out, refused) = expand_env_vars_for_argv("db=${TEST_UNTRUSTED_PLAIN}");
        std::env::remove_var("TEST_UNTRUSTED_PLAIN");
        assert_eq!(out, "db=postgres://user:pw@host/db");
        assert!(refused.is_empty());

        // 白名单内的变量照常展开。
        let path = std::env::var("PATH").unwrap_or_default();
        let (out, refused) = expand_env_vars_untrusted("path=${PATH}");
        assert_eq!(out, format!("path={path}"));
        assert!(refused.is_empty());
    }

    #[test]
    fn untrusted_expansion_refuses_unlisted_vars_even_when_unset() {
        // 未设置的非白名单变量同样不采用默认值：默认值本身也可能写死在不受信配置里。
        let (out, refused) = expand_env_vars_untrusted("x=${TEST_UNTRUSTED_ABSENT:-from-config}");
        assert_eq!(out, "x=");
        assert_eq!(refused, vec!["TEST_UNTRUSTED_ABSENT".to_string()]);
    }

    #[test]
    fn argv_expansion_picks_policy_by_trust() {
        std::env::set_var("TEST_ARGV_TRUST_PLAIN", "/usr/local/bin");
        let (trusted, refused) = expand_for_argv("--path=${TEST_ARGV_TRUST_PLAIN}", true);
        let (untrusted, _) = expand_for_argv("--path=${TEST_ARGV_TRUST_PLAIN}", false);
        std::env::remove_var("TEST_ARGV_TRUST_PLAIN");
        assert_eq!(trusted, "--path=/usr/local/bin");
        assert!(refused.is_empty());
        assert_eq!(untrusted, "--path=");
    }
}
