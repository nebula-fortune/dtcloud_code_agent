//! Agent: the main loop that drives provider → tool calls → provider → ...

use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::{Chunk, Provider, Request};
use crate::session::Session;
use crate::tool::Registry;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Callback for permission decisions. Returns Ok(()) if allowed, Err(reason) if denied.
pub type PermissionGate = Box<dyn Fn(&str, bool, &serde_json::Value) -> std::result::Result<(), String> + Send + Sync>;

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
    cancel: CancellationToken,
    permission_gate: Option<Arc<PermissionGate>>,
}

impl Agent {
    /// Create a new agent.
    pub fn new(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
    ) -> Self {
        let session = Session::with_system(&config.system_prompt);
        let cancel = CancellationToken::new();
        Self {
            provider,
            tool_registry,
            config,
            session,
            cancel,
            permission_gate: None,
        }
    }

    /// Set a permission gate.
    pub fn with_permission_gate(mut self, gate: PermissionGate) -> Self {
        self.permission_gate = Some(Arc::new(gate));
        self
    }

    /// Get the cancellation token (to wire up Ctrl-C).
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Request cancellation (e.g. from a signal handler).
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Check permission for a tool call.
    fn check_permission(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        if let Some(gate) = &self.permission_gate {
            gate(tool_name, read_only, args)
        } else {
            Ok(()) // no gate = allow all
        }
    }

    /// Run the agent loop with a user prompt.
    pub async fn run(&mut self, input: &str) -> Result<()> {
        self.session.push(Message::user(input));
        let mut step = 0u32;

        loop {
            // Check cancellation.
            if self.cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            if self.config.max_steps > 0 && step >= self.config.max_steps {
                return Err(CoreError::MaxStepsExceeded);
            }
            step += 1;

            tracing::info!(step, "agent loop iteration");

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

            loop {
                tokio::select! {
                    chunk = rx.recv() => {
                        match chunk {
                            Some(chunk) => match chunk? {
                                Chunk::TextDelta(delta) => {
                                    eprint!("{}", delta);
                                    text.push_str(&delta);
                                }
                                Chunk::ToolCall(tc) => {
                                    tool_calls.push(tc);
                                }
                                Chunk::Usage { prompt_tokens, completion_tokens } => {
                                    tracing::debug!(prompt_tokens, completion_tokens, "usage stats");
                                }
                            },
                            None => break,
                        }
                    }
                    _ = self.cancel.cancelled() => {
                        return Err(CoreError::Cancelled);
                    }
                }
            }
            eprintln!();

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
                if self.cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }

                // Display tool invocation.
                eprintln!("\n\x1b[1;36m▶ {}\x1b[0m", tc.name);
                if !tc.arguments.is_empty() {
                    let display = format_args_pretty(&tc.arguments);
                    eprintln!("  \x1b[90m{}\x1b[0m", display);
                }

                let result = self.execute_tool(tc).await;
                match &result {
                    Ok(content) => {
                        let display = truncate_result(content, 500);
                        eprintln!("  \x1b[32m✓\x1b[0m {}", display);
                        self.session.push(Message {
                            role: crate::message::Role::Tool,
                            content: content.clone(),
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(false),
                        });
                    }
                    Err(e) => {
                        eprintln!("  \x1b[31m✗\x1b[0m {}", e);
                        tracing::warn!(tool = %tc.name, error = %e, "tool execution failed");
                        self.session.push(Message {
                            role: crate::message::Role::Tool,
                            content: format!("Tool error: {}", e),
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(true),
                        });
                    }
                }
            }
            eprintln!();
        }
    }

    /// Execute a single tool call (with permission check and cancellation).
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

        // Permission check.
        if let Err(reason) = self.check_permission(tool.name(), tool.read_only(), &args) {
            tracing::warn!(tool = %tc.name, reason = %reason, "permission denied");
            return Err(CoreError::ToolError(format!("Permission denied: {}", reason)));
        }

        tracing::info!(tool = %tc.name, "executing tool");

        // Execute with cancellation.
        tokio::select! {
            result = tool.execute(args) => result,
            _ = self.cancel.cancelled() => Err(CoreError::Cancelled),
        }
    }

    /// Get a reference to the session.
    pub fn session(&self) -> &Session {
        &self.session
    }
}

/// Pretty-print tool arguments, truncated.
fn format_args_pretty(args: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(args) {
        let s = serde_json::to_string_pretty(&val).unwrap_or_else(|_| args.to_string());
        if s.len() > 200 {
            format!("{}…", &s[..200])
        } else {
            s
        }
    } else {
        args.to_string()
    }
}

/// Truncate tool result for display.
fn truncate_result(content: &str, max: usize) -> String {
    if content.len() > max {
        format!("{}…\n  ({} bytes total)", &content[..max], content.len())
    } else {
        content.to_string()
    }
}
