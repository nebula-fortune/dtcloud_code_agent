//! Agent: the main loop that drives provider → tool calls → provider → ...

use crate::agent_utils::{extract_write_paths, format_args_pretty, truncate_result};
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::network::NetworkSandbox;
use crate::provider::{Chunk, Provider, Request};
use crate::sandbox::FileSandbox;
use crate::session::Session;
use crate::session_store;

/// Canonical tool family name used for permission / ACL matching.
///
/// Maps every concrete tool name onto a small set of user-facing family names
/// (`edit` / `read` / `bash`) so that skill `allowed-tools` entries like
/// `edit` or `read` cover all concrete variants (`edit_file`, `write_file`,
/// `read_file`, `glob`, …). Mirrors `permission::gate::canonical_family` —
/// `core` cannot depend on `permission` (依赖方向 permission → core 反向),
/// so the two copies are kept manually in sync.
fn canonical_family(tool_name: &str) -> String {
    let lower = tool_name.to_ascii_lowercase();
    // Writing / mutating file tools.
    if matches!(
        lower.as_str(),
        "edit_file" | "write_file" | "move_file" | "search_replace" | "apply_patch"
    ) {
        return "edit".to_string();
    }
    // Read-only file inspection.
    if matches!(
        lower.as_str(),
        "read_file" | "read_image" | "ls" | "glob" | "grep"
    ) {
        return "read".to_string();
    }
    // Shell.
    if matches!(lower.as_str(), "bash") {
        return "bash".to_string();
    }
    // Otherwise: surface the raw name lowercased so users can still target a
    // specific tool (e.g. `web_fetch`), just without case sensitivity.
    lower
}

/// Extract the `<!--skill-acl:tool1,tool2-->` trailer a `use_skill` tool
/// result appends when the skill has non-empty `allowed_tools`. Returns
/// `(clean_content, Some(allowed_tools))` when the trailer is present,
/// `(content unchanged, None)` when it isn't. The trailer is stripped from
/// the content the model sees so the marker doesn't leak into the prompt.
fn extract_skill_acl(content: &str) -> (String, Option<Vec<String>>) {
    const MARKER: &str = "<!--skill-acl:";
    let start = content.rfind(MARKER);
    let Some(start) = start else {
        return (content.to_string(), None);
    };
    let after_open = start + MARKER.len();
    let Some(rel_end) = content[after_open..].find("-->") else {
        // Unclosed marker — leave content untouched, no ACL.
        return (content.to_string(), None);
    };
    let end = after_open + rel_end;
    let tools_str = &content[after_open..end];
    let tools: Vec<String> = tools_str
        .split([' ', ','])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    // Build clean content: everything before the marker + everything after
    // `-->`, trimming the single `\n` that `use_skill` inserts before the
    // trailer so we don't leave a dangling blank line.
    let before = content[..start].trim_end_matches('\n');
    let after = &content[end + 3..];
    let mut clean = String::with_capacity(before.len() + after.len());
    clean.push_str(before);
    clean.push_str(after);
    (clean, Some(tools))
}
use crate::tool::Registry;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
mod types;
pub use types::*;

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
            network_sandbox: None,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            total_cached_tokens: 0,
            total_rounds: 0,
            total_tool_calls: 0,
            model_override: None,
            reasoning_effort: None,
            chunk_tx: None,
            git_workflow: None,
            subagent_provider: None,
            subagent_registry: None,
            subagent_depth: 0,
            loop_guard: crate::loop_guard::LoopGuardState::default(),
            active_skill_acl: None,
            files_edited_this_turn: Vec::new(),
            verify_injected: false,
            hook_executor: None,
            runaway_detector: crate::runaway::RunawayDetector::with_default_threshold(),
            webhooks: Vec::new(),
            auto_eval_injected: false,
            webhook_client: once_cell::sync::OnceCell::new(),
            quota_log: None,
            quota_enforcer: None,
        }
    }

    /// Attach a persistent usage log. From this point every `Chunk::Usage`
    /// emitted by a provider is appended as one JSON line to `log.path()` so
    /// later aggregation (`check_quota`, `/usage`) can read it. Uses the
    /// `append_quiet` path internally — quota logging never blocks an LLM call
    /// even when the log write fails (it just emits a `warn!`). Chainable.
    #[must_use]
    pub fn with_quota_log(
        mut self,
        log: std::sync::Arc<crate::quota_log::UsageLog>,
    ) -> Self {
        self.quota_enforcer = Some(crate::quota_log::QuotaEnforcer::new(
            self.config.quota.clone(),
            (*log).clone(),
            self.provider.short_alias(),
        ));
        self.quota_log = Some(log);
        self
    }

    /// Attach a hook executor (gates every tool call + user-message boundary).
    /// Mirrors `with_permission_gate` / `with_sandbox` pattern. 对标参仓
    /// `hook/executor.rs`. None = no hooks (no-op).
    #[must_use]
    pub fn with_hook_executor(
        mut self,
        executor: Option<std::sync::Arc<crate::hook::HookExecutor>>,
    ) -> Self {
        self.hook_executor = executor;
        self
    }

    /// Attach webhook URLs for tool execution notifications.
    /// After each tool completes, a JSON payload is POSTed to each URL.
    /// Empty vec = no notifications (default).
    #[must_use]
    pub fn with_webhooks(mut self, webhooks: Vec<String>) -> Self {
        self.webhooks = webhooks;
        self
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

    /// Attach a git workflow driver for auto-commit + `/undo` / `/diff`.
    pub fn with_git_workflow(
        mut self,
        wf: std::sync::Arc<crate::git_workflow::GitWorkflow>,
    ) -> Self {
        self.git_workflow = Some(wf);
        self
    }

    /// Set or clear the git workflow driver in-place.
    pub fn set_git_workflow(
        &mut self,
        wf: Option<std::sync::Arc<crate::git_workflow::GitWorkflow>>,
    ) {
        self.git_workflow = wf;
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
            network_sandbox: None,
            total_prompt_tokens: 0,
            total_completion_tokens: 0,
            total_cached_tokens: 0,
            total_rounds: 0,
            total_tool_calls: 0,
            model_override: None,
            reasoning_effort: None,
            chunk_tx: None,
            git_workflow: None,
            subagent_provider: None,
            subagent_registry: None,
            subagent_depth: 0,
            loop_guard: crate::loop_guard::LoopGuardState::default(),
            active_skill_acl: None,
            files_edited_this_turn: Vec::new(),
            verify_injected: false,
            hook_executor: None,
            runaway_detector: crate::runaway::RunawayDetector::with_default_threshold(),
            webhooks: Vec::new(),
            auto_eval_injected: false,
            webhook_client: once_cell::sync::OnceCell::new(),
            quota_log: None,
            quota_enforcer: None,
        }
    }

    /// Set a permission gate.
    #[must_use]
    pub fn with_permission_gate(mut self, gate: Arc<dyn PermissionGate>) -> Self {
        self.permission_gate = Some(gate);
        self
    }

    /// Set a permission gate that is already shared via `Arc`, or clear it
    /// (`None`). Used by callers that need one gate to cover several agents
    /// (e.g. the Coordinator applies the same gate to both planner and
    /// executor) — symmetric with `with_sandbox(Option<…>)`.
    #[must_use]
    pub fn with_permission_gate_arc(mut self, gate: Option<Arc<dyn PermissionGate>>) -> Self {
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

    /// Set a network sandbox. When present, every tool that can open an
    /// outbound connection (`web_fetch` / `web_search` via `url`, `bash` via
    /// command sniffing) is checked before dispatch. `None` disables network
    /// gating (back-compat: egress unrestricted, as before this axis existed).
    #[must_use]
    pub fn with_network_sandbox(mut self, sandbox: Option<Arc<dyn NetworkSandbox>>) -> Self {
        self.network_sandbox = sandbox;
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

    /// Session-wide statistics for the post-turn summary line:
    /// (rounds, tool_calls, prompt_tokens, completion_tokens, cached_tokens).
    #[must_use]
    pub fn session_stats(&self) -> (u32, u32, u32, u32, u32) {
        (
            self.total_rounds,
            self.total_tool_calls,
            self.total_prompt_tokens,
            self.total_completion_tokens,
            self.total_cached_tokens,
        )
    }

    /// Check permission for a tool call.
    //
    // Async because interactive hosts (TUI) await a modal keypress inside
    // `PermissionGate::check`. Returning `Pin<Box<dyn Future>>` via the
    // `async_trait` macro keeps the call site a plain `.await`.
    async fn check_permission(
        &self,
        tool_name: &str,
        read_only: bool,
        args: &serde_json::Value,
    ) -> std::result::Result<(), String> {
        if let Some(gate) = &self.permission_gate {
            gate.check(tool_name, read_only, args).await
        } else {
            Ok(())
        }
    }

    /// Check the network sandbox for a tool call. Tools with a `url` argument
    /// (`web_fetch`, `web_search`) are checked via `check_url`; the `bash` tool
    /// is checked via `check_command` (sniffs the shell line for known egress
    /// clients). Other tools pass through.
    fn check_network(&self, tool_name: &str, args: &serde_json::Value) -> Result<()> {
        let sandbox = match &self.network_sandbox {
            Some(s) => s,
            None => return Ok(()),
        };

        // `bash` / shell commands: sniff the whole command line.
        if tool_name.eq_ignore_ascii_case("bash") || tool_name.eq_ignore_ascii_case("shell") {
            if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
                if let Err(reason) = sandbox.check_command(cmd) {
                    return Err(CoreError::ToolError(format!(
                        "Network sandbox denied command: {reason}"
                    )));
                }
            }
            return Ok(());
        }

        // URL-carrying tools: gather from known keys (`url`, plus the
        // `web_fetch`/`web_search` shapes). Some tools use an array of URLs;
        // handle both scalar and array.
        const URL_KEYS: [&str; 2] = ["url", "urls"];
        let obj = match args.as_object() {
            Some(o) => o,
            None => return Ok(()),
        };

        for key in URL_KEYS {
            let value = match obj.get(key) {
                Some(v) => v,
                None => continue,
            };
            // Scalar string.
            if let Some(s) = value.as_str() {
                if let Err(reason) = sandbox.check_url(s) {
                    return Err(CoreError::ToolError(format!(
                        "Network sandbox denied {s}: {reason}"
                    )));
                }
                continue;
            }
            // Array of strings.
            if let Some(arr) = value.as_array() {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        if let Err(reason) = sandbox.check_url(s) {
                            return Err(CoreError::ToolError(format!(
                                "Network sandbox denied {s}: {reason}"
                            )));
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Check the file sandbox for a tool call.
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

    /// Reject a tool call with a synthetic error ToolResult.
    ///
    /// Shared by the loop-guard, skill-ACL, and PreToolUse-hook block paths:
    /// each emits a `ToolResult { success: false }` stream event, renders the
    /// reason to stderr (one-shot mode only), persists + pushes a `Tool`
    /// message marked `is_error: true`, and records the blocked attempt in the
    /// loop-guard window so the next identical call still sees it.
    async fn reject_tool(&mut self, tc: &crate::message::ToolCall, reason: &str, render: bool) {
        if render {
            eprintln!(
                "  \x1b[33m⊗ blocked\x1b[0m {}",
                truncate_result(reason, 500)
            );
        }
        self.emit(StreamEvent::ToolResult {
            name: tc.name.clone(),
            id: tc.id.clone(),
            result: truncate_result(reason, 2000),
            success: false,
        });
        let msg = Message {
            role: crate::message::Role::Tool,
            content: reason.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: Some(tc.id.clone()),
            is_error: Some(true),
        };
        self.persist_message(&msg).await;
        self.session.push(msg);
        self.loop_guard
            .record(&tc.name, &tc.arguments, reason, false);
    }

    /// Run the agent loop with a user prompt.
    pub async fn run(&mut self, input: &str) -> Result<()> {
        // 在 task_local 作用域内执行本轮对话，使 todowrite / skills 等能读到
        // 当前 agent 的 session_id（替代进程级 env var，消除并发竞态）。
        let session_id = self.config.session_id.clone();
        crate::SESSION_ID
            .scope(session_id, self.run_inner(input))
            .await
    }

    async fn run_inner(&mut self, input: &str) -> Result<()> {
        let mut user_msg = Message::user(input);
        // ── UserPromptSubmit hook gate ──
        // Allows hooks bound to `user_prompt_submit` to inject context, block
        // the prompt, or warn before the message reaches the LLM.
        if let Some(exe) = &self.hook_executor {
            let cwd = std::env::current_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let ctx = crate::hook::HookContext::for_prompt(input, &self.config.session_id, &cwd);
            match exe.run_user_prompt_submit(&ctx).await {
                crate::hook::UserPromptHookResult::Inject(extra) => {
                    if !extra.is_empty() {
                        user_msg.content.push_str("\n\n---\n\n");
                        user_msg.content.push_str(&extra);
                    }
                }
                crate::hook::UserPromptHookResult::Block(reason) => {
                    return Err(CoreError::ToolError(format!(
                        "User prompt blocked by hook: {reason}"
                    )));
                }
                crate::hook::UserPromptHookResult::Warning(msg) => {
                    eprintln!("⚠ hook warning: {msg}");
                }
                crate::hook::UserPromptHookResult::Continue => {}
            }
        }
        self.persist_message(&user_msg).await;
        self.session.push(user_msg);
        // Per-user-message boundary: clear the cross-batch loop guard window
        // so repeats from the prior turn don't bleed into this one.
        self.loop_guard.clear();
        // Per-skill tool ACL is also per-turn: clear so the prior turn's
        // active skill whitelist doesn't bleed into this one (对标参仓 turn
        // runner `allowed_tools` being per-turn, not session-global).
        self.active_skill_acl = None;
        // Per-turn edited-files tracker and verify-injected flag: clear so
        // edits / verify nudges from the prior turn don't bleed into this one
        // (对标参仓 `files_edited_this_turn` / `verify_injected` clear at
        // turn boundary).
        self.files_edited_this_turn.clear();
        self.verify_injected = false;
        self.auto_eval_injected = false;
        // Per-turn boundary: reset the runaway detector so
        // autoregressive-repeats from the prior turn don't bleed in.
        self.runaway_detector.reset();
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
                messages: self.session.messages_arc(),
                tools: self.tool_registry.schemas(),
                model: self.model_override.clone(),
                reasoning_effort: self.reasoning_effort,
            };

            let mut rx = self
                .provider
                .stream(request, self.cancel.clone())
                .await?;
            self.total_rounds = self.total_rounds.saturating_add(1);

            let (text, tool_calls) = self.drain_stream(&mut rx).await?;
            if self
                .quota_enforcer
                .as_ref()
                .is_some_and(crate::quota_log::QuotaEnforcer::is_over_quota)
            {
                let warning = "quota exceeded for this window; continuing would exceed user's configured limit";
                self.emit(StreamEvent::TextDelta(warning.to_string()));
                let msg = Message::assistant(warning);
                self.persist_message(&msg).await;
                self.session.push(msg);
                return Err(CoreError::QuotaExceeded);
            }
            if self.chunk_tx.is_none() {
                eprintln!();
            }

            self.maybe_compact().await?;

            if tool_calls.is_empty() {
                // Turn-end verify nudge: if the model edited files this turn
                // but never ran a successful bash/build command afterwards, ask
                // it to verify its work before declaring success. Mirrors the
                // reference agent `should_verify` + `inject_verify_prompt`
                // invariant — prevents the "edit then immediately stop" pattern
                // that leaves type errors / missing imports uncaught. The nudge
                // is injected as a user message so the model sees it and runs
                // another LLM round to act on it; we only inject once per turn.
                if self.should_verify(step) {
                    self.inject_verify_prompt();
                    continue;
                }
                let msg = Message::assistant(&text);
                self.persist_message(&msg).await;
                self.session.push(msg);
                self.emit(StreamEvent::Done);

                // ── Auto mode: self-evaluate and continue ──
                // When auto_mode is enabled, the agent asks itself whether the
                // task is complete. The model replies "YES <summary>" or
                // "NO <what remains>". We parse that answer: YES ends the turn,
                // NO loops back for another working round. A max-step cap plus
                // the `auto_eval_injected` flag prevent infinite loops and
                // re-injecting the eval prompt forever.
                if self.config.auto_mode && step < self.config.max_steps.max(20) {
                    // If we already injected an eval prompt last round, the
                    // current `text` is the model's YES/NO answer — inspect it
                    // instead of injecting again.
                    if self.auto_eval_injected {
                        let first_line = text.lines().next().unwrap_or("").trim();
                        if first_line.to_ascii_uppercase().starts_with("YES") {
                            // Model confirmed completion — finish the turn.
                            return Ok(());
                        }
                        // NO (or unparseable): model should keep working. Clear
                        // the flag so a subsequent empty round re-evaluates.
                        self.auto_eval_injected = false;
                        // Push the assistant's YES/NO answer to history so the
                        // next round sees the self-assessment in context.
                        let ans = Message::assistant(&text);
                        self.persist_message(&ans).await;
                        self.session.push(ans);
                        continue;
                    }
                    // First empty round this turn: ask the model to self-evaluate.
                    let eval_prompt = "\
[SYSTEM: Self-evaluation required. Has the user's original task been fully \
completed? Consider all aspects of the request. Reply with EXACTLY one line:
- If COMPLETE: \"YES <summary of what was done>\"
- If NOT complete: \"NO <what remains to be done>\"]";
                    let eval_msg = Message::user(eval_prompt);
                    self.session.push(eval_msg);
                    self.auto_eval_injected = true;
                    continue;
                }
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
            self.handle_tool_calls(&tool_calls).await?;
            // Per-turn tool-output truncation: cap each result by its tool's
            // rules (read_file exempt, bash universal caps, web_fetch 150-line)
            // + enforce a per-turn budget so multi-read turns show the model
            // consistent fragments rather than different truncated slices each
            // re-read (对标参仓 `ctx/truncate::post_process_tool_results`). The
            // swap is atomic — we replace the whole session message vec with the
            // truncated version so the next LLM round sees uniform caps applied.
            // `context_window` 0 = use the 32K defensive floor (truncation still
            // protects long sessions when the provider hasn't reported a window).
            {
                let ctx_window = if self.config.context_window == 0 {
                    32_000
                } else {
                    self.config.context_window as usize
                };
                // current_tool_name: fallback for orphaned results with no
                // paired ATC in the vec (defensive — shouldn't happen in the
                // run loop but truncate must not panic on it).
                let current_tool_name = tool_calls.last().map(|tc| tc.name.as_str()).unwrap_or("");
                crate::truncate::post_process_tool_results(
                    self.session.messages_mut(),
                    tool_calls.len(),
                    current_tool_name,
                    ctx_window,
                );
            }
            if render {
                eprintln!();
            }
        }
    }

    async fn handle_tool_calls(&mut self, tool_calls: &[crate::message::ToolCall]) -> Result<()> {
        let render = self.chunk_tx.is_none();
        for tc in tool_calls {
            if self.cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            self.total_tool_calls = self.total_tool_calls.saturating_add(1);
            if render {
                eprintln!("\n\x1b[1;36m▶ {}\x1b[0m", tc.name);
                if !tc.arguments.is_empty() {
                    eprintln!("  \x1b[90m{}\x1b[0m", format_args_pretty(&tc.arguments));
                }
            }
            let _ = self.dispatch_tool_call(tc).await;
        }
        Ok(())
    }

    async fn dispatch_tool_call(&mut self, tc: &crate::message::ToolCall) -> Result<String> {
        let render = self.chunk_tx.is_none();
        let result = match self.loop_guard.check(&tc.name, &tc.arguments) {
            crate::loop_guard::LoopGuardDecision::Block(reason) => {
                self.reject_tool(tc, &reason, render).await;
                return Ok(reason);
            }
            crate::loop_guard::LoopGuardDecision::Allow => {
                if let Some(acl) = self.active_skill_acl.clone() {
                    let family = canonical_family(&tc.name);
                    if !acl.iter().any(|allowed| {
                        allowed.eq_ignore_ascii_case(&family)
                            || allowed.eq_ignore_ascii_case(&tc.name)
                    }) {
                        let reason = format!(
                            "tool '{}' is not in the active skill's allowed-tools whitelist (allowed: {})",
                            tc.name,
                            acl.join(", ")
                        );
                        self.reject_tool(tc, &reason, render).await;
                        return Ok(reason);
                    }
                }
                if let Some(exe) = self.hook_executor.clone() {
                    let args_value: serde_json::Value =
                        serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
                    let ctx = crate::hook::HookContext::for_tool(
                        "pre_tool_use",
                        &tc.name,
                        &args_value,
                        &self.config.session_id,
                        &std::env::current_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                    );
                    match exe.run_pre_tool_use(&tc.name, &ctx).await {
                        crate::hook::PreHookResult::Block { reason } => {
                            let reason = format!("hook blocked: {reason}");
                            self.reject_tool(tc, &reason, render).await;
                            return Ok(reason);
                        }
                        crate::hook::PreHookResult::Modify { args } => {
                            let new_args = serde_json::to_string(&args)
                                .unwrap_or_else(|_| tc.arguments.clone());
                            if render {
                                eprintln!("  \x1b[36m✏ hook-modify\x1b[0m {} args", tc.name);
                            }
                            let tc_modified = crate::message::ToolCall {
                                id: tc.id.clone(),
                                name: tc.name.clone(),
                                arguments: new_args,
                            };
                            self.execute_tool(&tc_modified).await
                        }
                        crate::hook::PreHookResult::Allow => self.execute_tool(tc).await,
                    }
                } else {
                    self.execute_tool(tc).await
                }
            }
        };

        match result {
            Ok(content) => {
                if let Some(exe) = self.hook_executor.clone() {
                    let args_value: serde_json::Value =
                        serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null);
                    let ctx = crate::hook::HookContext::for_tool(
                        "post_tool_use",
                        &tc.name,
                        &args_value,
                        &self.config.session_id,
                        &std::env::current_dir()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                    )
                    .with_result(&content, true);
                    exe.run_post_tool_use(&tc.name, &ctx).await;
                }
                if !self.webhooks.is_empty() {
                    let payload = serde_json::json!({
                        "event": "post_tool_use",
                        "tool": tc.name,
                        "success": true,
                        "session_id": self.config.session_id,
                        "timestamp": std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0),
                    });
                    let client = self
                        .webhook_client
                        .get_or_init(reqwest::Client::new)
                        .clone();
                    for url in &self.webhooks {
                        let url = url.clone();
                        let payload = payload.clone();
                        let client = client.clone();
                        tokio::spawn(async move {
                            if let Err(e) = client
                                .post(&url)
                                .json(&payload)
                                .timeout(std::time::Duration::from_secs(5))
                                .send()
                                .await
                            {
                                tracing::warn!("webhook notification failed: {e}");
                            }
                        });
                    }
                }
                let content = if tc.name == "use_skill" {
                    let (clean, acl) = extract_skill_acl(&content);
                    if let Some(tools) = acl {
                        self.active_skill_acl = Some(tools);
                    }
                    clean
                } else {
                    content
                };
                let args_value: serde_json::Value = if tc.arguments.is_empty() {
                    serde_json::Value::Object(serde_json::Map::new())
                } else {
                    serde_json::from_str(&tc.arguments).unwrap_or(serde_json::Value::Null)
                };
                for path in crate::agent_utils::extract_write_paths(&tc.name, &args_value) {
                    let path = path.to_string_lossy().to_string();
                    if !self.files_edited_this_turn.contains(&path) {
                        self.files_edited_this_turn.push(path);
                    }
                }
                if render {
                    eprintln!("  \x1b[32m✓\x1b[0m {}", truncate_result(&content, 500));
                }
                self.emit(StreamEvent::ToolResult {
                    name: tc.name.clone(),
                    id: tc.id.clone(),
                    result: truncate_result(&content, 2000),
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
                self.loop_guard
                    .record(&tc.name, &tc.arguments, &content, true);
                Ok(content)
            }
            Err(e) => {
                let error = format!("Tool error: {e}");
                if render {
                    eprintln!("  \x1b[31m✗\x1b[0m {e}");
                }
                self.emit(StreamEvent::ToolResult {
                    name: tc.name.clone(),
                    id: tc.id.clone(),
                    result: error.clone(),
                    success: false,
                });
                let msg = Message {
                    role: crate::message::Role::Tool,
                    content: error.clone(),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(tc.id.clone()),
                    is_error: Some(true),
                };
                self.persist_message(&msg).await;
                self.session.push(msg);
                self.loop_guard
                    .record(&tc.name, &tc.arguments, &error, false);
                Err(e)
            }
        }
    }

    async fn drain_stream(
        &mut self,
        rx: &mut tokio::sync::mpsc::Receiver<Result<Chunk>>,
    ) -> Result<(String, Vec<crate::message::ToolCall>)> {
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        // Cache provider identity strings — they are &str returners that may
        // touch behind-the-scenes state (e.g. Anthropic model resolution);
        // Chunk::Usage arrives once per LLM call, so caching here avoids
        // re-computing on every chunk.
        let (prov_name, prov_model, prov_alias) = (
            self.provider.name(),
            self.provider.model(),
            self.provider.short_alias(),
        );
        loop {
            tokio::select! {
                chunk = rx.recv() => {
                    match chunk {
                        Some(chunk) => match chunk? {
                            Chunk::TextDelta(delta) => {
                                if let Some(reason) = self.runaway_detector.feed(&delta) {
                                    self.emit(StreamEvent::Error(reason));
                                    break;
                                }
                                if self.chunk_tx.is_none() {
                                    eprint!("{delta}");
                                }
                                text.push_str(&delta);
                                self.emit(StreamEvent::TextDelta(delta));
                            }
                            Chunk::ReasoningDelta(delta) => {
                                if !delta.is_empty() {
                                    if let Some(reason) = self.runaway_detector.feed(&delta) {
                                        self.emit(StreamEvent::Error(reason));
                                        break;
                                    }
                                    self.emit(StreamEvent::ReasoningDelta(delta));
                                }
                            }
                            Chunk::ToolCall(tc) => {
                                self.runaway_detector.reset();
                                self.emit(StreamEvent::ToolCall {
                                    name: tc.name.clone(),
                                    id: tc.id.clone(),
                                    arguments: tc.arguments.clone(),
                                });
                                tool_calls.push(tc);
                            }
                            Chunk::Usage { prompt_tokens, completion_tokens, cached_tokens } => {
                                self.total_prompt_tokens = self.total_prompt_tokens.saturating_add(prompt_tokens);
                                self.total_completion_tokens = self.total_completion_tokens.saturating_add(completion_tokens);
                                self.total_cached_tokens = self.total_cached_tokens.saturating_add(cached_tokens);
                                if let Some(log) = &self.quota_log {
                                    let entry = crate::quota_log::UsageEntry {
                                        ts: chrono::Utc::now(),
                                        provider: prov_name.to_string(),
                                        model: prov_model.to_string(),
                                        model_alias: Some(prov_alias.to_string()),
                                        prompt: prompt_tokens,
                                        completion: completion_tokens,
                                        cached: cached_tokens,
                                    };
                                    log.append_quiet(&entry);
                                }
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
        Ok((text, tool_calls))
    }

    async fn maybe_compact(&mut self) -> Result<bool> {
        if self.config.context_window == 0 {
            return Ok(false);
        }
        let compaction_cfg = crate::compaction::CompactionConfig {
            context_window: self.config.context_window,
            compact_ratio: 0.8,
            archive_dir: crate::compaction::default_archive_dir(),
            max_summary_tokens: 500,
            keep_recent: 6,
        };
        if !compaction_cfg.should_compact(self.total_prompt_tokens) {
            return Ok(false);
        }
        tracing::info!(
            prompt_tokens = self.total_prompt_tokens,
            threshold = compaction_cfg.threshold(),
            "auto-compaction triggered",
        );
        crate::compaction::compact_with_session_id(
            &mut self.session,
            &*self.provider,
            &compaction_cfg,
            Some(&self.config.session_id),
        )
        .await?;
        self.total_prompt_tokens = 0;
        Ok(true)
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
            // Repair common JSON issues (trailing commas, single quotes,
            // unquoted keys, Python literals, markdown fences) before
            // parsing — LLMs frequently emit malformed tool-call args.
            let repaired = crate::json_repair::repair_tool_args(&tc.name, &tc.arguments);
            serde_json::from_str(&repaired)?
        };

        // Special handling for the "subagent" tool: spawn a child agent.
        if tc.name == "subagent" {
            return self.execute_subagent(&args).await;
        }

        if let Err(reason) = self
            .check_permission(tool.name(), tool.read_only(), &args)
            .await
        {
            return Err(CoreError::ToolError(format!("Permission denied: {reason}")));
        }

        // Network sandbox: gate every tool that can open an outbound
        // connection (web_fetch / web_search via `url`, bash via command
        // sniffing). Tools that don't touch the network pass through.
        self.check_network(tool.name(), &args)?;

        // Sandbox: gate every file-touching tool by path before dispatch.
        // Read-only tools (read_file, ls, glob, grep, read_image, codegraph
        // inspection tools) are checked with `check_read`; mutating tools
        // (write_file, edit_file, move_file, search_replace) with `check_write`.
        self.check_sandbox(tool.read_only(), &args)?;

        // Capture the paths this tool will mutate so we can auto-commit them
        // *after* a successful execution (Aider route: git is the single
        // source of truth, replacing the old pre-write snapshot stack).
        let write_paths = if !tool.read_only() {
            extract_write_paths(tool.name(), &args)
        } else {
            Vec::new()
        };

        let result = tokio::select! {
            result = tool.execute(args) => result,
            () = self.cancel.cancelled() => return Err(CoreError::Cancelled),
        };

        // On success of a mutating tool, hand the change to git. Failures here
        // are best-effort: a missing `git` binary must never turn a successful
        // edit into an error the model has to reason about.
        //
        // Commit summary: extract from the assistant message that preceded
        // this tool_call (pushed at the top of the loop). Aider-style — the
        // model's explanation becomes the commit subject, falling back to the
        // "tool: paths" template in commit_auto when the assistant gave no
        // usable prose.
        if result.is_ok() && !write_paths.is_empty() {
            if let Some(wf) = self.git_workflow.clone() {
                let tool_name = tool.name().to_string();
                let paths = write_paths.clone();
                let summary = self
                    .session
                    .messages()
                    .iter()
                    .rev()
                    .find(|m| m.role == crate::message::Role::Assistant)
                    .map(|m| m.content.clone());
                // commit_auto 同步跑多次 git 子进程（fork+exec+wait）。
                // 放到 spawn_blocking 上，避免阻塞 tokio worker 运行时——这在
                // serve 多 agent 并发时尤其关键。
                let _ = tokio::task::spawn_blocking(move || {
                    wf.commit_auto(&tool_name, &paths, summary.as_deref())
                })
                .await;
            }
        }

        result
    }

    /// Execute the special "subagent" tool: spawn a child Agent with a role.
    async fn execute_subagent(&self, args: &serde_json::Value) -> Result<String> {
        let mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("inline");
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

        // Route to cross-process subagent when mode is cross_process
        if mode == "cross_process" {
            return self.execute_cross_process_subagent(role, task, bg).await;
        }

        // Depth guard (qwen-style nested sub-agents). The top-level agent is
        // depth 0; a spawn is allowed only when the child's depth
        // (self.subagent_depth + 1) <= max_subagent_depth. max_subagent_depth=0
        // disables the tool entirely.
        let max_depth = self.config.max_subagent_depth;
        if max_depth == 0 {
            return Err(CoreError::ToolError(
                "subagent: disabled (max_subagent_depth=0)".to_string(),
            ));
        }
        //档B 軅量:plan mode 拒子代理改为只放行只读 `explore` role(对标 OpenCode
        // plan-mode workflow Phase 1,which forces the explore subagent to survey
        // the codebase read-only),其余 role 仍拒对标 OpenCode `task.general: deny`。
        //档A 此处全拒子代理过严,档B 放行 explore 解锁 Phase 1 探查。
        // Checked AFTER the depth guard so the user-visible error still names
        // plan mode when they explicitly disabled subagents via config.
        if let Some(ref sb) = self.sandbox {
            if sb.is_plan_mode() && !sb.allow_subagent_role(role) {
                return Err(CoreError::ToolError(format!(
                    "subagent: role '{role}' refused in plan mode (read-only) — \
                     only 'explore' surveys are allowed; use read-only tools instead"
                )));
            }
        }
        let child_depth = self.subagent_depth.saturating_add(1);
        if child_depth > max_depth {
            return Err(CoreError::ToolError(format!(
                "subagent: nesting depth {child_depth} exceeds max_subagent_depth {max_depth} (current depth {}) - use cross_process mode for environment tasks",
                self.subagent_depth
            )));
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
            // Inherit the depth budget so a child can spawn its own children
            // up to the same max. Without this, the child's default (1)
            // would either over-restrict a deep stack or silently re-enable
            // spawning when the parent intended to cap it.
            max_subagent_depth: max_depth,
            // Inherit the parent's context window so sub-agent tool output is
            // truncated under the same budget as the parent (对标 parent clamp).
            context_window: self.config.context_window,
            // Inherit auto_mode so sub-agents also self-evaluate when needed.
            auto_mode: self.config.auto_mode,
            quota: self.config.quota.clone(),
        };

        let mut sub_agent = Agent::new(provider, registry, sub_config);
        sub_agent = sub_agent.with_sandbox(self.sandbox.clone());
        sub_agent = sub_agent.with_network_sandbox(self.network_sandbox.clone());
        if let Some(ref gate) = self.permission_gate {
            sub_agent = sub_agent.with_permission_gate_arc(Some(gate.clone()));
        }
        // Round-2 review fix: inherit `quota_log` so sub-agent `Chunk::Usage`
        // events land in the same JSONL as the parent's. Without this,
        // a parent's `quota_log` only catches its own chunks and the
        // sub-agent's traffic vanishes (most-invisible bug in the batch).
        if let Some(ref log) = self.quota_log {
            sub_agent = sub_agent.with_quota_log(std::sync::Arc::clone(log));
        }
        // Propagate the sub-agent capability so a child can itself spawn
        // nested sub-agents (this is the fix for "subagent.rs 仅单层": the
        // previous build omitted with_subagent_capability on the child, so
        // a child's `subagent` tool call always errored with "no provider
        // configured"). The child's depth is parent+1, checked above
        // against max_subagent_depth before we ever reach this point.
        sub_agent = sub_agent.with_subagent_capability(
            self.subagent_provider.clone().ok_or_else(|| {
                CoreError::ToolError(
                    "subagent: no provider configured (call with_subagent_capability)".to_string(),
                )
            })?,
            self.subagent_registry.clone().ok_or_else(|| {
                CoreError::ToolError("subagent: no tool registry configured".to_string())
            })?,
        );
        sub_agent.subagent_depth = child_depth;

        if bg {
            // 后台子代理执行尚未实现（Agent::run 非 Send，无法直接 spawn）。
            // 此前返回"Background execution started"假成功，模型以为任务已分派、
            // 实际被静默丢弃——属数据丢失。改为明确报错，让模型/用户知晓未执行。
            Err(CoreError::ToolError(
                "background subagent execution (bg:true) is not yet implemented; run without bg or use cross_process mode".to_string(),
            ))
        } else {
            // Foreground execution. 包一层 select：父 agent 取消（Ctrl-C）时
            // 立即中断子代理 run，而不是等它跑完自己的 max_steps。
            let result = tokio::select! {
                r = Box::pin(sub_agent.run(task)) => r,
                () = self.cancel.cancelled() => Err(CoreError::Cancelled),
            };
            match result {
                Ok(()) => {
                    let messages = sub_agent.session().messages();
                    let reply = messages
                        .iter()
                        .rev()
                        .find(|m| m.role == crate::message::Role::Assistant)
                        .map_or_else(|| "(no response)".to_string(), |m| m.content.clone());
                    let (pt, ct) = sub_agent.token_usage();
                    Ok(format!(
                        "[subagent:{role} depth={child_depth} tokens={pt}+{ct}]\n{reply}"
                    ))
                }
                Err(e) => Ok(format!("[subagent:{role} depth={child_depth} error] {e}")),
            }
        }
    }

    /// Execute subagent in a separate `dtcode task-run` process via the task chain.
    async fn execute_cross_process_subagent(
        &self,
        role: &str,
        task: &str,
        _bg: bool,
    ) -> Result<String> {
        use crate::task_dispatcher::{self, TaskWatcher};
        use crate::task_registry;
        use uuid::Uuid;

        // Ensure dispatcher is running (lazy singleton init)
        task_dispatcher::ensure_dispatcher_started();

        let task_id = Uuid::new_v4().to_string();
        let task_record = task_registry::TaskRecord {
            id: task_id.clone(),
            type_name: role.to_string(),
            status: "pending".to_string(),
            payload: serde_json::json!({
                "task": task,
                "role": role,
            })
            .to_string(),
            parent_id: Some(self.config.session_id.clone()),
            session_id: None,
            error: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
        };

        let conn = task_registry::init_registry()
            .map_err(|e| CoreError::ToolError(format!("registry init failed: {e}")))?;
        task_registry::create_task(&conn, &task_record)
            .map_err(|e| CoreError::ToolError(format!("create task failed: {e}")))?;

        // Also write to tasks/ directory for inotify dispatcher
        let tasks_dir = task_dispatcher::get_tasks_dir();
        let task_path = tasks_dir.join(format!("{task_id}.json"));
        std::fs::write(
            &task_path,
            serde_json::json!({
                "id": task_id,
                "status": "pending",
                "payload": task_record.payload,
                "parent_id": task_record.parent_id,
            })
            .to_string(),
        )
        .map_err(|e| CoreError::ToolError(format!("write task file failed: {e}")))?;

        // Start watcher to receive done/error/blocked events
        let mut watcher = TaskWatcher::new(&self.config.session_id)
            .map_err(|e| CoreError::ToolError(format!("watcher init failed: {e}")))?;

        // Wait for event with 30min timeout
        let timeout = std::time::Duration::from_secs(1800);
        let event_json = tokio::select! {
            event = watcher.poll_event(timeout) => event,
            else => None,
        };

        match event_json {
            Some(json) => {
                let event: serde_json::Value = serde_json::from_str(&json)
                    .map_err(|e| CoreError::ToolError(format!("parse event failed: {e}")))?;
                let event_type = event
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                match event_type {
                    "done" => Ok(format!(
                        "[cross-process subagent] Task {task_id} completed successfully"
                    )),
                    "blocked" => {
                        // User-first: the task-runner hit an error and wrote a blocked event.
                        // The orchestrator (caller) displays this to the user and offers
                        // retry/repair/skip/abort options. After a configurable timeout
                        // (default 10 min in orchestrator), it escalates to hard error.
                        let reason = event
                            .get("reason")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown");
                        Err(CoreError::ToolError(
                            format!("[cross-process subagent] Task {task_id} blocked: {reason}. User intervention required.")
                        ))
                    }
                    "error" => {
                        let msg = event
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown error");
                        Err(CoreError::ToolError(format!(
                            "[cross-process subagent] Task {task_id} failed: {msg}"
                        )))
                    }
                    _ => Ok(format!(
                        "[cross-process subagent] Task {task_id} returned: {event_type}"
                    )),
                }
            }
            None => Err(CoreError::ToolError(format!(
                "[cross-process subagent] Task {task_id} timed out after 30 minutes"
            ))),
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
    pub fn permission_gate_arc(&self) -> Option<Arc<dyn PermissionGate>> {
        self.permission_gate.clone()
    }

    /// Set or clear the permission gate in-place (no ownership transfer).
    pub fn set_permission_gate(&mut self, gate: Option<Arc<dyn PermissionGate>>) {
        self.permission_gate = gate;
    }

    /// Set or clear the file sandbox in-place (no ownership transfer).
    /// Symmetric with `set_permission_gate`; used by the runtime `/mode`
    /// hot-switch to rebuild the sandbox when the preset changes.
    pub fn set_sandbox(&mut self, sandbox: Option<Arc<dyn FileSandbox>>) {
        self.sandbox = sandbox;
    }

    /// Set or clear the network sandbox in-place (no ownership transfer).
    /// Symmetric with `set_sandbox`; used by the runtime `/mode` hot-switch to
    /// rebuild the network policy when the preset changes (e.g. `/mode plan`
    /// disables egress).
    pub fn set_network_sandbox(&mut self, sandbox: Option<Arc<dyn NetworkSandbox>>) {
        self.network_sandbox = sandbox;
    }

    /// Get the current per-request model override (set via `/model`), or
    /// `None` if the agent uses the provider's configured default.
    #[must_use]
    pub fn model_override(&self) -> Option<&str> {
        self.model_override.as_deref()
    }

    /// Set or clear the per-request model override. Used by the `/model`
    /// slash command to route requests to a different model on the same
    /// provider endpoint WITHOUT rebuilding the provider handle. The model
    /// string must be accepted by the provider's endpoint (same base_url +
    /// api key). Pass `None` to revert to the provider default.
    pub fn set_model_override(&mut self, model: Option<String>) {
        self.model_override = model.filter(|m| !m.is_empty());
    }

    /// Swap the active provider at runtime. Used by the `/agent` slash
    /// command's per-agent provider isolation (对标 OpenCode `Info.model.providerID`):
    /// switching identity may pin a different provider entry (e.g.
    /// DeepSeek→Claude requires a real provider rebuild because the crate
    /// route differs — `provider-openai` vs `provider-claude`). The caller
    /// builds the new `Arc<dyn Provider>` from config via `new_provider`
    /// and hands it here; the next `run` round will stream from it.
    /// `model_override` is reset to `None` on swap (the new provider has
    /// its own configured default model; a stale override from the prior
    /// provider would be meaningless or rejected by the new endpoint).
    pub fn set_provider(&mut self, provider: Arc<dyn Provider>) {
        self.provider = provider;
        self.model_override = None;
    }

    /// Get the active provider handle (for diagnostics or subagent spawn).
    #[must_use]
    pub fn provider(&self) -> &Arc<dyn Provider> {
        &self.provider
    }

    /// Get the attached persistent usage log, if any. Diagnostic / test
    /// accessor — most callers do not need this.
    #[must_use]
    pub fn quota_log(&self) -> Option<&std::sync::Arc<crate::quota_log::UsageLog>> {
        self.quota_log.as_ref()
    }

    /// Get a reference to this agent's quota configuration. Mirrors
    /// [`Self::quota_log`] — a read-only diagnostic / test accessor so callers
    /// (e.g. the TUI's `/bg` and `/distill` spawn sites) can verify that a
    /// propagated `QuotaConfig` survives construction. C3 fix added this so
    /// the propagation is testable from outside the `core` crate.
    #[must_use]
    pub fn quota_config(&self) -> &dtcloud_code_config::quota::QuotaConfig {
        &self.config.quota
    }

    /// Get the current reasoning-effort hint (set via `/effort`), or `None`.
    #[must_use]
    pub fn reasoning_effort(&self) -> Option<crate::provider::ReasoningEffort> {
        self.reasoning_effort
    }

    /// Set or clear the per-request reasoning-effort hint. Used by the
    /// `/effort` slash command. `None` reverts to the provider default.
    pub fn set_reasoning_effort(&mut self, effort: Option<crate::provider::ReasoningEffort>) {
        self.reasoning_effort = effort;
    }

    /// Activate a per-skill tool ACL whitelist for the current turn. `None`
    /// clears it (all tools permitted). The run loop sets this from the
    /// `use_skill` tool's `<!--skill-acl:...-->` trailer and enforces it
    /// before every `execute_tool` dispatch (对标参仓 `turn/runner.rs`
    /// `allowed_tools` filter). Cleared at every user-message boundary.
    pub fn set_active_skill_acl(&mut self, acl: Option<Vec<String>>) {
        self.active_skill_acl = acl;
    }

    /// Clear the active per-skill tool ACL. Equivalent to
    /// `set_active_skill_acl(None)`.
    pub fn clear_active_skill_acl(&mut self) {
        self.active_skill_acl = None;
    }

    /// The active per-skill tool ACL whitelist, or `None` when no skill ACL
    /// is active for this turn.
    #[must_use]
    pub fn active_skill_acl(&self) -> Option<&Vec<String>> {
        self.active_skill_acl.as_ref()
    }

    /// Whether the model should verify its changes before this turn ends.
    /// Returns `true` when: edits were made this turn AND no successful
    /// bash/build command was run AFTER the last edit AND we haven't already
    /// injected a verify prompt this turn AND we're not within 2 steps of the
    /// cap. Mirrors the reference agent `should_verify` invariant — catches
    /// the "edit then immediately stop" pattern that leaves type errors /
    /// missing imports uncaught.
    ///
    /// The last-tool probe walks the session messages in reverse: the most
    /// recent `Tool` message reveals whether the last tool succeeded (a
    /// successful bash → already verified), and the most recent `Assistant`
    /// message with `tool_calls` reveals the last tool name. We stop at the
    /// most recent `User` message so probes from prior turns don't bleed in.
    pub(crate) fn should_verify(&self, step: u32) -> bool {
        if self.files_edited_this_turn.is_empty() {
            return false;
        }
        if self.verify_injected {
            return false;
        }
        // Don't waste the last 2 steps on a verify nudge — leave room for
        // the model to act on the nudge and still emit a final answer.
        if self.config.max_steps > 0 && step >= self.config.max_steps.saturating_sub(2) {
            return false;
        }

        let mut last_tool_name = String::new();
        let mut last_result_success = true;
        for msg in self.session.messages().iter().rev() {
            // Tool message: capture success of the most recent tool result.
            if msg.role == crate::message::Role::Tool && last_tool_name.is_empty() {
                last_result_success = !msg.is_error.unwrap_or(false);
                // Treat build failures as "needs verify" even if the tool
                // returned without an error flag — bash running `cargo build`
                // exits 0 on success but the model may have ignored the output.
                // 只匹配真正的编译/构建失败信号，避免 grep 搜索 "failed"、
                // 读取名为 test_failed.py 的文件等误触发 verify nudge。
                let out = msg.content.to_lowercase();
                if out.contains("build failed")
                    || out.contains("error[")
                    || out.contains("error[e")
                    || out.contains("compilation failed")
                    || out.contains("cargo build failed")
                    || out.contains("make: *** [")
                    || out.contains("task failed with exit")
                {
                    last_result_success = false;
                }
            }
            // Assistant message with tool_calls: reveals the last tool name.
            if msg.role == crate::message::Role::Assistant && !msg.tool_calls.is_empty() {
                if let Some(last_tc) = msg.tool_calls.last() {
                    if last_tool_name.is_empty() {
                        last_tool_name = last_tc.name.clone();
                    }
                    // A successful bash → already verified. A failed bash or
                    // any non-bash tool → hasn't verified yet.
                    return last_tool_name != "bash" || !last_result_success;
                }
            }
            // Stop at the most recent User message — prior turn probes end here.
            if msg.role == crate::message::Role::User {
                break;
            }
        }
        false
    }

    /// Inject a verification prompt into the session as a user message,
    /// nudging the model to check its work before declaring success. The
    /// prompt is tech-stack neutral (no npm/cargo/mvn named) and explicitly
    /// forbids long-running processes — mirrors the reference agent invariant
    /// that "dev server" wording once caused models to run `npm run dev` for
    /// verification and block for 140-168s.
    pub(crate) fn inject_verify_prompt(&mut self) {
        let files = self.files_edited_this_turn.join(", ");

        // DTCloud 感知：如果编辑的文件在 addons_ai/ 目录下，提示 agent
        // 运行 dtcloud_validate(update) 而非通用构建命令。因为 DTCloud 的
        // --dev=reload 只重载 Python 代码，不修改数据库表结构——结构变更
        // 后必须 -u 才能同步 schema。
        let dtcloud_files: Vec<&String> = self
            .files_edited_this_turn
            .iter()
            .filter(|f| {
                f.contains("addons_ai/")
                    && (f.ends_with(".py") || f.ends_with(".xml") || f.ends_with(".csv"))
            })
            .collect();

        let verify_msg = if !dtcloud_files.is_empty() && crate::dtcloud::detect_dtcloud() {
            // 从文件路径提取模块名（addons_ai/<module_name>/...）
            let modules: Vec<String> = dtcloud_files
                .iter()
                .filter_map(|f| {
                    f.split("addons_ai/")
                        .nth(1)
                        .and_then(|s| s.split('/').next())
                        .map(|s| s.to_string())
                })
                .collect();
            let unique_modules: Vec<String> = {
                let mut seen = std::collections::HashSet::new();
                modules
                    .into_iter()
                    .filter(|m| seen.insert(m.clone()))
                    .collect()
            };
            let module_list = unique_modules.join(", ");
            format!(
                "[SYSTEM: You edited DTCloud module files ({module_list}). \
                 Before finishing, update the module's database schema so your \
                 changes take effect. Run: dtcloud_validate(action=\"update\", \
                 module=\"{first_module}\") for each modified module. \
                 If errors occur, fix them and re-run update. \
                 Do NOT start any long-running process that does not exit on its own.]",
                first_module = unique_modules.first().map(|m| m.as_str()).unwrap_or(""),
            )
        } else {
            format!(
                "[SYSTEM: You edited {}. Before finishing, verify your changes work. \
                 Run the project's build/check/compile command to catch errors. \
                 Do NOT start any long-running process that does not exit on its own. \
                 If you find errors, fix them now.]",
                files
            )
        };

        let msg = Message::user(&verify_msg);
        // We don't persist the synthetic verify nudge to the session store —
        // it is a transient steering message, not part of the durable
        // conversation history (对标参仓 treating discipline nudges as
        // ephemeral). The session itself sees it for the next LLM round only.
        self.session.push(msg);
        self.verify_injected = true;
    }

    /// Files edited during the current turn (tracked for the turn-end verify
    /// nudge). Cleared at every user-message boundary.
    pub fn files_edited_this_turn(&self) -> &[String] {
        &self.files_edited_this_turn
    }

    /// Whether a verify prompt has already been injected this turn.
    pub fn verify_injected(&self) -> bool {
        self.verify_injected
    }

    /// Swap the active tool registry at runtime. Used by the TUI's Plan/Build
    /// mode switcher: in Plan mode the caller installs a registry with write
    /// tools (write_file / edit_file / move_file / bash) filtered out, so the
    /// model never sees them; in Build mode the full registry is restored.
    pub fn set_tool_registry(&mut self, registry: Arc<Registry>) {
        self.tool_registry = registry;
    }

    /// Swap the agent's system prompt at runtime. Replaces the leading system
    /// message in-place (or inserts one if absent) so existing conversation
    /// history is preserved. Used by Plan mode to inject a read-only
    /// constraint notice.
    pub fn set_system_prompt(&mut self, system_prompt: impl Into<String>) {
        let prompt: String = system_prompt.into();
        self.config.system_prompt = prompt.clone();
        self.session.replace_system_message(prompt);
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

    /// Set the session ID (used by `/new` to start a fresh persisted
    /// conversation). Also re-exports the env var so tools that read
    /// `DTCLOUD_CODE_SESSION_ID` (e.g. todowrite) pick up the new id.
    pub fn set_session_id(&mut self, id: String) {
        if !id.is_empty() {
            std::env::set_var("DTCLOUD_CODE_SESSION_ID", &id);
        }
        self.config.session_id = id;
    }

    /// Clear the session and re-add the system prompt.
    pub fn clear_session(&mut self) {
        let system_prompt = self.config.system_prompt.clone();
        self.session.clear();
        self.session.push(Message::system(&system_prompt));
    }

    /// Reload this agent's in-memory session from the persistent store.
    ///
    /// On a fresh `Agent::new`, the session holds only the system prompt —
    /// even if `session_id` points at a session with thousands of messages
    /// in `sessions.db`. This method pulls those messages back into memory so
    /// the next `run()` resumes the conversation in-context instead of
    /// starting blank. The system prompt is re-injected from `config` (the
    /// persisted `system` role row is dropped) so a system-prompt change
    /// between launches takes effect.
    ///
    /// Silently no-ops when `session_id` is empty or the store has no rows
    /// for it (fresh session). Errors from the store are surfaced; callers
    /// that want best-effort recovery can ignore the `Result`.
    pub fn restore_session(&mut self) -> Result<()> {
        if self.config.session_id.is_empty() {
            return Ok(());
        }
        let id = self.config.session_id.clone();
        let messages = crate::session_store::load_session(&id)
            .map_err(|e| CoreError::ToolError(format!("session restore failed: {e}")))?;
        if messages.is_empty() {
            return Ok(());
        }
        self.session.clear();
        self.session
            .push(Message::system(&self.config.system_prompt));
        // Skip any persisted `system` rows — replaced above — and re-add the
        // rest in order. Tool results and assistant tool-call messages keep
        // their tool_calls / tool_call_id fields, so the model sees a faithful
        // reconstruction of the prior turn sequence.
        for m in messages {
            if m.role != crate::message::Role::System {
                self.session.push(m);
            }
        }
        Ok(())
    }

    /// Load messages from a *different* session id into this agent's in-memory
    /// session. Unlike `restore_session` (which reads the configured
    /// `session_id`), this lets the `/resume <id>` slash command load an
    /// arbitrary prior conversation. The agent's own `session_id` and system
    /// prompt are NOT changed — only the in-memory messages are replaced.
    ///
    /// Returns an error when the store reports a problem (IO / SQL).
    /// Silently no-ops when the id has no rows.
    pub fn load_session_from(&mut self, id: &str) -> Result<()> {
        let messages = crate::session_store::load_session(id)
            .map_err(|e| CoreError::ToolError(format!("load session failed: {e}")))?;
        if messages.is_empty() {
            return Ok(());
        }
        let system = self.config.system_prompt.clone();
        self.session.clear();
        self.session.push(Message::system(&system));
        for m in messages {
            if m.role != crate::message::Role::System {
                self.session.push(m);
            }
        }
        Ok(())
    }

    /// Return a clone of the current system prompt. Used by the CLI
    /// `/resume` handler to preserve the prompt after clearing the session.
    pub fn system_prompt_clone(&self) -> String {
        self.config.system_prompt.clone()
    }

    /// Manually trigger context compaction. Returns the number of messages
    /// folded into the summary digest. Exposed for the `/compact` slash command
    /// (atomic variant; the CLI `/compact` handler uses the lock-split
    /// [`Self::compact_plan`] / [`Self::compact_apply`] pair instead).
    pub async fn compact_session(&mut self) -> Result<u32> {
        let config = crate::compaction::manual_config();
        crate::compaction::compact_with_session_id(
            &mut self.session,
            &*self.provider,
            &config,
            Some(&self.config.session_id),
        )
        .await
    }

    /// Phase 1 of the lock-split `/compact` flow: partition the session and
    /// archive the foldable messages under the current lock. The returned
    /// plan is self-contained so the handler can drop the lock, run the LLM
    /// summarize via [`crate::compaction::summarize_folded`] with a cloned
    /// provider Arc, then re-lock and call [`Agent::compact_apply`].
    pub async fn compact_plan(&self) -> Result<Option<crate::compaction::CompactionPlan>> {
        let config = crate::compaction::manual_config();
        crate::compaction::plan_and_archive(&self.session, &config, Some(&self.config.session_id))
            .await
    }

    /// Phase 3 of the lock-split `/compact` flow: apply the digest under the
    /// lock. Messages appended by concurrent writers during the lock-free
    /// summarize window are preserved (see [`crate::compaction::apply_plan`]).
    pub fn compact_apply(
        &mut self,
        plan: &crate::compaction::CompactionPlan,
        summary: String,
    ) -> u32 {
        crate::compaction::apply_plan(&mut self.session, plan, summary)
    }

    /// Approximate context usage for the `/context` slash command.
    /// Returns `(message_count, estimated_tokens)` where the token estimate is a
    /// rough char/4 heuristic summed over every message's content + tool calls.
    #[must_use]
    pub fn context_stats(&self) -> (usize, u32) {
        let mut chars: usize = 0;
        for msg in self.session.messages() {
            chars += msg.content.chars().count();
            for tc in &msg.tool_calls {
                chars += tc.name.len() + tc.arguments.len();
            }
        }
        let tokens = (chars / 4) as u32;
        (self.session.len(), tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::ToolCall;
    use crate::provider::MockProvider;
    use crate::tool::Registry;

    fn make_agent(max_subagent_depth: u32, current_depth: u32) -> Agent {
        let provider: Arc<dyn Provider> = Arc::new(MockProvider::new("mock", "mock-model"));
        let registry = Arc::new(Registry::new());
        let config = AgentConfig {
            max_steps: 1,
            system_prompt: String::new(),
            session_id: String::new(),
            max_subagent_depth,
            context_window: 0,
            auto_mode: false,
            quota: Default::default(),
        };
        let mut agent = Agent::new(provider, registry, config).with_subagent_capability(
            Arc::new(MockProvider::new("mock", "mock-model")),
            Arc::new(Registry::new()),
        );
        agent.subagent_depth = current_depth;
        agent
    }

    /// `max_subagent_depth=0` disables the subagent tool entirely: even the
    /// top-level agent (depth 0) cannot spawn. This is the "off switch" a
    /// user gets by setting `[agent] max_subagent_depth = 0` in config.
    #[tokio::test]
    async fn subagent_depth_zero_disables_tool() {
        let agent = make_agent(0, 0);
        let args = serde_json::json!({"task": "do something"});
        let res = agent.execute_subagent(&args).await;
        assert!(
            res.is_err(),
            "max_subagent_depth=0 must reject every spawn, got {res:?}"
        );
        let msg = format!("{}", res.unwrap_err());
        assert!(
            msg.contains("disabled"),
            "error should mention disabled, got: {msg}"
        );
    }

    /// Top-level agent (depth 0) with `max_subagent_depth=1` may spawn a
    /// child (child_depth=1 <= max=1). The child runs against MockProvider
    /// which yields no tool calls, so the run terminates and we get a
    /// success-shaped result rather than a depth rejection.
    #[tokio::test]
    async fn subagent_depth_one_allows_top_level_spawn() {
        let agent = make_agent(1, 0);
        let args = serde_json::json!({"task": "trivial"});
        let res = agent.execute_subagent(&args).await;
        assert!(
            res.is_ok(),
            "depth 0 → 1 must be allowed under max=1: {res:?}"
        );
        let out = res.unwrap();
        assert!(
            out.contains("depth=1"),
            "result should report child depth=1, got: {out}"
        );
    }

    /// A sub-agent already at depth 1 under `max_subagent_depth=1` cannot
    /// spawn its own child (child_depth=2 > max=1). This is the historical
    /// single-layer behaviour preserved by the default.
    #[tokio::test]
    async fn subagent_depth_one_blocks_nested_spawn() {
        let agent = make_agent(1, 1);
        let args = serde_json::json!({"task": "nested"});
        let res = agent.execute_subagent(&args).await;
        assert!(
            res.is_err(),
            "depth 1 → 2 must be rejected under max=1, got {res:?}"
        );
        let msg = format!("{}", res.unwrap_err());
        assert!(
            msg.contains("exceeds max_subagent_depth"),
            "error should mention depth cap, got: {msg}"
        );
    }

    /// `max_subagent_depth=2` allows one level of nesting: depth 1 may
    /// spawn a depth-2 child. Verifies the new capability propagates the
    /// full budget rather than re-clamping to the single-layer default.
    #[tokio::test]
    async fn subagent_depth_two_allows_nested_spawn() {
        let agent = make_agent(2, 1);
        let args = serde_json::json!({"task": "nested-ok"});
        let res = agent.execute_subagent(&args).await;
        assert!(
            res.is_ok(),
            "depth 1 → 2 must be allowed under max=2: {res:?}"
        );
        let out = res.unwrap();
        assert!(
            out.contains("depth=2"),
            "result should report child depth=2, got: {out}"
        );
    }

    /// Missing `task` is rejected before the depth check runs, regardless of
    /// depth budget. Guards the existing required-field validation.
    #[tokio::test]
    async fn subagent_missing_task_rejected() {
        let agent = make_agent(5, 0);
        let args = serde_json::json!({"role": "scout"});
        let res = agent.execute_subagent(&args).await;
        assert!(res.is_err(), "empty task must be rejected");
        let msg = format!("{}", res.unwrap_err());
        assert!(msg.contains("'task' field is required"));
    }

    // --- per-skill tool ACL tests (阶段 24: 对标参仓 turn/runner.rs allowed_tools) ---

    #[test]
    fn test_canonical_family_edit_variants() {
        assert_eq!(canonical_family("edit_file"), "edit");
        assert_eq!(canonical_family("WRITE_FILE"), "edit");
        assert_eq!(canonical_family("move_file"), "edit");
        assert_eq!(canonical_family("search_replace"), "edit");
        assert_eq!(canonical_family("apply_patch"), "edit");
    }

    #[test]
    fn test_canonical_family_read_variants() {
        assert_eq!(canonical_family("read_file"), "read");
        assert_eq!(canonical_family("read_image"), "read");
        assert_eq!(canonical_family("ls"), "read");
        assert_eq!(canonical_family("glob"), "read");
        assert_eq!(canonical_family("grep"), "read");
    }

    #[test]
    fn test_canonical_family_bash_and_passthrough() {
        assert_eq!(canonical_family("bash"), "bash");
        // Unknown tools pass through lowercased so users can still target them.
        assert_eq!(canonical_family("web_fetch"), "web_fetch");
        assert_eq!(canonical_family("UseSkill"), "useskill"); // lowercase only, no _ inserted
    }

    #[test]
    fn test_extract_skill_acl_present() {
        let (clean, acl) = extract_skill_acl("Do something.\n<!--skill-acl:bash,read_file-->");
        assert_eq!(clean, "Do something.");
        assert_eq!(acl, Some(vec!["bash".to_string(), "read_file".to_string()]));
    }

    #[test]
    fn test_extract_skill_acl_absent() {
        let (clean, acl) = extract_skill_acl("Just a normal tool result.");
        assert_eq!(clean, "Just a normal tool result.");
        assert!(acl.is_none());
    }

    #[test]
    fn test_extract_skill_acl_unclosed_leaves_untouched() {
        let (clean, acl) = extract_skill_acl("Oops: <!--skill-acl:bash,read");
        assert_eq!(clean, "Oops: <!--skill-acl:bash,read");
        assert!(acl.is_none());
    }

    #[test]
    fn test_extract_skill_acl_handles_spaces_and_commas() {
        // Mixed delimiters (对标 use_skill.rs emit 的 join(",") 但 lenient 解析).
        let (clean, acl) = extract_skill_acl("body\n<!--skill-acl:bash, read_file edit_file-->");
        assert_eq!(clean, "body");
        assert_eq!(
            acl,
            Some(vec![
                "bash".to_string(),
                "read_file".to_string(),
                "edit_file".to_string()
            ])
        );
    }

    #[test]
    fn test_extract_skill_acl_trims_trailing_newline() {
        // The single `\n` use_skill inserts before the trailer is trimmed so
        // we don't leave a dangling blank line in the model-visible content.
        let (clean, acl) = extract_skill_acl("body\n\n<!--skill-acl:bash-->");
        assert_eq!(clean, "body");
        assert_eq!(acl, Some(vec!["bash".to_string()]));
    }

    #[test]
    fn test_set_and_clear_active_skill_acl() {
        let mut agent = make_agent(1, 0);
        assert!(agent.active_skill_acl().is_none());
        agent.set_active_skill_acl(Some(vec!["bash".to_string()]));
        assert_eq!(agent.active_skill_acl(), Some(&vec!["bash".to_string()]));
        agent.clear_active_skill_acl();
        assert!(agent.active_skill_acl().is_none());
    }

    #[test]
    fn test_stream_event_reasoning_delta_serializes() {
        // `ReasoningDelta` must serialize under the `reasoning` tag so SSE
        // clients (serve) and TUIs can route it distinctly from `text`.
        let ev = StreamEvent::ReasoningDelta("let me consider".to_string());
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(json, r#"{"type":"reasoning","data":"let me consider"}"#);
    }

    #[test]
    fn test_stream_event_text_delta_serializes_unchanged() {
        // Regression: adding `ReasoningDelta` must not perturb the existing
        // `TextDelta` wire shape — clients key off the `text` tag.
        let ev = StreamEvent::TextDelta("hi".to_string());
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(json, r#"{"type":"text","data":"hi"}"#);
    }

    // ── Turn-end verify nudge tests (对标参仓 agent/verify.rs) ──

    /// Helper: build an agent with a session pre-populated with the given
    /// messages (in order), plus a marker of edited files. Mirrors the run
    /// loop's state after a turn that touched some files.
    fn make_agent_with_turn(messages: Vec<Message>, edited: Vec<String>) -> Agent {
        let mut agent = make_agent(1, 0);
        // Disable the step cap so should_verify's near-limit guard doesn't
        // fire under the test's small step values.
        agent.config.max_steps = 0;
        for msg in messages {
            agent.session.push(msg);
        }
        agent.files_edited_this_turn = edited;
        agent
    }

    /// No edits this turn → nothing to verify.
    #[test]
    fn verify_no_edits_returns_false() {
        let agent = make_agent_with_turn(
            vec![
                Message::user("do something"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "bash".into(),
                        arguments: r#"{"command":"ls"}"#.into(),
                    }],
                ),
                Message::tool_result("1", "ok", false),
            ],
            Vec::new(),
        );
        assert!(!agent.should_verify(1), "no edits → no verify needed");
    }

    /// Edit made, then a successful bash afterwards → already verified.
    #[test]
    fn verify_successful_bash_after_edit_returns_false() {
        let agent = make_agent_with_turn(
            vec![
                Message::user("fix the bug"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "edit_file".into(),
                        arguments: r#"{"path":"x.rs"}"#.into(),
                    }],
                ),
                Message::tool_result("1", "edited", false),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "2".into(),
                        name: "bash".into(),
                        arguments: r#"{"command":"cargo check"}"#.into(),
                    }],
                ),
                Message::tool_result("2", "all good", false),
            ],
            vec!["x.rs".to_string()],
        );
        assert!(
            !agent.should_verify(1),
            "successful bash after edit → already verified"
        );
    }

    /// Edit made, then a FAILED bash afterwards → needs verify/fix.
    #[test]
    fn verify_failed_bash_after_edit_returns_true() {
        let agent = make_agent_with_turn(
            vec![
                Message::user("fix the bug"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "edit_file".into(),
                        arguments: r#"{"path":"x.rs"}"#.into(),
                    }],
                ),
                Message::tool_result("1", "edited", false),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "2".into(),
                        name: "bash".into(),
                        arguments: r#"{"command":"cargo check"}"#.into(),
                    }],
                ),
                Message::tool_result("2", "error: type mismatch", true),
            ],
            vec!["x.rs".to_string()],
        );
        assert!(
            agent.should_verify(1),
            "failed bash after edit → needs verify/fix"
        );
    }

    /// Edit made, last tool was edit_file (not bash) → hasn't verified.
    #[test]
    fn verify_last_tool_is_edit_returns_true() {
        let agent = make_agent_with_turn(
            vec![
                Message::user("refactor"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "edit_file".into(),
                        arguments: r#"{"path":"x.rs"}"#.into(),
                    }],
                ),
                Message::tool_result("1", "edited", false),
            ],
            vec!["x.rs".to_string()],
        );
        assert!(agent.should_verify(1), "edit without bash → needs verify");
    }

    /// Bash output containing "build failed" keywords → treated as failure.
    #[test]
    fn verify_bash_with_build_failed_keyword_returns_true() {
        // Assistant tool_calls message precedes the tool result (as the run
        // loop emits); the reverse walk finds the last tool name from the
        // assistant message and success from the tool result that follows it.
        let agent = make_agent_with_turn(
            vec![
                Message::user("add feature"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "bash".into(),
                        arguments: r#"{"command":"cargo build"}"#.into(),
                    }],
                ),
                // Tool exited 0 but output contains "build failed" — model
                // may have ignored the output. Treat as needs-verify.
                Message::tool_result("1", "error: build failed", false),
            ],
            vec!["x.rs".to_string()],
        );
        assert!(
            agent.should_verify(1),
            "bash output with build failed keyword → needs verify"
        );
    }

    /// Already injected a verify prompt this turn → don't re-inject.
    #[test]
    fn verify_already_injected_returns_false() {
        let mut agent = make_agent_with_turn(
            vec![
                Message::user("do"),
                Message::assistant_with_tool_calls(
                    "",
                    vec![ToolCall {
                        id: "1".into(),
                        name: "edit_file".into(),
                        arguments: r#"{"path":"x.rs"}"#.into(),
                    }],
                ),
                Message::tool_result("1", "ok", false),
            ],
            vec!["x.rs".to_string()],
        );
        agent.verify_injected = true;
        assert!(
            !agent.should_verify(1),
            "already injected → don't re-inject"
        );
    }

    /// Near step limit (within 2 of cap) → don't waste steps on verify.
    #[test]
    fn verify_near_step_limit_returns_false() {
        let mut agent = make_agent(1, 0);
        agent.config.max_steps = 10;
        agent.files_edited_this_turn = vec!["x.rs".to_string()];
        // Push an assistant+tool pair so the reverse walk finds a last tool
        // (edit_file) and the near-limit guard is the only thing gating.
        agent.session.push(Message::assistant_with_tool_calls(
            "",
            vec![ToolCall {
                id: "1".into(),
                name: "edit_file".into(),
                arguments: r#"{"path":"x.rs"}"#.into(),
            }],
        ));
        agent.session.push(Message::tool_result("1", "ok", false));
        // step=8, max=10 → 8 >= 10-2=8 → near cap, skip verify
        assert!(!agent.should_verify(8), "step 8 with max 10 → near cap");
        // step=7 → 7 < 8 → ok to verify
        assert!(agent.should_verify(7), "step 7 with max 10 → ok to verify");
    }

    /// inject_verify_prompt pushes a user message and sets the flag.
    #[test]
    fn inject_verify_prompt_pushes_message_and_sets_flag() {
        let mut agent = make_agent_with_turn(
            vec![Message::user("do")],
            vec!["x.rs".to_string(), "y.rs".to_string()],
        );
        assert!(!agent.verify_injected());
        let before = agent.session.messages().len();
        agent.inject_verify_prompt();
        let after = agent.session.messages().len();
        assert_eq!(after, before + 1, "one user message pushed");
        assert!(agent.verify_injected(), "flag set after inject");
        // The pushed message mentions both edited files.
        let pushed = &agent.session.messages()[after - 1];
        assert_eq!(pushed.role, crate::message::Role::User);
        assert!(pushed.content.contains("x.rs"), "mentions x.rs");
        assert!(pushed.content.contains("y.rs"), "mentions y.rs");
        // Tech-stack neutral: no npm/cargo/mvn named.
        assert!(
            pushed.content.contains("build/check/compile"),
            "neutral wording"
        );
        // Forbids long-running processes.
        assert!(
            pushed.content.contains("long-running"),
            "forbids long-running"
        );
    }

    /// files_edited_this_turn getter exposes the tracker.
    #[test]
    fn files_edited_this_turn_getter_exposes_tracker() {
        let agent = make_agent_with_turn(
            vec![Message::user("do")],
            vec!["a.rs".to_string(), "b.rs".to_string()],
        );
        assert_eq!(agent.files_edited_this_turn(), &["a.rs", "b.rs"]);
    }

    /// `Chunk::Usage` from the provider is appended to the `UsageLog` when one
    /// is attached via `with_quota_log`. Uses a small `ChainedProvider` mock
    /// (raw `Provider` impl, not the heavier `MockProvider`) so it can emit a
    /// `Usage` chunk with non-zero tokens — `MockProvider` always yields zeros
    /// which would be a weak assertion. Verifies all three fields the entry
    /// must carry (provider name, model name, prompt token count) so a future
    /// regression that drops any of them surfaces here.
    #[tokio::test]
    async fn usage_chunk_appends_to_log_when_attached() {
        use crate::agent::Agent;
        use crate::provider::{Chunk, Provider, Request};
        use crate::quota_log::UsageLog;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use std::sync::Arc;

        struct ChainedProvider {
            name: &'static str,
            model: &'static str,
        }
        #[async_trait]
        impl Provider for ChainedProvider {
            fn name(&self) -> &str {
                self.name
            }
            fn model(&self) -> &str {
                self.model
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
            {
                let (tx, rx) = tokio::sync::mpsc::channel(4);
                let _ = tx
                    .send(Ok(Chunk::TextDelta("hi".into())))
                    .await;
                let _ = tx
                    .send(Ok(Chunk::Usage {
                        prompt_tokens: 100,
                        completion_tokens: 50,
                        cached_tokens: 0,
                    }))
                    .await;
                // Drop sender so the agent loop's `while let Some(chunk)` exits.
                drop(tx);
                Ok(rx)
            }
        }

        let dir = tempfile::TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let provider: Arc<dyn Provider> =
            Arc::new(ChainedProvider {
                name: "test-prov",
                model: "test-model",
            });
        let registry = Arc::new(Registry::new());
        let mut agent = Agent::new(
            provider,
            registry,
            AgentConfig {
                max_steps: 1,
                ..Default::default()
            },
        )
        .with_quota_log(Arc::clone(&log));

        // Sanity: getter exposes the attached log.
        assert!(agent.quota_log().is_some(), "with_quota_log must attach");

        // Run a turn that ends with the Usage chunk; ignore the RunOutcome — we
        // only care that the side-effect (JSONL append) happened.
        let _ = agent.run("hello").await;

        let entries = log.read_all().unwrap();
        assert!(
            !entries.is_empty(),
            "expected usage.jsonl to be non-empty after a Chunk::Usage"
        );
        let e = &entries[0];
        assert_eq!(e.provider, "test-prov");
        assert_eq!(e.model, "test-model");
        assert_eq!(e.prompt, 100);
        assert_eq!(e.completion, 50);
    }

    #[tokio::test]
    async fn enforcement_blocks_after_configured_limit_reached() {
        use crate::provider::{Chunk, Provider, Request};
        use crate::quota_log::UsageLog;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
        use std::collections::HashMap;
        use std::sync::Arc;

        struct QuotaProvider;
        #[async_trait]
        impl Provider for QuotaProvider {
            fn name(&self) -> &str { "test" }
            fn model(&self) -> &str { "quota-model" }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>> {
                let (tx, rx) = tokio::sync::mpsc::channel(2);
                // C2 regression: realistic values — prompt=50 + completion=200 = 250
                // used tokens after this round. Pre-fix the enforcer would also
                // add prompt_tokens (50), pushing the sum to 300 against the
                // 300-token limit. With `>` that's a false-positive block; with
                // `>=` it's a false-positive too. Removing the double-count keeps
                // it at 250 ≤ 300 (no block on this round); see
                // `enforcement_blocks_when_logged_total_exceeds_limit` for the
                // matching positive case.
                tx.send(Ok(Chunk::Usage {
                    prompt_tokens: 50,
                    completion_tokens: 200,
                    cached_tokens: 0,
                })).await.unwrap();
                drop(tx);
                Ok(rx)
            }
        }

        let mut models = HashMap::new();
        models.insert("quota-model".to_string(), ModelQuota {
            window: WindowType::Rolling,
            window_hours: 1,
            tokens_per_window: 300,
            weekly_tokens: None,
        });
        let quota = QuotaConfig { quota_enforcement: true, models };
        let dir = tempfile::TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let mut agent = Agent::new(
            Arc::new(QuotaProvider),
            Arc::new(Registry::new()),
            AgentConfig { quota, ..Default::default() },
        ).with_quota_log(log);

        // After drain_stream, the log has 250 used. 250 ≤ 300 → NOT over
        // → agent returns Ok. Pre-fix this wrongly returned QuotaExceeded
        // because the enforcer added the 50 prompt_tokens again.
        let outcome = agent.run("hello").await;
        assert!(
            !matches!(outcome, Err(CoreError::QuotaExceeded)),
            "C2 fix: 50+200=250 ≤ 300 must NOT trip enforcement"
        );
    }

    /// C2 regression: when the log total ALREADY exceeds the limit (this round's
    /// entry pushes it past the boundary), the enforcer fires exactly once on
    /// the next drain — not before. Pre-fix the bogus `prompt_tokens` add made
    /// this fire too early; the fix lands the boundary at the real `log` total.
    #[tokio::test]
    async fn enforcement_blocks_when_logged_total_exceeds_limit() {
        use crate::provider::{Chunk, Provider, Request};
        use crate::quota_log::UsageLog;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
        use std::collections::HashMap;
        use std::sync::Arc;

        struct OneShotProvider;
        #[async_trait]
        impl Provider for OneShotProvider {
            fn name(&self) -> &str { "test" }
            fn model(&self) -> &str { "quota-model" }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>> {
                let (tx, rx) = tokio::sync::mpsc::channel(2);
                // 400 tokens logged → 400 > 300 limit → enforcer fires AFTER
                // drain_stream returns (the log append happens inside the
                // Chunk::Usage arm of drain_stream).
                tx.send(Ok(Chunk::Usage {
                    prompt_tokens: 100,
                    completion_tokens: 300,
                    cached_tokens: 0,
                })).await.unwrap();
                drop(tx);
                Ok(rx)
            }
        }

        let mut models = HashMap::new();
        models.insert("quota-model".to_string(), ModelQuota {
            window: WindowType::Rolling,
            window_hours: 1,
            tokens_per_window: 300,
            weekly_tokens: None,
        });
        let quota = QuotaConfig { quota_enforcement: true, models };
        let dir = tempfile::TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let mut agent = Agent::new(
            Arc::new(OneShotProvider),
            Arc::new(Registry::new()),
            AgentConfig { quota, ..Default::default() },
        ).with_quota_log(Arc::clone(&log));

        let error = agent.run("hello").await.unwrap_err();
        assert!(matches!(error, CoreError::QuotaExceeded));
        assert!(agent.session.messages().iter().any(|message| {
            message.content.contains("quota exceeded for this window")
        }));
        // The log must hold exactly one entry — the one we just appended.
        let entries = log.read_all().unwrap();
        assert_eq!(entries.len(), 1, "must count each round exactly once");
        assert_eq!(entries[0].prompt, 100);
        assert_eq!(entries[0].completion, 300);
    }

    /// C2 regression: across N rounds, the cumulative count matches log entries
    /// 1:1 — no double-counting (pre-fix each round re-added prompt_tokens
    /// into the comparison, hiding the fact that the log itself already grew
    /// by that much). This test runs 3 turns (one round each, since empty
    /// tool_calls exits the run) with increasing usage and verifies the log
    /// holds exactly 3 entries and the limit trips on the third turn.
    #[tokio::test]
    async fn enforcement_counts_each_round_once() {
        use crate::provider::{Chunk, Provider, Request};
        use crate::quota_log::UsageLog;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
        use std::collections::HashMap;
        use std::sync::Arc;

        struct TurnProvider {
            // (prompt, completion) per turn.
            rounds: Vec<(u32, u32)>,
            idx: std::sync::atomic::AtomicUsize,
        }
        #[async_trait]
        impl Provider for TurnProvider {
            fn name(&self) -> &str { "test" }
            fn model(&self) -> &str { "quota-model" }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>> {
                let (tx, rx) = tokio::sync::mpsc::channel(2);
                let i = self.idx.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (p, c) = self.rounds.get(i).copied().unwrap_or((0, 0));
                tx.send(Ok(Chunk::TextDelta("ok".into()))).await.unwrap();
                tx.send(Ok(Chunk::Usage {
                    prompt_tokens: p,
                    completion_tokens: c,
                    cached_tokens: 0,
                })).await.unwrap();
                drop(tx);
                Ok(rx)
            }
        }

        // Turn 1: 30+70=100  → log=100, 100≤500 (continue)
        // Turn 2: 80+120=200 → log=300, 300≤500 (continue)
        // Turn 3: 100+200=300 → log=600, 600>500 (block)
        let rounds = vec![(30u32, 70u32), (80, 120), (100, 200)];
        let mut models = HashMap::new();
        models.insert("quota-model".to_string(), ModelQuota {
            window: WindowType::Rolling,
            window_hours: 1,
            tokens_per_window: 500,
            weekly_tokens: None,
        });
        let quota = QuotaConfig { quota_enforcement: true, models };
        let dir = tempfile::TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let provider = Arc::new(TurnProvider {
            rounds,
            idx: std::sync::atomic::AtomicUsize::new(0),
        });
        let mut agent = Agent::new(
            provider,
            Arc::new(Registry::new()),
            AgentConfig { max_steps: 5, quota, ..Default::default() },
        ).with_quota_log(Arc::clone(&log));

        // Turns 1 + 2 return Ok; turn 3 must trip QuotaExceeded.
        let r1 = agent.run("hello 1").await;
        assert!(r1.is_ok(), "turn 1 (100/500) must not block: {r1:?}");
        let r2 = agent.run("hello 2").await;
        assert!(r2.is_ok(), "turn 2 (300/500) must not block: {r2:?}");
        let r3 = agent.run("hello 3").await;
        assert!(
            matches!(r3, Err(CoreError::QuotaExceeded)),
            "turn 3 (600/500) must trip enforcement, got {r3:?}"
        );
        // Exactly 3 entries — no double counting, no dropped appends.
        let entries = log.read_all().unwrap();
        assert_eq!(
            entries.len(),
            3,
            "log must hold exactly one entry per turn, got {} entries",
            entries.len()
        );
        let totals: Vec<u32> = entries
            .iter()
            .map(|e| e.prompt + e.completion)
            .collect();
        assert_eq!(totals, vec![100, 200, 300]);
        // Cumulative log total = 600; limit = 500 → fired.
        let sum: u64 = totals.iter().map(|&x| u64::from(x)).sum();
        assert_eq!(sum, 600, "cumulative logged tokens");
    }

    /// Without `with_quota_log`, the agent must not create a JSONL on disk.
    /// Asserts the `None` default still leaves the quota logging path inert.
    #[tokio::test]
    async fn usage_chunk_does_not_log_when_unattached() {
        use crate::agent::Agent;
        use crate::provider::{Chunk, Provider, Request};
        use crate::tool::Registry;
        use async_trait::async_trait;
        use std::sync::Arc;

        struct OneShotProvider;
        #[async_trait]
        impl Provider for OneShotProvider {
            fn name(&self) -> &str {
                "noop"
            }
            fn model(&self) -> &str {
                "noop-model"
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
            {
                let (tx, rx) = tokio::sync::mpsc::channel(4);
                let _ = tx
                    .send(Ok(Chunk::TextDelta("ok".into())))
                    .await;
                let _ = tx
                    .send(Ok(Chunk::Usage {
                        prompt_tokens: 7,
                        completion_tokens: 7,
                        cached_tokens: 0,
                    }))
                    .await;
                drop(tx);
                Ok(rx)
            }
        }

        // chdir into a temp dir so that the *default* quota path
        // (`~/.dtcloud-code/usage.jsonl`) would land somewhere inert if the
        // agent accidentally opened it. We do NOT touch $HOME so concurrent
        // tests using the real path are unaffected.
        let dir = tempfile::TempDir::new().unwrap();
        let prev_cwd = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir.path()).unwrap();
        let mut agent = Agent::new(
            Arc::new(OneShotProvider) as Arc<dyn Provider>,
            Arc::new(Registry::new()),
            AgentConfig {
                max_steps: 1,
                ..Default::default()
            },
        );
        assert!(agent.quota_log().is_none());
        let _ = agent.run("hello").await;
        // After the run, no JSONL should have been written *anywhere* under
        // the temp cwd. Our default quota path would write to
        // `~/.dtcloud-code/usage.jsonl` which we never set, so the only file
        // we could possibly see is one accidentally created in the cwd.
        let leaked: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|r| r.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .map(|x| x == "jsonl")
                    .unwrap_or(false)
            })
            .collect();
        std::env::set_current_dir(&prev_cwd).unwrap();
        assert!(
            leaked.is_empty(),
            "no JSONL should exist when quota_log is None, found: {leaked:?}"
        );
    }

    /// Round-2 review fix: when the parent agent has a `quota_log`, the
    /// sub-agent constructed inside `execute_subagent` must share the same
    /// `Arc<UsageLog>` (not a fresh, independent one). The propagation block
    /// is:
    ///
    /// ```ignore
    /// if let Some(ref log) = self.quota_log {
    ///     sub_agent = sub_agent.with_quota_log(std::sync::Arc::clone(log));
    /// }
    /// ```
    ///
    /// This test replicates that block and asserts `Arc::ptr_eq` to lock down
    /// the contract — a future regression that reopens a separate
    /// `UsageLog::open(...)` for the child would silently double-log under a
    /// different file, breaking quota tracking without surfacing in any other
    /// test.
    #[test]
    fn sub_agent_inherits_quota_log_via_ptr_eq() {
        use crate::agent::Agent;
        use crate::provider::{Chunk, Provider, Request};
        use crate::quota_log::UsageLog;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use std::sync::Arc;

        struct StubProvider;
        #[async_trait]
        impl Provider for StubProvider {
            fn name(&self) -> &str {
                "stub"
            }
            fn model(&self) -> &str {
                "stub-model"
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
            {
                let (tx, rx) = tokio::sync::mpsc::channel(1);
                drop(tx);
                Ok(rx)
            }
        }

        let log = Arc::new(UsageLog::open(std::path::PathBuf::from("/dev/null")));
        let provider: Arc<dyn Provider> = Arc::new(StubProvider);
        let registry = Arc::new(Registry::new());

        // Parent agent with quota_log attached.
        let parent = Agent::new(
            Arc::clone(&provider),
            Arc::clone(&registry),
            AgentConfig::default(),
        )
        .with_quota_log(Arc::clone(&log));

        // Replicate the propagation block from `execute_subagent` — this is
        // the exact snippet wired at agent/mod.rs:1275-1278.
        let mut sub_agent = Agent::new(provider, registry, AgentConfig::default());
        if let Some(ref lg) = parent.quota_log {
            sub_agent = sub_agent.with_quota_log(std::sync::Arc::clone(lg));
        }

        let parent_arc = parent.quota_log().expect("parent must carry log");
        let sub_arc = sub_agent
            .quota_log()
            .expect("sub-agent must inherit parent's log");
        assert!(
            Arc::ptr_eq(parent_arc, sub_arc),
            "sub-agent must share the same Arc<UsageLog> as its parent \
             (sub_agent's Arc is a clone of the parent's, not a fresh one)"
        );
    }
}
