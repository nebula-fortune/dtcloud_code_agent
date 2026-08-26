//! Tool dispatch: hooks, skill ACL, loop guard, sandbox, and the actual
//! tool execution. Implements the post-stream half of the agent loop:
//! for each `ToolCall` the model emits, decide whether to allow / block /
//! modify, then run the tool and record the result in the session.
//!
//! Lives in its own file so the 300-line dispatch logic doesn't bloat the
//! main `agent/mod.rs`. The impl block here re-enters `impl Agent` in the
//! same module tree, so private fields and methods of `Agent` are visible
//! without any visibility tweaks.

use super::helpers::{canonical_family, extract_skill_acl};
use super::Agent;
use super::StreamEvent;
use crate::agent_utils::{extract_write_paths, format_args_pretty, truncate_result};
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::Chunk;
use crate::tool::RegistryVersion;

impl Agent {
    pub(crate) async fn handle_tool_calls(
        &mut self,
        tool_calls: &[crate::message::ToolCall],
    ) -> Result<()> {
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
            // 普通工具错误已由 dispatch_tool_call 记录到 session；取消不是工具
            // 失败，必须立即终止本轮，避免继续执行批次中的后续工具。
            if let Err(CoreError::Cancelled) = self.dispatch_tool_call(tc).await {
                return Err(CoreError::Cancelled);
            }
        }
        Ok(())
    }

    pub(crate) async fn dispatch_tool_call(
        &mut self,
        tc: &crate::message::ToolCall,
    ) -> Result<String> {
        let render = self.chunk_tx.is_none();
        let mut executed_arguments = tc.arguments.clone();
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
                            executed_arguments.clone_from(&new_args);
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
                if let Some(command) =
                    super::TurnCommand::from_tool_call(&tc.name, &executed_arguments, true)
                {
                    self.commands_executed_this_turn.push(command);
                }
                if let Some(exe) = self.hook_executor.clone() {
                    let args_value: serde_json::Value = serde_json::from_str(&executed_arguments)
                        .unwrap_or(serde_json::Value::Null);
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
                // Parse tool args for path extraction and output projection.
                let args_value: serde_json::Value = if executed_arguments.is_empty() {
                    serde_json::Value::Object(serde_json::Map::new())
                } else {
                    serde_json::from_str(&executed_arguments).unwrap_or(serde_json::Value::Null)
                };
                // Apply managed-output storage and to_model_output projection.
                let model_content = self
                    .apply_output_pipeline(&tc.name, &args_value, &content, &tc.id)
                    .await;
                for path in crate::agent_utils::extract_write_paths(&tc.name, &args_value) {
                    let path = path.to_string_lossy().to_string();
                    if !self.files_edited_this_turn.contains(&path) {
                        self.files_edited_this_turn.push(path);
                    }
                }
                if render {
                    eprintln!(
                        "  \x1b[32m✓\x1b[0m {}",
                        truncate_result(&model_content, 500)
                    );
                }
                self.emit(StreamEvent::ToolResult {
                    name: tc.name.clone(),
                    id: tc.id.clone(),
                    result: truncate_result(&model_content, 2000),
                    success: true,
                });
                let msg = Message {
                    role: crate::message::Role::Tool,
                    content: model_content.clone(),
                    tool_calls: Vec::new(),
                    tool_call_id: Some(tc.id.clone()),
                    is_error: Some(false),
                    attachments: Vec::new(),
                };
                self.persist_message(&msg);
                self.session.push(msg);
                self.loop_guard
                    .record(&tc.name, &executed_arguments, &content, true);
                Ok(content)
            }
            Err(CoreError::Cancelled) => {
                // Cancellation must not be rendered or persisted as a tool
                // error — propagate it up; the next-round `is_cancelled`
                // check in `handle_tool_calls` remains as backstop.
                Err(CoreError::Cancelled)
            }
            Err(e) => {
                if let Some(command) =
                    super::TurnCommand::from_tool_call(&tc.name, &executed_arguments, false)
                {
                    self.commands_executed_this_turn.push(command);
                }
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
                    attachments: Vec::new(),
                };
                self.persist_message(&msg);
                self.session.push(msg);
                self.loop_guard
                    .record(&tc.name, &executed_arguments, &error, false);
                Err(e)
            }
        }
    }

    pub(crate) async fn drain_stream(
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
                                // 记录本轮 prompt token（覆盖，不累加）——供 compaction
                                // 阈值判断使用；每轮 prompt_tokens 已等于当前完整上下文
                                // 大小，用累计值会重复计数导致过早触发 compaction。
                                self.last_prompt_tokens = prompt_tokens;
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

    pub(crate) async fn maybe_compact(&mut self) -> Result<bool> {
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
        // 用最近一轮的 prompt token 数判断（等于当前完整上下文大小），
        // 而非终生累计的 total_prompt_tokens——后者跨轮累加会远超真实上下文，
        // 导致 compaction 过早触发。
        if !compaction_cfg.should_compact(self.last_prompt_tokens) {
            return Ok(false);
        }
        tracing::info!(
            prompt_tokens = self.last_prompt_tokens,
            threshold = compaction_cfg.threshold(),
            "auto-compaction triggered",
        );
        crate::compaction::compact_with_session_id(
            &mut self.session,
            &*self.provider,
            &compaction_cfg,
            Some(&self.config.session_id),
            &self.cancel,
        )
        .await?;
        // 折叠上下文后，下一轮 provider 会汇报更小的 prompt_tokens，
        // last_prompt_tokens 随之刷新；这里清零它避免同一大值触发二次 compaction。
        // total_prompt_tokens 保持纯累计语义不动（摘要行 token 统计不失真）。
        self.last_prompt_tokens = 0;
        Ok(true)
    }

    /// Execute a single tool call.
    pub(crate) async fn execute_tool(&self, tc: &crate::message::ToolCall) -> Result<String> {
        let tool = self
            .tool_registry
            .get(&tc.name)
            .ok_or_else(|| CoreError::ToolNotFound(tc.name.clone()))?;

        // Stale-rejection: if the registry version changed since the model
        // received its tool schemas, this call targets a tool set that may
        // no longer be valid (e.g. a tool was registered/removed mid-turn).
        // Reject it so the model re-reads the updated schemas next round.
        let captured = RegistryVersion(
            self.captured_registry_version
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        if self.tool_registry.is_stale(captured) {
            return Err(CoreError::ToolError(format!(
                "Tool '{}' call rejected: registry was modified since the last LLM request. \
                 The model should re-read available tools on the next round.",
                tc.name
            )));
        }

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

        // 审批等待必须可取消（AGENTS.md 取消传播约定）：serve 多会话下取消
        // 会话后，gate 内 approver 的无限期 prompt 等待会让本次工具调用悬挂。
        let permission = tokio::select! {
            r = self.check_permission(tool.name(), tool.read_only(), &args) => r,
            () = self.cancel.cancelled() => return Err(CoreError::Cancelled),
        };
        if let Err(reason) = permission {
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

        // Guardian (Codex `GuardianAssessment`): 执行 bash 前由模型评估命令
        // 风险，达到 [guardian].block_at 阈值即拒绝——捕捉正则黑名单和前缀
        // 规则表达不了的语义级危险（数据外泄、fork bomb 等）。评估调用本身
        // 失败时 fail-open（静态权限层仍在）。
        if self.config.guardian.enabled && tc.name == "bash" {
            if let Some(cmd) = args.get("command").and_then(|v| v.as_str()) {
                match crate::guardian::assess_command(&self.provider, cmd).await {
                    Ok(level) => {
                        let threshold =
                            crate::guardian::RiskLevel::from_config(&self.config.guardian.block_at);
                        if level >= threshold {
                            return Err(CoreError::ToolError(format!(
                                "blocked by guardian assessment (risk={}, threshold={}): \
                                 command rated too dangerous to auto-run",
                                level.as_str(),
                                threshold.as_str()
                            )));
                        }
                        tracing::info!(
                            risk = level.as_str(),
                            command = cmd,
                            "guardian assessment passed"
                        );
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, command = cmd, "guardian assessment failed (fail-open)");
                    }
                }
            }
        }

        // Capture the paths this tool will mutate so we can auto-commit them
        // *after* a successful execution (Aider route: git is the single
        // source of truth, replacing the old pre-write snapshot stack).
        let write_paths = if !tool.read_only() {
            extract_write_paths(tool.name(), &args)
        } else {
            Vec::new()
        };

        // ── 并行写入冲突锁 ──
        // 非只读工具且确有待写路径时，执行前获取进程内文件锁；已被其他
        // 会话/任务占用的文件直接返回冲突错误（模型可见，可协调重试）。
        // RAII guard 在函数返回（含取消/错误）时自动释放。
        let _lock_guard = if !write_paths.is_empty() {
            let owner = self.config.session_id.clone();
            match crate::file_locks::LockGuard::acquire(
                crate::file_locks::global(),
                &owner,
                write_paths.clone(),
            ) {
                Ok(guard) => Some(guard),
                Err(conflict) => return Err(CoreError::ToolError(conflict)),
            }
        } else {
            None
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
                    // git_workflow::summarize_from 只消费首行——这里只取
                    // 首行，避免为一条 commit 摘要 clone 整条助手消息
                    // （可能数千 token，每个写工具调用都会发生）。
                    .map(|m| m.content.lines().next().unwrap_or("").to_string());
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

    /// Apply the output pipeline to a tool result:
    /// 1. `to_model_output` — project domain output to model-facing content
    /// 2. Managed storage — if the output exceeds the configured threshold,
    ///    save it to disk and return a summary (head + stats + path).
    ///
    /// 超限输出恰是系统里最大的载荷，落盘必须放到 spawn_blocking，
    /// 不能在工具循环的 async worker 上同步写。
    pub(crate) async fn apply_output_pipeline(
        &self,
        tool_name: &str,
        args: &serde_json::Value,
        raw_output: &str,
        call_id: &str,
    ) -> String {
        // Step 1: tool-specific projection (to_model_output).
        let projected = self
            .tool_registry
            .get(tool_name)
            .map(|t| t.to_model_output(args, raw_output))
            .unwrap_or_else(|| raw_output.to_string());

        // Step 2: managed-output threshold check.
        let threshold = self.output_config.retention_threshold_bytes;
        if threshold == 0 || projected.len() <= threshold {
            return projected;
        }

        // Build managed config from agent state.
        let output_dir = if self.output_config.output_dir.is_empty() {
            std::path::PathBuf::from("outputs")
        } else {
            std::path::PathBuf::from(&self.output_config.output_dir)
        };
        let mc = crate::tool::ManagedOutputConfig {
            threshold_bytes: threshold,
            output_dir,
        };
        let session_id = self.config.session_id.clone();
        let call_id = call_id.to_string();
        // String → Arc<str> 只转移堆缓冲所有权，不拷贝；调用方还要继续用
        // 原始 content（loop_guard.record / 返回值），不能按值转移。
        let projected = std::sync::Arc::from(projected);

        match tokio::task::spawn_blocking(move || {
            crate::tool::manage_output(&projected, &call_id, &session_id, &mc)
        })
        .await
        {
            Ok(crate::tool::ManagedResult::Inline(s)) => s,
            Ok(crate::tool::ManagedResult::Stored { summary, .. }) => summary,
            // spawn_blocking 只在闭包 panic 时 JoinError（manage_output 内部
            // 自行处理 fs 错误）；此时保守返回占位说明，不静默丢事件。
            Err(join_err) => {
                tracing::warn!("managed_output worker panicked: {join_err}; returning inline");
                format!("[Managed output storage unavailable: {join_err}]")
            }
        }
    }
}
