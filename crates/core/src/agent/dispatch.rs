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

/// 执行前拒绝识别：这些失败发生在 `tool.execute()` 之前，未产生任何状态
/// 变更（权限门、网络/文件沙箱、guardian 评估、注册表过期、文件锁冲突、
/// 工具不存在/未启用、参数不可解析），因此不武装副作用 fail-fast——尤其
/// 权限拒绝后模型可能改用其他工具再次请求批准，必须保留逐次裁决。
/// 消息文本与 `execute_tool`/`check_network`/`check_sandbox`/`file_locks`
/// 各产生点一一对应；新增执行前拒绝点时必须同步此表。
fn rejected_before_execution(e: &CoreError) -> bool {
    const PREFIX_MARKERS: [&str; 4] = [
        "Permission denied: ",
        "Network sandbox denied",
        "Sandbox denied ",
        "blocked by guardian assessment",
    ];
    const CONTAINS_MARKERS: [&str; 3] = [
        "' call rejected: registry was modified",
        "' is an MCP tool that is not enabled",
        "正被另一会话/任务修改",
    ];
    match e {
        CoreError::ToolNotFound(_) | CoreError::JsonError(_) => true,
        CoreError::ToolError(msg) => {
            PREFIX_MARKERS.iter().any(|m| msg.starts_with(m))
                || CONTAINS_MARKERS.iter().any(|m| msg.contains(m))
        }
        _ => false,
    }
}

/// 准入判定结果：放行执行（参数可能被 pre-hook 改写）或拒绝。
enum ToolAdmission {
    Admitted(crate::message::ToolCall),
    Blocked(String),
}

impl Agent {
    pub(crate) async fn handle_tool_calls(
        &mut self,
        tool_calls: &[crate::message::ToolCall],
    ) -> Result<()> {
        let render = self.chunk_tx.is_none();
        let mut i = 0;
        // 副作用 fail-fast（对标 MiMo v0.1.15 串行门禁）：同一轮工具数组内，
        // 副作用工具真正执行且失败后，后续副作用调用不再执行，直接落账跳过
        // 原因——失败意味着文件/进程状态与模型预期不一致，继续盲写只会连环
        // 空转；只读调用保留，供模型诊断。仅覆盖串行路径：并行批次按构造只
        // 收 parallel_safe（只读）工具，见 handle_tool_calls 上方注释。
        let mut side_effect_failure: Option<(String, String)> = None;
        while i < tool_calls.len() {
            if self.cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            // 并行分批：只收集连续且显式 opt-in（parallel_safe）的调用，≥2 才
            // 有并发收益。非并行调用（写工具/交互工具/subagent）单发走原串行
            // 路径，并终止当前批次——use_skill 的 ACL 变更、写后读的可见性
            // 由此保持与串行执行一致。
            let batch_end = if self.tool_is_parallel_safe(&tool_calls[i].name) {
                let mut j = i + 1;
                while j < tool_calls.len() && self.tool_is_parallel_safe(&tool_calls[j].name) {
                    j += 1;
                }
                j
            } else {
                i + 1
            };
            let batch = &tool_calls[i..batch_end];
            if batch.len() >= 2 {
                self.dispatch_parallel_batch(batch, render).await?;
            } else {
                let tc = &batch[0];
                if let Some((failed_name, brief)) = &side_effect_failure {
                    if self.tool_is_side_effecting(&tc.name) {
                        // 跳过也走 reject_tool 统一落账：ToolResult 事件 +
                        // is_error Tool 消息 + loop_guard 记录，三端协议一致。
                        self.total_tool_calls = self.total_tool_calls.saturating_add(1);
                        let reason = format!(
                            "skipped: side-effecting tool '{failed_name}' failed earlier \
                             this turn ({brief}); state may be inconsistent — resolve it \
                             and re-issue side-effecting calls in a later round"
                        );
                        if render {
                            eprintln!("  \x1b[33m⏭ skipped\x1b[0m {}", tc.name);
                        }
                        self.reject_tool(tc, &reason, render).await;
                        i = batch_end;
                        continue;
                    }
                }
                match self.dispatch_tool_call(tc).await {
                    // 取消不是工具失败，必须立即终止本轮，避免继续执行后续工具。
                    Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
                    // 非取消错误维持既有语义：已由 finalize_tool_result 落账为
                    // 工具失败结果，本轮继续处理后续调用；副作用工具的执行期
                    // 失败会武装跳过（执行前拒绝不算，见 rejected_before_execution）。
                    Err(e) => {
                        if self.tool_is_side_effecting(&tc.name) && !rejected_before_execution(&e) {
                            let brief: String = e.to_string().chars().take(160).collect();
                            side_effect_failure = Some((tc.name.clone(), brief));
                        }
                    }
                    Ok(_) => {}
                }
            }
            i = batch_end;
        }
        Ok(())
    }

    /// 并行批次三阶段执行：
    /// A. pre_admit（顺序）：loop guard / skill ACL / pre-hook 判定，无 session
    ///    副作用——拒绝与结果统一在 C 阶段按原始顺序落账。
    /// B. 并发执行：`execute_tool` 为 `&self`（不可变借用），同批 admitted
    ///    调用 join_all 并发；取消时 join future 被 drop，在飞调用随之中止。
    /// C. finalize（严格原始顺序）：拒绝走 reject_tool，成功/失败走
    ///    finalize_tool_result。session 消息与流事件顺序与串行执行逐条一致
    ///    （三端消费者按 call id 原位更新，协议不变）。
    ///
    /// 已知可接受的语义差异：loop guard 的"重复失败拦截"窗口在批内不生效
    /// （两个相同调用同时准入、各自真实失败），并行语义下属合理行为。
    async fn dispatch_parallel_batch(
        &mut self,
        batch: &[crate::message::ToolCall],
        render: bool,
    ) -> Result<()> {
        // Phase A：准入判定（副作用仅 render 头与 pre-hook 外部脚本）。
        let mut slots: Vec<(ToolAdmission, Option<Result<String>>)> =
            Vec::with_capacity(batch.len());
        for tc in batch {
            self.total_tool_calls = self.total_tool_calls.saturating_add(1);
            if render {
                eprintln!("\n\x1b[1;36m▶ {}\x1b[0m", tc.name);
                if !tc.arguments.is_empty() {
                    eprintln!("  \x1b[90m{}\x1b[0m", format_args_pretty(&tc.arguments));
                }
            }
            let admission = self.pre_admit_tool_call(tc, render).await;
            slots.push((admission, None));
        }

        // Phase B：并发执行。futures 同时不可变借用 self 与 slots，借用窗口
        // 结束后才回写结果，无别名冲突。
        let joined = tokio::select! {
            r = futures::future::join_all(slots.iter().filter_map(|(a, _)| match a {
                ToolAdmission::Admitted(tc) => Some(self.execute_tool(tc)),
                ToolAdmission::Blocked(_) => None,
            })) => r,
            () = self.cancel.cancelled() => return Err(CoreError::Cancelled),
        };
        let mut results_in = joined.into_iter();
        for slot in &mut slots {
            if matches!(slot.0, ToolAdmission::Admitted(_)) {
                slot.1 = results_in.next();
            }
        }

        // Phase C：按原始顺序落账。
        for (tc, (admission, result)) in batch.iter().zip(slots) {
            match admission {
                ToolAdmission::Blocked(reason) => {
                    self.reject_tool(tc, &reason, render).await;
                }
                ToolAdmission::Admitted(exec) => {
                    let res = match result {
                        Some(r) => r,
                        // 防御分支：Admitted 槽位必有配对结果。
                        None => continue,
                    };
                    if let Err(CoreError::Cancelled) = self
                        .finalize_tool_result(tc, &exec.arguments, res, render)
                        .await
                    {
                        return Err(CoreError::Cancelled);
                    }
                }
            }
        }
        Ok(())
    }

    /// 单个工具调用的准入判定（loop guard → skill ACL → pre-hook）。
    /// 无 session 副作用：拒绝的落账（reject_tool）由调用方决定时机，
    /// 以保持串行/并行两条路径的消息顺序一致。
    async fn pre_admit_tool_call(
        &mut self,
        tc: &crate::message::ToolCall,
        render: bool,
    ) -> ToolAdmission {
        match self.loop_guard.check(&tc.name, &tc.arguments) {
            crate::loop_guard::LoopGuardDecision::Block(reason) => {
                return ToolAdmission::Blocked(reason);
            }
            crate::loop_guard::LoopGuardDecision::Allow => {}
        }
        if let Some(acl) = self.active_skill_acl.clone() {
            let family = canonical_family(&tc.name);
            if !acl.iter().any(|allowed| {
                allowed.eq_ignore_ascii_case(&family) || allowed.eq_ignore_ascii_case(&tc.name)
            }) {
                return ToolAdmission::Blocked(format!(
                    "tool '{}' is not in the active skill's allowed-tools whitelist (allowed: {})",
                    tc.name,
                    acl.join(", ")
                ));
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
                    return ToolAdmission::Blocked(format!("hook blocked: {reason}"));
                }
                crate::hook::PreHookResult::Modify { args } => {
                    let new_args =
                        serde_json::to_string(&args).unwrap_or_else(|_| tc.arguments.clone());
                    if render {
                        eprintln!("  \x1b[36m✏ hook-modify\x1b[0m {} args", tc.name);
                    }
                    return ToolAdmission::Admitted(crate::message::ToolCall {
                        id: tc.id.clone(),
                        name: tc.name.clone(),
                        arguments: new_args,
                    });
                }
                crate::hook::PreHookResult::Allow => {}
            }
        }
        ToolAdmission::Admitted(crate::message::ToolCall {
            id: tc.id.clone(),
            name: tc.name.clone(),
            arguments: tc.arguments.clone(),
        })
    }

    fn tool_is_parallel_safe(&self, name: &str) -> bool {
        if self
            .tool_registry
            .get(name)
            .is_some_and(|tool| tool.parallel_safe())
        {
            return true;
        }
        // MCP 按需披露：已启用工具回落查目录。adapter 未 opt-in
        // parallel_safe 时保持串行——远端副作用不可知，默认保守。
        self.mcp_disclosure
            .as_ref()
            .and_then(|d| d.lookup(name))
            .is_some_and(|lookup| match lookup {
                crate::mcp_disclosure::McpLookup::Enabled(tool) => tool.parallel_safe(),
                crate::mcp_disclosure::McpLookup::Undisclosed(_) => false,
            })
    }

    /// 副作用判定：注册表/已启用 MCP 工具中 `read_only() == false` 的调用
    /// （bash、写文件族、subagent 等）视为副作用工具；查不到的工具（将
    /// ToolNotFound）不算。与 `parallel_safe`（并发分类）相互独立。
    fn tool_is_side_effecting(&self, name: &str) -> bool {
        if let Some(tool) = self.tool_registry.get(name) {
            return !tool.read_only();
        }
        matches!(
            self.mcp_disclosure.as_ref().and_then(|d| d.lookup(name)),
            Some(crate::mcp_disclosure::McpLookup::Enabled(tool)) if !tool.read_only()
        )
    }

    pub(crate) async fn dispatch_tool_call(
        &mut self,
        tc: &crate::message::ToolCall,
    ) -> Result<String> {
        let render = self.chunk_tx.is_none();
        self.total_tool_calls = self.total_tool_calls.saturating_add(1);
        if render {
            eprintln!("\n\x1b[1;36m▶ {}\x1b[0m", tc.name);
            if !tc.arguments.is_empty() {
                eprintln!("  \x1b[90m{}\x1b[0m", format_args_pretty(&tc.arguments));
            }
        }
        match self.pre_admit_tool_call(tc, render).await {
            ToolAdmission::Blocked(reason) => {
                self.reject_tool(tc, &reason, render).await;
                Ok(reason)
            }
            ToolAdmission::Admitted(exec) => {
                let result = self.execute_tool(&exec).await;
                self.finalize_tool_result(tc, &exec.arguments, result, render)
                    .await
            }
        }
    }

    /// 执行结果的统一落账（成功/失败分支与重构前的 dispatch_tool_call 逐行
    /// 一致）：命令记录、post-hook、webhooks、skill ACL 提取、输出投影、
    /// files_edited 追踪、ToolResult 事件、persist、session.push、
    /// loop_guard.record。串行与并行两条路径共用，保证行为一致。
    async fn finalize_tool_result(
        &mut self,
        tc: &crate::message::ToolCall,
        executed_arguments: &str,
        result: Result<String>,
        render: bool,
    ) -> Result<String> {
        // 遥测：工具调用计数（串行/并行统一落点；未启用时 no-op）。
        crate::telemetry::record_tool_call(
            &tc.name,
            if result.is_ok() { "success" } else { "error" },
        );
        match result {
            Ok(content) => {
                if let Some(command) =
                    super::TurnCommand::from_tool_call(&tc.name, executed_arguments, true)
                {
                    self.commands_executed_this_turn.push(command);
                }
                if let Some(exe) = self.hook_executor.clone() {
                    let args_value: serde_json::Value =
                        serde_json::from_str(executed_arguments).unwrap_or(serde_json::Value::Null);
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
                    serde_json::from_str(executed_arguments).unwrap_or(serde_json::Value::Null)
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
                    .record(&tc.name, executed_arguments, &content, true);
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
                    super::TurnCommand::from_tool_call(&tc.name, executed_arguments, false)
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
                    .record(&tc.name, executed_arguments, &error, false);
                Err(e)
            }
        }
    }

    pub(crate) async fn drain_stream(
        &mut self,
        rx: &mut tokio::sync::mpsc::Receiver<Result<Chunk>>,
    ) -> Result<(String, Vec<crate::message::ToolCall>, bool)> {
        let mut text = String::new();
        let mut tool_calls = Vec::new();
        // Output-truncation flag (finish_reason=length / stop_reason=max_tokens).
        // Returned to the turn loop so it can nudge a continuation instead of
        // finishing the turn on a partial answer.
        let mut truncated = false;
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
                                // Batch 7.5 校准采样：此刻 session 恰为本轮输入消息
                                // 序列，估算 vs 真实值的滚动 ratio 用于摘要预算与
                                // keep 窗口预算缩放（compaction.rs）。
                                crate::compaction::record_usage_sample(
                                    &self.config.session_id,
                                    crate::compaction::estimate_context_tokens(
                                        self.session.messages(),
                                    ),
                                    prompt_tokens,
                                );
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
                                // 遥测：OTel token 计数（provider/model 维度，
                                // 与 quota_log 同源同位，未启用时 no-op）。
                                crate::telemetry::record_token_usage(
                                    prov_name,
                                    prov_model,
                                    prompt_tokens,
                                    completion_tokens,
                                    cached_tokens,
                                );
                            }
                            Chunk::OutputTruncated => truncated = true,
                        },
                        None => break,
                    }
                }
                () = self.cancel.cancelled() => {
                    return Err(CoreError::Cancelled);
                }
            }
        }
        Ok((text, tool_calls, truncated))
    }

    pub(crate) async fn maybe_compact(&mut self) -> Result<bool> {
        if self.config.context_window == 0 {
            return Ok(false);
        }
        let compaction_cfg = crate::compaction::CompactionConfig {
            context_window: self.config.context_window,
            compact_ratio: 0.8,
            archive_dir: crate::compaction::default_archive_dir(),
            // 500 token（约 2000 字符）压几十轮对话信息密度过低；1500 与
            // 角色分级截断（2000/800 字符）的输入量级匹配。
            max_summary_tokens: 1500,
            keep_recent: 6,
        };
        // 用最近一轮的 prompt token 数判断（等于当前完整上下文大小），
        // 而非终生累计的 total_prompt_tokens——后者跨轮累加会远超真实上下文，
        // 导致 compaction 过早触发。端点不回 Usage 时 last_prompt_tokens 恒 0
        // （7.5 前永不触发），此时退回字符估算兜底，取两者较大值。
        let char_estimate = if self.last_prompt_tokens == 0 {
            crate::compaction::estimate_context_tokens(self.session.messages())
        } else {
            0
        };
        let effective_tokens = char_estimate.max(self.last_prompt_tokens);
        if !compaction_cfg.should_compact(effective_tokens) {
            return Ok(false);
        }
        tracing::info!(
            prompt_tokens = self.last_prompt_tokens,
            char_estimate = char_estimate,
            threshold = compaction_cfg.threshold(),
            "auto-compaction triggered",
        );
        crate::compaction::compact_with_session_id(
            &mut self.session,
            &*self.provider,
            &compaction_cfg,
            Some(&self.config.session_id),
            Some(effective_tokens),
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
        // Registry 优先；MCP 按需披露目录回落。目录中存在但未启用的工具
        // 返回可执行的引导（先 mcp_tools enable），而非笼统 ToolNotFound
        // ——模型通常是从用户消息里看到工具名直接幻觉调用的。
        let tool: std::sync::Arc<dyn crate::tool::Tool> = match self.tool_registry.get(&tc.name) {
            Some(tool) => std::sync::Arc::clone(tool),
            None => match self
                .mcp_disclosure
                .as_ref()
                .and_then(|d| d.lookup(&tc.name))
            {
                Some(crate::mcp_disclosure::McpLookup::Enabled(tool)) => tool,
                Some(crate::mcp_disclosure::McpLookup::Undisclosed(_)) => {
                    return Err(crate::mcp_disclosure::undisclosed_tool_error(&tc.name));
                }
                None => return Err(CoreError::ToolNotFound(tc.name.clone())),
            },
        };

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
        // 审批同时必须串行（approval_lock）：并行批次在 ask 模式下会并发触发
        // 多个交互审批，TUI modal / serve 审批请求不允许交错弹出。
        let permission = tokio::select! {
            r = async {
                let _serial = self.approval_lock.lock().await;
                self.check_permission(tool.name(), tool.read_only(), &args).await
            } => r,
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

        let tool_started = std::time::Instant::now();
        let result = tokio::select! {
            result = tool.execute(args) => result,
            () = self.cancel.cancelled() => return Err(CoreError::Cancelled),
        };
        crate::telemetry::record_tool_duration(
            tool.name(),
            u64::try_from(tool_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        );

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
        // Registry 优先，MCP 披露目录中已启用的工具回落取同一投影。
        let projected = match self.tool_registry.get(tool_name) {
            Some(tool) => tool.to_model_output(args, raw_output),
            None => match self
                .mcp_disclosure
                .as_ref()
                .and_then(|d| d.lookup(tool_name))
            {
                Some(crate::mcp_disclosure::McpLookup::Enabled(tool)) => {
                    tool.to_model_output(args, raw_output)
                }
                _ => raw_output.to_string(),
            },
        };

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

#[cfg(test)]
mod compaction_calibration_tests {
    use super::*;
    use crate::message::Role;
    use crate::provider::{Chunk, Provider, Request};
    use crate::session::Session;
    use crate::tool::Registry;

    /// 按调用次序吐预设 chunk 的静态 provider（无 Usage = 端点不回统计）。
    struct StaticChunksProvider {
        chunks: Vec<Chunk>,
    }

    #[async_trait::async_trait]
    impl Provider for StaticChunksProvider {
        fn name(&self) -> &str {
            "static-chunks"
        }
        fn model(&self) -> &str {
            "static-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
        {
            let (tx, rx) = tokio::sync::mpsc::channel(16);
            for chunk in &self.chunks {
                let chunk = chunk.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let _ = tx.send(Ok(chunk)).await;
                });
            }
            Ok(rx)
        }
    }

    fn user_msg(content: &str) -> crate::message::Message {
        crate::message::Message {
            role: Role::User,
            content: content.to_string(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    fn assistant_msg(chars: usize) -> crate::message::Message {
        crate::message::Message {
            role: Role::Assistant,
            content: "a".repeat(chars),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    fn compact_agent(session: Session, sid: &str, window: u32, chunks: Vec<Chunk>) -> Agent {
        let config = super::super::types::AgentConfig {
            bg_concurrency: 4,
            allow_nested_bg: false,
            max_steps: 0,
            system_prompt: String::new(),
            session_id: sid.to_string(),
            max_subagent_depth: 0,
            context_window: window,
            auto_mode: false,
            cache_warming: false,
            quota: Default::default(),
            guardian: Default::default(),
            verify: Default::default(),
        };
        let mut agent = Agent::new(
            std::sync::Arc::new(StaticChunksProvider { chunks }),
            std::sync::Arc::new(Registry::new()),
            config,
        );
        agent.session = session;
        let version = agent.tool_registry.version();
        agent
            .captured_registry_version
            .store(version.0, std::sync::atomic::Ordering::Relaxed);
        agent
    }

    #[tokio::test]
    async fn estimate_fallback_triggers_when_provider_reports_no_usage() {
        crate::compaction::clear_calibration();
        let mut msgs = vec![user_msg("u")];
        for _ in 0..11 {
            msgs.push(assistant_msg(300));
        }
        // 本地估算 = (1 + 11×300) / 4 = 825 ≥ threshold(800)：端点不回 Usage
        // 时必须由估算兜底触发（7.5 前此场景永不触发）。
        let mut agent = compact_agent(
            Session::from_messages(msgs),
            "t-est-fallback",
            1000,
            Vec::new(),
        );
        let before = agent.session.messages().len();
        let compacted = agent
            .maybe_compact()
            .await
            .expect("estimate fallback compaction");
        assert!(compacted, "estimate fallback must trigger compaction");
        assert!(
            agent.session.messages().len() < before,
            "session must be compacted"
        );
    }

    #[tokio::test]
    async fn real_usage_drives_trigger_and_resets_counter() {
        crate::compaction::clear_calibration();
        let mut msgs = vec![user_msg("u")];
        for _ in 0..3 {
            msgs.push(assistant_msg(10));
        }
        // 小 session（估算 ≈ 22 token，远低于 800）：只有真实 usage 能触发。
        let mut agent = compact_agent(
            Session::from_messages(msgs),
            "t-usage-drive",
            1000,
            Vec::new(),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let _ = tx
            .send(Ok(Chunk::Usage {
                prompt_tokens: 800,
                completion_tokens: 0,
                cached_tokens: 0,
            }))
            .await;
        let _ = tx.send(Ok(Chunk::TextDelta("ok".into()))).await;
        drop(tx);
        let _ = agent
            .drain_stream(&mut rx)
            .await
            .expect("drain usage stream");
        assert_eq!(
            agent.last_prompt_tokens, 800,
            "Usage arm must record the reported tokens"
        );
        let compacted = agent
            .maybe_compact()
            .await
            .expect("usage-driven compaction");
        assert!(compacted, "real usage 800 must reach the threshold");
        assert_eq!(
            agent.last_prompt_tokens, 0,
            "counter must reset after compaction"
        );
    }

    #[tokio::test]
    async fn small_usage_records_sample_without_triggering() {
        crate::compaction::clear_calibration();
        let mut msgs = vec![user_msg("u")];
        for _ in 0..3 {
            msgs.push(assistant_msg(10));
        }
        let mut agent = compact_agent(
            Session::from_messages(msgs),
            "t-usage-small",
            1000,
            Vec::new(),
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let _ = tx
            .send(Ok(Chunk::Usage {
                prompt_tokens: 50,
                completion_tokens: 0,
                cached_tokens: 0,
            }))
            .await;
        drop(tx);
        let _ = agent
            .drain_stream(&mut rx)
            .await
            .expect("drain usage stream");
        assert_eq!(
            agent.last_prompt_tokens, 50,
            "Usage arm must run even below the threshold (calibration sampling)"
        );
        let compacted = agent
            .maybe_compact()
            .await
            .expect("no-threshold compaction");
        assert!(!compacted, "50 tokens must not trigger compaction");
    }
}

#[cfg(test)]
mod tools_snapshot_order_tests {
    use super::*;
    use crate::mcp_disclosure::{McpDisclosure, McpToolEntry};
    use crate::provider::MockProvider;
    use crate::tool::{Registry, Tool};

    struct TagTool {
        name: &'static str,
    }

    #[async_trait::async_trait]
    impl Tool for TagTool {
        fn name(&self) -> &str {
            self.name
        }
        fn description(&self) -> &str {
            "tag tool for snapshot ordering"
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        fn read_only(&self) -> bool {
            true
        }
        fn parallel_safe(&self) -> bool {
            true
        }
        async fn execute(&self, _args: serde_json::Value) -> crate::error::Result<String> {
            Ok(self.name.to_string())
        }
    }

    fn agent_with_disclosure() -> (Agent, std::sync::Arc<McpDisclosure>) {
        let entries: Vec<McpToolEntry> = ["a", "b", "c"]
            .iter()
            .map(|n| {
                McpToolEntry::new(
                    "srv",
                    std::sync::Arc::new(TagTool { name: n }) as std::sync::Arc<dyn Tool>,
                )
            })
            .collect();
        let disclosure = McpDisclosure::new(entries);
        let config = super::super::types::AgentConfig {
            bg_concurrency: 4,
            allow_nested_bg: false,
            max_steps: 0,
            system_prompt: String::new(),
            session_id: "t-snapshot".to_string(),
            max_subagent_depth: 0,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: Default::default(),
            guardian: Default::default(),
            verify: Default::default(),
        };
        let agent = Agent::new(
            std::sync::Arc::new(MockProvider::new("mock", "mock-model")),
            std::sync::Arc::new(Registry::new()),
            config,
        )
        .with_mcp_disclosure(std::sync::Arc::clone(&disclosure));
        (agent, disclosure)
    }

    fn mcp_names(agent: &Agent) -> Vec<String> {
        agent
            .tools_snapshot()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    fn position_of(names: &[String], tool: &str) -> usize {
        names
            .iter()
            .position(|n| n == tool)
            .unwrap_or_else(|| panic!("schema for {tool} not found in {names:?}"))
    }

    /// Batch 7.3 cache 合同：MCP enable 只增不重排——快照里的启用 schema
    /// 必须保持目录插入序，且多次 enable 的结果互为前缀（prompt cache
    /// 前缀稳定性在 tools 层的等价物）。
    #[test]
    fn tools_snapshot_is_append_only_across_enables() {
        let (mut agent, disclosure) = agent_with_disclosure();

        disclosure.enable(&["a".to_string()]);
        let snap1 = mcp_names(&agent);
        assert_eq!(
            position_of(&snap1, "a"),
            snap1.len() - 1,
            "a is the only enabled tool"
        );

        disclosure.enable(&["b".to_string()]);
        let snap2 = mcp_names(&agent);
        assert_eq!(
            position_of(&snap2, "a"),
            position_of(&snap1, "a"),
            "existing prefix unchanged"
        );
        assert_eq!(
            snap2.len(),
            snap1.len() + 1,
            "enable must append exactly one schema"
        );

        disclosure.enable(&["c".to_string()]);
        let snap3 = mcp_names(&agent);
        assert_eq!(position_of(&snap3, "a"), position_of(&snap2, "a"));
        assert_eq!(position_of(&snap3, "b"), position_of(&snap2, "b"));
        assert_eq!(snap3.len(), snap2.len() + 1);
        // 目录插入序：a 在 b 前、b 在 c 前（本轮 enable 顺序恰好也是 a→b→c）。
        assert!(position_of(&snap3, "a") < position_of(&snap3, "b"));
        assert!(position_of(&snap3, "b") < position_of(&snap3, "c"));
        let _ = &mut agent;
    }

    /// 快照稳定性：重复调用（cache-warming 与真实请求各一次）必须逐字节
    /// 相同——预热请求与真实请求不同前缀会白白付 1.25× 写入溢价。
    #[test]
    fn tools_snapshot_is_byte_stable_across_calls() {
        let (agent, disclosure) = agent_with_disclosure();
        disclosure.enable(&["b".to_string(), "a".to_string()]);
        let s1 = agent.tools_snapshot();
        let s2 = agent.tools_snapshot();
        let dump = |schemas: &[crate::provider::ToolSchema]| -> Vec<String> {
            schemas
                .iter()
                .map(|s| serde_json::to_string(s).expect("serialize schema"))
                .collect()
        };
        assert_eq!(
            dump(&s1),
            dump(&s2),
            "snapshot must be byte-identical across calls"
        );
    }
}

#[cfg(test)]
mod truncation_tail_window_tests {
    use crate::message::{Message, Role};
    use crate::truncate::post_process_tool_results_with_artifacts;

    fn tool_msg(chars: usize, call_id: &str) -> Message {
        Message {
            role: Role::Tool,
            content: "x".repeat(chars),
            tool_calls: Vec::new(),
            tool_call_id: Some(call_id.to_string()),
            is_error: Some(false),
            attachments: Vec::new(),
        }
    }

    fn user_msg_ish(content: &str) -> Message {
        Message {
            role: Role::User,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        }
    }

    fn dump(messages: &[Message]) -> String {
        messages
            .iter()
            .map(serde_json::to_string)
            .collect::<Result<Vec<_>, _>>()
            .expect("serialize")
            .join("\n")
    }

    /// Batch 7.3 cache 合同：截断后处理只允许改写本轮尾部窗口
    /// （trailing tool_count 条 Tool 消息），此前的前缀必须逐字节不变——
    /// 这是 prompt cache 前缀稳定性在历史层的硬约束。
    #[test]
    fn post_process_only_mutates_the_tail_window() {
        let head = vec![
            Message {
                role: Role::System,
                content: "sys".into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                is_error: None,
                attachments: Vec::new(),
            },
            user_msg_ish("hello"),
            Message {
                role: Role::Assistant,
                content: "working".into(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                is_error: None,
                attachments: Vec::new(),
            },
            tool_msg(40, "old-call"),
            user_msg_ish("go on"),
        ];
        let tail = vec![tool_msg(9_000, "t1"), tool_msg(9_000, "t2")];
        let mut messages: Vec<Message> = head.iter().chain(tail.iter()).cloned().collect();

        let before_prefix = dump(&messages[..5]);
        let before_tail = dump(&messages[5..]);

        post_process_tool_results_with_artifacts(
            &mut messages,
            2,
            "bash",
            64_000,
            Some(vec![
                ("t1".into(), "bash".into()),
                ("t2".into(), "bash".into()),
            ]),
            None,
        );

        assert_eq!(
            dump(&messages[..5]),
            before_prefix,
            "prefix outside the current turn must stay byte-identical"
        );
        assert_ne!(
            dump(&messages[5..]),
            before_tail,
            "over-budget tail results must be shrunk"
        );
    }
}
