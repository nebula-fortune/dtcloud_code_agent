//! Agent: the main loop that drives provider → tool calls → provider → ...

use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::{Provider, Request};
use crate::session::Session;
use crate::tool::Registry;
use std::sync::Arc;

/// Agent configuration.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Maximum tool-call rounds (0 = unlimited).
    pub max_steps: u32,
    /// System prompt prepended to every session.
    pub system_prompt: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: 0,
            system_prompt: String::from(
                "You are a helpful coding assistant. Use the available tools to accomplish tasks.",
            ),
        }
    }
}

/// The agent: drives the provider–tool loop.
pub struct Agent {
    provider: Arc<dyn Provider>,
    tool_registry: Arc<Registry>,
    config: AgentConfig,
    session: Session,
}

impl Agent {
    /// Create a new agent.
    pub fn new(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
    ) -> Self {
        let session = Session::with_system(&config.system_prompt);
        Self {
            provider,
            tool_registry,
            config,
            session,
        }
    }

    /// Run the agent loop with a user prompt.
    pub async fn run(&mut self, input: &str) -> Result<()> {
        self.session.push(Message::user(input));
        let mut step = 0u32;

        loop {
            if self.config.max_steps > 0 && step >= self.config.max_steps {
                return Err(CoreError::MaxStepsExceeded);
            }
            step += 1;

            // Build request with tool schemas.
            let request = Request {
                messages: self.session.messages().to_vec(),
                tools: self.tool_registry.schemas(),
                model: None,
            };

            // Stream from provider.
            let mut rx = self.provider.stream(request).await?;

            // Collect text and tool calls from the stream.
            let mut text = String::new();
            let mut tool_calls = Vec::new();

            while let Some(chunk) = rx.recv().await {
                match chunk? {
                    crate::provider::Chunk::TextDelta(delta) => {
                        print!("{}", delta);
                        text.push_str(&delta);
                    }
                    crate::provider::Chunk::ToolCall(tc) => {
                        tool_calls.push(tc);
                    }
                    crate::provider::Chunk::Usage { .. } => {}
                }
            }
            println!(); // newline after streaming text

            // If no tool calls, the turn is done.
            if tool_calls.is_empty() {
                self.session.push(Message::assistant(&text));
                return Ok(());
            }

            // Add the assistant message with tool calls.
            self.session
                .push(Message::assistant_with_tool_calls(&text, tool_calls.clone()));

            // Execute each tool call.
            for tc in &tool_calls {
                let result = self.execute_tool(tc).await;
                match result {
                    Ok(content) => {
                        self.session.push(Message {
                            role: crate::message::Role::Tool,
                            content: content.clone(),
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(false),
                        });
                    }
                    Err(e) => {
                        let err_msg = format!("Tool error: {}", e);
                        tracing::warn!(tool = %tc.name, error = %e, "tool execution failed");
                        self.session.push(Message {
                            role: crate::message::Role::Tool,
                            content: err_msg,
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(true),
                        });
                    }
                }
            }
            // Loop back to provider with tool results appended.
        }
    }

    /// Execute a single tool call.
    async fn execute_tool(&self, tc: &crate::message::ToolCall) -> Result<String> {
        let tool = self
            .tool_registry
            .get(&tc.name)
            .ok_or_else(|| CoreError::ToolNotFound(tc.name.clone()))?;

        let args: serde_json::Value = if tc.arguments.is_empty() {
            serde_json::Value::Object(serde_json::Map::new())
        } else {
            serde_json::from_str(&tc.arguments)?
        };

        tracing::info!(tool = %tc.name, "executing tool");
        tool.execute(args).await
    }

    /// Get a reference to the session (for inspection / rewind).
    pub fn session(&self) -> &Session {
        &self.session
    }
}
