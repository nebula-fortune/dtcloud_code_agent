//! Echo provider：固定回显的本地 provider（kind = "echo"）。
//!
//! **仅供 e2e / 本地联调**，不调用任何外部 API：`stream` 把用户输入
//! 原样回显为一段 `TextDelta`，随后流自然收口（agent loop 按 stream
//! 关闭判定 turn 完成）。存在形态与 openai/claude provider crate 同构
//! （register → FACTORIES），只在配置显式写 `kind = "echo"` 时被选中，
//! 默认装配路径不经过它。
//!
//! e2e 用它验证 WebUI 连 daemon 的全链路（turn 流式、automation 触发
//! 执行、run log 落库）而无需真实 API key——CI 与本机 alike。
//!
//! 注意与 `core::provider::MockProvider` 的区别：MockProvider 是
//! `cfg(any(test, feature = "test-utils"))` 的进程内测试工具（仅发一个
//! Usage chunk），不出现在生产二进制；EchoProvider 是生产二进制里的
//! 注册 kind，行为面向「端到端可见的回复」设计。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::provider::{Chunk, Provider, ProviderConfig, Request};
use tokio_util::sync::CancellationToken;

/// Register the "echo" provider factory（幂等，重复注册覆盖旧值）。
pub fn register() {
    dtcloud_code_core::provider::register_factory(
        "echo",
        Box::new(|cfg| Ok(Box::new(EchoProvider::from_config(cfg)) as Box<dyn Provider>)),
    );
}

/// 固定回显 provider：无网络、无凭据要求（`api_key` 被忽略）。
pub struct EchoProvider {
    name: String,
    model: String,
}

impl EchoProvider {
    pub fn from_config(cfg: ProviderConfig) -> Self {
        Self {
            name: cfg.name,
            model: cfg.model,
        }
    }
}

#[async_trait]
impl Provider for EchoProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    async fn stream(
        &self,
        request: Request,
        _cancel: CancellationToken,
    ) -> Result<tokio::sync::mpsc::Receiver<Result<Chunk>>> {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        // 回显用户最后一条输入的前 200 字符——给 e2e 断言「回复来自
        // echo provider 且对应本次输入」一个锚点；截断防超长 prompt
        // 撑爆快照式断言。
        let last_user = request
            .messages
            .iter()
            .rev()
            .find(|m| m.role == dtcloud_code_core::message::Role::User)
            .map(|m| m.content.as_str())
            .unwrap_or("");
        let head: String = last_user.chars().take(200).collect();
        tokio::spawn(async move {
            let _ = tx.send(Ok(Chunk::TextDelta(format!("echo: {head}")))).await;
            let _ = tx
                .send(Ok(Chunk::Usage {
                    prompt_tokens: 0,
                    completion_tokens: 0,
                    cached_tokens: 0,
                }))
                .await;
        });
        Ok(rx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::message::Message;
    use std::sync::Arc;

    fn request_with_user(text: &str) -> Request {
        Request {
            messages: Arc::new(vec![Message::user(text)]),
            tools: Arc::new(Vec::new()),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        }
    }

    fn echo_config() -> ProviderConfig {
        ProviderConfig {
            name: "echo-test".into(),
            kind: "echo".into(),
            base_url: String::new(),
            model: "echo-model".into(),
            api_key: String::new(),
            api_key_env: String::new(),
            extra: Default::default(),
            model_alias: None,
            compat: None,
        }
    }

    async fn collect_text(p: &EchoProvider, text: &str) -> String {
        let mut rx = p
            .stream(request_with_user(text), CancellationToken::new())
            .await
            .unwrap();
        let mut out = String::new();
        while let Some(chunk) = rx.recv().await {
            if let Ok(Chunk::TextDelta(t)) = chunk {
                out.push_str(&t);
            }
        }
        out
    }

    #[tokio::test]
    async fn stream_echoes_last_user_message() {
        let p = EchoProvider::from_config(echo_config());
        let text = collect_text(&p, "hello e2e").await;
        assert_eq!(text, "echo: hello e2e");
    }

    #[tokio::test]
    async fn stream_truncates_long_input_at_200_chars() {
        let p = EchoProvider::from_config(echo_config());
        let long = "x".repeat(500);
        let text = collect_text(&p, &long).await;
        // "echo: " 前缀 + 200 字符截断。
        assert_eq!(text.chars().count(), 6 + 200);
    }

    #[test]
    fn register_is_idempotent_and_kind_resolves() {
        register();
        register();
        assert!(dtcloud_code_core::provider::registered_kinds()
            .iter()
            .any(|k| k == "echo"));
        let p = dtcloud_code_core::provider::new_provider(echo_config()).unwrap();
        assert_eq!(p.model(), "echo-model");
    }
}
