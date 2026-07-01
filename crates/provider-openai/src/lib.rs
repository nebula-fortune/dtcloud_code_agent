//! OpenAI-compatible provider implementation.

mod streaming;

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::provider::{Chunk, Provider, ProviderConfig, Request};
use reqwest::Client;

/// Register the "openai" provider factory.
pub fn register() {
    dtcloud_code_core::provider::register_factory(
        "openai",
        Box::new(|cfg| {
            let provider = OpenAiProvider::from_config(cfg).map_err(CoreError::ProviderError)?;
            Ok(Box::new(provider))
        }),
    );
}

/// OpenAI-compatible provider.
pub struct OpenAiProvider {
    name: String,
    model: String,
    base_url: String,
    api_key: String,
    client: Client,
}

impl OpenAiProvider {
    pub fn from_config(cfg: ProviderConfig) -> std::result::Result<Self, String> {
        let api_key = std::env::var(&cfg.api_key_env)
            .map_err(|_| format!("environment variable {} not set", cfg.api_key_env))?;

        let base_url = cfg.base_url.trim_end_matches('/').to_string();

        Ok(Self {
            name: cfg.name,
            model: cfg.model,
            base_url,
            api_key,
            client: Client::new(),
        })
    }

    fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    /// Build the JSON body for a chat completion request.
    fn build_body(&self, request: &Request, stream: bool) -> serde_json::Value {
        let messages: Vec<serde_json::Value> = request
            .messages
            .iter()
            .map(|m| self.serialize_message(m))
            .collect();

        let mut body = serde_json::json!({
            "model": self.model,
            "messages": messages,
            "stream": stream,
        });

        if !request.tools.is_empty() {
            let tools: Vec<serde_json::Value> = request
                .tools
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "type": "function",
                        "function": {
                            "name": t.name,
                            "description": t.description,
                            "parameters": t.parameters,
                        }
                    })
                })
                .collect();
            body["tools"] = serde_json::json!(tools);
        }

        body
    }

    fn serialize_message(&self, msg: &dtcloud_code_core::message::Message) -> serde_json::Value {
        use dtcloud_code_core::message::Role;
        match msg.role {
            Role::System | Role::User | Role::Assistant => {
                let mut val = serde_json::json!({
                    "role": match msg.role {
                        Role::System => "system",
                        Role::User => "user",
                        Role::Assistant => "assistant",
                        _ => unreachable!(),
                    },
                    "content": msg.content,
                });
                if !msg.tool_calls.is_empty() {
                    let tcs: Vec<serde_json::Value> = msg
                        .tool_calls
                        .iter()
                        .map(|tc| {
                            serde_json::json!({
                                "id": tc.id,
                                "type": "function",
                                "function": {
                                    "name": tc.name,
                                    "arguments": tc.arguments,
                                }
                            })
                        })
                        .collect();
                    val["tool_calls"] = serde_json::json!(tcs);
                }
                val
            }
            Role::Tool => {
                serde_json::json!({
                    "role": "tool",
                    "tool_call_id": msg.tool_call_id,
                    "content": msg.content,
                })
            }
        }
    }
}

impl Provider for OpenAiProvider {
    fn name(&self) -> &str {
        &self.name
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn stream<'life0, 'async_trait>(
        &'life0 self,
        request: Request,
    ) -> core::pin::Pin<
        Box<
            dyn core::future::Future<Output = Result<tokio::sync::mpsc::Receiver<Result<Chunk>>>>
                + Send
                + 'async_trait,
        >,
    >
    where
        'life0: 'async_trait,
        Self: 'async_trait,
    {
        Box::pin(async move {
            let url = self.chat_url();
            let body = self.build_body(&request, true);

            tracing::debug!(url = %url, "streaming request");

            let resp = self
                .client
                .post(&url)
                .header("Authorization", format!("Bearer {}", self.api_key))
                .header("Content-Type", "application/json")
                .json(&body)
                .send()
                .await
                .map_err(|e| CoreError::ProviderError(format!("HTTP request failed: {}", e)))?;

            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(CoreError::ProviderError(format!(
                    "API error {}: {}",
                    status, text
                )));
            }

            streaming::stream_sse(resp)
        })
    }
}
