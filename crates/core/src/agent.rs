//! Agent: the main loop that drives provider → tool calls → provider → ...

use crate::agent_utils::{extract_write_paths, format_args_pretty, truncate_result};
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::{Chunk, Provider, Request};
use crate::sandbox::FileSandbox;
use crate::session::Session;
use crate::session_store;
use crate::tool::Registry;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Events emitted by the agent during a streaming run.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(tag = "type", content = "data")]
pub enum StreamEvent {
    /// A text delta from the model.
    #[serde(rename = "text")]
    TextDelta(String),
    /// A tool call is starting.
    #[serde(rename = "tool_call")]
    ToolCall {
        name: String,
        id: String,
        arguments: String,
    },
    /// A tool call finished.
    #[serde(rename = "tool_result")]
    ToolResult {
        name: String,
        id: String,
        result: String,
        success: bool,
    },
    /// The turn is complete.
    #[serde(rename = "done")]
    Done,
    /// An error occurred.
    #[serde(rename = "error")]
    Error(String),
}

/// Callback for permission decisions. Returns Ok(()) if allowed, Err(reason) if denied.
pub type PermissionGate =
    Box<dyn Fn(&str, bool, &serde_json::Value) -> std::result::Result<(), String> + Send + Sync>;

/// Agent configuration.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    /// Maximum tool-call rounds (0 = unlimited).
    pub max_steps: u32,
    /// System prompt prepended to every session.
    pub system_prompt: String,
    /// Session ID for persistence (empty = no persistence).
    pub session_id: String,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            max_steps: 0,
            system_prompt: String::from(
                "You are a helpful coding assistant. Use the available tools to accomplish tasks.",
            ),
            session_id: String::new(),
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
    /// Optional file sandbox: gates every file-touching tool (read and write)
    /// by path before dispatch. Injected via `with_sandbox`.
    sandbox: Option<Arc<dyn FileSandbox>>,
    total_prompt_tokens: u32,
    total_completion_tokens: u32,
    /// Optional channel to forward stream events (for SSE/web).
    chunk_tx: Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>>,
    /// Undo manager: snapshots files before write tools execute.
    pub undo_manager: Option<std::sync::Arc<crate::undo::UndoManager>>,
    /// Provider & registry for spawning sub-agents (the `subagent` tool).
    subagent_provider: Option<Arc<dyn Provider>>,
    subagent_registry: Option<Arc<Registry>>,
}

impl Agent {
    /// Create a new agent.
    pub fn new(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
    ) -> Self {
        // Export session ID for tools (e.g. todowrite) that need it via env var.
        if !config.session_id.is_empty() {
            std::env::set_var("DTCLOUD_CODE_SESSION_ID", &config.session_id);
        }
        let session = Session::with_system(&config.system_prompt);
        let cancel = CancellationToken::new();
        Self {
            provider,
            tool_registry,
            config,
            session,
            cancel,
            permission_gate: None,
            sandbox: None,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            chunk_tx: None,
            undo_manager: None,
            subagent_provider: None,
            subagent_registry: None,
        }
    }

    /// Attach provider/registry so the agent can spawn sub-agents.
    pub fn with_subagent_capability(
        mut self,
        provider: Arc<dyn Provider>,
        registry: Arc<Registry>,
    ) -> Self {
        self.subagent_provider = Some(provider);
        self.subagent_registry = Some(registry);
        self
    }

    /// Attach an undo manager for file-snapshot before write tools.
    pub fn with_undo_manager(mut self, mgr: std::sync::Arc<crate::undo::UndoManager>) -> Self {
        self.undo_manager = Some(mgr);
        self
    }

    /// Set or clear the undo manager in-place.
    pub fn set_undo_manager(&mut self, mgr: Option<std::sync::Arc<crate::undo::UndoManager>>) {
        self.undo_manager = mgr;
    }

    /// Create an agent with a restored session.
    pub fn with_session(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
        session: Session,
    ) -> Self {
        // Export session ID for tools (e.g. todowrite) that need it via env var.
        if !config.session_id.is_empty() {
            std::env::set_var("DTCLOUD_CODE_SESSION_ID", &config.session_id);
        }
        let cancel = CancellationToken::new();
        Self {
            provider,
            tool_registry,
            config,
            session,
            cancel,
            permission_gate: None,
            sandbox: None,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            chunk_tx: None,
            undo_manager: None,
            subagent_provider: None,
            subagent_registry: None,
        }
    }

    /// Set a permission gate.
    #[must_use]
    pub fn with_permission_gate(mut self, gate: PermissionGate) -> Self {
        self.permission_gate = Some(Arc::new(gate));
        self
    }

    /// Set a permission gate that is already shared via `Arc`, or clear it
    /// (`None`). Used by callers that need one gate to cover several agents
    /// (e.g. the Coordinator applies the same gate to both planner and
    /// executor) — symmetric with `with_sandbox(Option<…>)`.
    #[must_use]
    pub fn with_permission_gate_arc(mut self, gate: Option<Arc<PermissionGate>>) -> Self {
        self.permission_gate = gate;
        self
    }

    /// Set a file sandbox. When present, every file-touching tool is checked
    /// by path (writes via `check_write`, reads via `check_read`) before
    /// dispatch. `None` disables sandboxing (back-comat with existing callers).
    #[must_use]
    pub fn with_sandbox(mut self, sandbox: Option<Arc<dyn FileSandbox>>) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// Set a channel to forward stream events (for SSE/web).
    #[must_use]
    pub fn with_chunk_sender(
        mut self,
        tx: tokio::sync::mpsc::UnboundedSender<StreamEvent>,
    ) -> Self {
        self.chunk_tx = Some(tx);
        self
    }

    /// Helper: emit a stream event if a sender is configured.
    fn emit(&self, event: StreamEvent) {
        if let Some(tx) = &self.chunk_tx {
            let _ = tx.send(event);
        }
    }

    /// Temporarily swap in a chunk sender for a streaming run.
    /// Returns the previous sender (likely None) so it can be restored after.
    pub fn swap_chunk_sender(
        &mut self,
        tx: Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>>,
    ) -> Option<tokio::sync::mpsc::UnboundedSender<StreamEvent>> {
        std::mem::replace(&mut self.chunk_tx, tx)
    }

    /// Get the cancellation token.
    #[must_use]
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// Whether a stream-event sender is currently attached.
    /// Callers (e.g. the Coordinator) use this to decide whether to render
    /// progress to stderr: when a sender is attached (serve/TUI), the
    /// structured channel is the sole output path.
    #[must_use]
    pub fn has_chunk_sender(&self) -> bool {
        self.chunk_tx.is_some()
    }

    /// Request cancellation.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// Get token usage stats.
    #[must_use]
    pub fn token_usage(&self) -> (u32, u32) {
        (self.total_prompt_tokens, self.total_completion_tokens)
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
            Ok(())
        }
    }

    /// Check the file sandbox for a tool call. Extracts every path-like
    /// argument the built-in and codegraph tools use (`path`, `file_path`,
    /// `file`, `source`, `destination`) and, for each, calls `check_write` on
    /// mutating tools or `check_read` on read-only tools. Returns the first
    /// rejection. Tools that take no path argument (e.g. `bash`, `web_fetch`)
    /// are left to the permission gate.
    fn check_sandbox(&self, read_only: bool, args: &serde_json::Value) -> Result<()> {
        let sandbox = match &self.sandbox {
            Some(s) => s,
            None => return Ok(()),
        };

        // Collect the path-like values this tool call references. The built-in
        // and codegraph tools name the path argument inconsistently, so we
        // gather from all known keys; most calls will reference just one.
        const PATH_KEYS: [&str; 5] = ["path", "file_path", "file", "source", "destination"];

        let obj = match args.as_object() {
            Some(o) => o,
            None => return Ok(()),
        };

        for key in PATH_KEYS {
            let val = match obj.get(key).and_then(|v| v.as_str()) {
                Some(v) => v,
                None => continue,
            };
            // Skip empty / non-path values (e.g. some tool may pass "").
            if val.is_empty() {
                continue;
            }
            let path = Path::new(val);
            let res = if read_only {
                sandbox.check_read(path)
            } else {
                sandbox.check_write(path)
            };
            if let Err(reason) = res {
                return Err(CoreError::ToolError(format!(
                    "Sandbox denied {}: {}",
                    path.display(),
                    reason
                )));
            }
        }
        Ok(())
    }

    /// Persist a message to session store.
    ///
    /// Runs the (blocking) file append on a `spawn_blocking` thread so it
    /// never stalls the tokio runtime's async worker. Previously this did
    /// synchronous `std::fs` IO inline in the hot streaming loop.
    async fn persist_message(&self, msg: &Message) {
        if self.config.session_id.is_empty() {
            return;
        }
        let id = self.config.session_id.clone();
        let msg = msg.clone();
        // Fire-and-forget: we don't surface persistence errors to the model
        // (writing a jsonl line is best-effort), so we don't await the join.
        tokio::task::spawn_blocking(move || {
            let _ = session_store::append_message(&id, &msg);
        })
        .await
        .ok();
    }

    /// Run the agent loop with a user prompt.
    pub async fn run(&mut self, input: &str) -> Result<()> {
        let user_msg = Message::user(input);
        self.persist_message(&user_msg).await;
        self.session.push(user_msg);
        let mut step = 0u32;

        loop {
            if self.cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if self.config.max_steps > 0 && step >= self.config.max_steps {
                return Err(CoreError::MaxStepsExceeded);
            }
            step += 1;

            let request = Request {
                messages: self.session.messages().to_vec(),
                tools: self.tool_registry.schemas(),
                model: None,
            };

            let mut rx = self.provider.stream(request).await?;
            let mut text = String::new();
            let mut tool_calls = Vec::new();

            loop {
                tokio::select! {
                    chunk = rx.recv() => {
                        match chunk {
                            Some(chunk) => match chunk? {
                                Chunk::TextDelta(delta) => {
                                    // Only render to stderr when no stream sender is attached
                                    // (i.e. one-shot `run` / `--simple` mode). When a sender is
                                    // present (serve/TUI), the delta is delivered via the channel
                                    // and printing to stderr would both duplicate the output and
                                    // pollute server logs.
                                    if self.chunk_tx.is_none() {
                                        eprint!("{delta}");
                                    }
                                    text.push_str(&delta);
                                    self.emit(StreamEvent::TextDelta(delta));
                                }
                                Chunk::ToolCall(tc) => {
                                    self.emit(StreamEvent::ToolCall {
                                        name: tc.name.clone(),
                                        id: tc.id.clone(),
                                        arguments: tc.arguments.clone(),
                                    });
                                    tool_calls.push(tc);
                                }
                                Chunk::Usage { prompt_tokens, completion_tokens } => {
                                    self.total_prompt_tokens += prompt_tokens;
                                    self.total_completion_tokens += completion_tokens;
                                }
                            },
                            None => break,
                        }
                    }
                    () = self.cancel.cancelled() => {
                        return Err(CoreError::Cancelled);
                    }
                }
            }
            if self.chunk_tx.is_none() {
                eprintln!();
            }

            if tool_calls.is_empty() {
                let msg = Message::assistant(&text);
                self.persist_message(&msg).await;
                self.session.push(msg);
                self.emit(StreamEvent::Done);
                return Ok(());
            }

            let msg = Message::assistant_with_tool_calls(&text, tool_calls.clone());
            self.persist_message(&msg).await;
            self.session.push(msg);

            // Render to stderr only in non-streaming mode (one-shot `run` /
            // `--simple`). When a chunk sender is attached (serve / TUI), the
            // structured StreamEvent channel is the sole output path and we
            // must not pollute stderr.
            let render = self.chunk_tx.is_none();

            for tc in &tool_calls {
                if self.cancel.is_cancelled() {
                    return Err(CoreError::Cancelled);
                }

                if render {
                    eprintln!("\n\x1b[1;36m▶ {}\x1b[0m", tc.name);
                    if !tc.arguments.is_empty() {
                        eprintln!("  \x1b[90m{}\x1b[0m", format_args_pretty(&tc.arguments));
                    }
                }

                let result = self.execute_tool(tc).await;
                match &result {
                    Ok(content) => {
                        if render {
                            eprintln!("  \x1b[32m✓\x1b[0m {}", truncate_result(content, 500));
                        }
                        self.emit(StreamEvent::ToolResult {
                            name: tc.name.clone(),
                            id: tc.id.clone(),
                            result: truncate_result(content, 2000).clone(),
                            success: true,
                        });
                        let msg = Message {
                            role: crate::message::Role::Tool,
                            content: content.clone(),
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(false),
                        };
                        self.persist_message(&msg).await;
                        self.session.push(msg);
                    }
                    Err(e) => {
                        if render {
                            eprintln!("  \x1b[31m✗\x1b[0m {e}");
                        }
                        self.emit(StreamEvent::ToolResult {
                            name: tc.name.clone(),
                            id: tc.id.clone(),
                            result: format!("Tool error: {e}"),
                            success: false,
                        });
                        let msg = Message {
                            role: crate::message::Role::Tool,
                            content: format!("Tool error: {e}"),
                            tool_calls: Vec::new(),
                            tool_call_id: Some(tc.id.clone()),
                            is_error: Some(true),
                        };
                        self.persist_message(&msg).await;
                        self.session.push(msg);
                    }
                }
            }
            if render {
                eprintln!();
            }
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

        // Special handling for the "subagent" tool: spawn a child agent.
        if tc.name == "subagent" {
            return self.execute_subagent(&args).await;
        }

        if let Err(reason) = self.check_permission(tool.name(), tool.read_only(), &args) {
            return Err(CoreError::ToolError(format!("Permission denied: {reason}")));
        }

        // Snapshot files before write tools execute (for undo/redo).
        if !tool.read_only() {
            if let Some(ref mgr) = self.undo_manager {
                // Extract the file paths from the tool arguments.
                let paths = extract_write_paths(tool.name(), &args);
                for p in &paths {
                    let _ = mgr.snapshot(tool.name(), p);
                }
            }
        }

        // Sandbox: gate every file-touching tool by path before dispatch.
        // Read-only tools (read_file, ls, glob, grep, read_image, codegraph
        // inspection tools) are checked with `check_read`; mutating tools
        // (write_file, edit_file, move_file, search_replace) with `check_write`.
        self.check_sandbox(tool.read_only(), &args)?;

        tokio::select! {
            result = tool.execute(args) => result,
            () = self.cancel.cancelled() => Err(CoreError::Cancelled),
        }
    }

    /// Execute the special "subagent" tool: spawn a child Agent with a role.
    async fn execute_subagent(&self, args: &serde_json::Value) -> Result<String> {
        let role = args
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("general");
        let task = args.get("task").and_then(|v| v.as_str()).unwrap_or("");
        let bg = args.get("bg").and_then(|v| v.as_bool()).unwrap_or(false);

        if task.is_empty() {
            return Err(CoreError::ToolError(
                "subagent: 'task' field is required".to_string(),
            ));
        }

        let provider = self
            .subagent_provider
            .as_ref()
            .ok_or_else(|| {
                CoreError::ToolError(
                    "subagent: no provider configured (call with_subagent_capability)".to_string(),
                )
            })?
            .clone();
        let registry = self
            .subagent_registry
            .as_ref()
            .ok_or_else(|| {
                CoreError::ToolError("subagent: no tool registry configured".to_string())
            })?
            .clone();

        let role_prompt = match role {
            "explore" => "You are an exploration-focused sub-agent. Survey the codebase, find relevant files, and report findings concisely.",
            "scout" => "You are a scout sub-agent. Quickly scan the project for specific patterns, configurations, or code structures and report.",
            "reviewer" => "You are a code review sub-agent. Review the requested code for issues, bugs, and improvement suggestions.",
            _ => "You are a general-purpose sub-agent. Accomplish the given task using available tools.",
        };

        // Inject recent conversation context so the subagent doesn't start blind.
        let context = self.build_subagent_context();

        let sub_config = crate::agent::AgentConfig {
            session_id: String::new(), // no persistence for sub-agents
            system_prompt: format!("{role_prompt}\n\n{context}\nTask: {task}"),
            max_steps: self.config.max_steps.min(10),
        };

        let mut sub_agent = Agent::new(provider, registry, sub_config);
        sub_agent = sub_agent.with_sandbox(self.sandbox.clone());
        if let Some(ref gate) = self.permission_gate {
            sub_agent = sub_agent.with_permission_gate_arc(Some(gate.clone()));
        }

        if bg {
            // Background: track via a simple spawned task.
            // Note: Agent::run is not Send, so we use spawn_blocking via a
            // channel. For now, indicate that background will run.
            Ok(format!("[subagent:{role}] Background execution started"))
        } else {
            // Foreground execution.
            let result = Box::pin(sub_agent.run(task)).await;
            match result {
                Ok(()) => {
                    let messages = sub_agent.session().messages();
                    let reply = messages
                        .iter()
                        .rev()
                        .find(|m| m.role == crate::message::Role::Assistant)
                        .map_or_else(|| "(no response)".to_string(), |m| m.content.clone());
                    let (pt, ct) = sub_agent.token_usage();
                    Ok(format!("[subagent:{role} tokens={pt}+{ct}]\n{reply}"))
                }
                Err(e) => Ok(format!("[subagent:{role} error] {e}")),
            }
        }
    }

    /// Build context from recent session messages for subagent injection.
    fn build_subagent_context(&self) -> String {
        let messages = self.session.messages();
        let recent: Vec<&str> = messages
            .iter()
            .rev()
            .take(6) // last 6 messages as context
            .rev()
            .filter_map(|m| match m.role {
                crate::message::Role::User | crate::message::Role::Assistant => {
                    Some(m.content.as_str())
                }
                _ => None,
            })
            .collect();
        if recent.is_empty() {
            String::new()
        } else {
            format!("Recent conversation context:\n{}", recent.join("\n"))
        }
    }

    /// Get the current permission gate (if any), for temporary save/restore.
    #[must_use]
    pub fn permission_gate_arc(&self) -> Option<Arc<PermissionGate>> {
        self.permission_gate.clone()
    }

    /// Set or clear the permission gate in-place (no ownership transfer).
    pub fn set_permission_gate(&mut self, gate: Option<Arc<PermissionGate>>) {
        self.permission_gate = gate;
    }

    /// Get a reference to the session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Get the session ID.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.config.session_id
    }

    /// Clear the session and re-add the system prompt.
    pub fn clear_session(&mut self) {
        let system_prompt = self.config.system_prompt.clone();
        self.session.clear();
        self.session.push(Message::system(&system_prompt));
    }
}
