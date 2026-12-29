//! Agent: the main loop that drives provider → tool calls → provider → ...

use crate::agent_utils::truncate_result;
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::Provider;
use crate::session::Session;
use crate::tool::Registry;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

// Submodules: pure helpers and the struct construction factory. The main
// `impl Agent` block stays in this file for now; the rest of the agent's
// per-feature logic is split across the files in this module.
pub mod batcher;
pub(crate) mod bg_children;
pub(crate) mod cache_warming;
mod config;
mod dispatch;
mod factory;
mod helpers;
pub(crate) mod subagent;
mod turn;
mod types;

#[cfg(test)]
mod bg_tests;
#[cfg(test)]
mod dispatch_parallel_tests;
#[cfg(test)]
mod tests;

pub use types::*;

impl Agent {
    /// Create a new agent.
    pub fn new(
        provider: Arc<dyn Provider>,
        tool_registry: Arc<Registry>,
        config: AgentConfig,
    ) -> Self {
        let session = Session::with_system(&config.system_prompt);
        factory::empty_state(provider, tool_registry, config, session)
    }

    /// Helper: emit a stream event if a sender is configured.
    /// pub(crate)：Coordinator 复用同通道发阶段标记（Phase 事件），见
    /// coordinator::swap_chunk_senders。
    pub(crate) fn emit(&self, event: StreamEvent) {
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

    /// Reset the cancellation token to a fresh (un-cancelled) one.
    ///
    /// The token is sticky: once cancelled it stays cancelled, so an agent
    /// reused across turns (the TUI foreground agent) would abort every
    /// later turn at the first `is_cancelled` check in `turn.rs`. Callers
    /// that cancel mid-turn (Esc / Ctrl-C in the TUI) must reset before the
    /// next turn starts.
    pub fn reset_cancel_token(&mut self) {
        self.cancel = CancellationToken::new();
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

    /// 本会话上一条用户输入（TUI「下一步建议」在 turn 被取消时引用它生成
    /// 「继续刚才的任务」文案）。仅 turn 结束后读取；`None` = 尚无输入。
    #[must_use]
    pub fn last_prompt(&self) -> Option<&str> {
        self.last_prompt.as_deref()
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
    /// Batched fire-and-forget: pushes `(session_id, msg)` into a process-
    /// global mpsc channel whose background task accumulates up to 32
    /// messages (or 50 ms, whichever first) and flushes them via
    /// [`session_store::append_messages_batch`] — a single SQLite transaction
    /// for the whole batch.
    ///
    /// **Why batching matters**: a single turn can push 5-20 messages
    /// (user / assistant / tool / tool / …). The old per-message path ran
    /// one `spawn_blocking` + one SQLite transaction per message; a 10-msg
    /// turn was 10× the SQLite latency on the agent hot path. With batching,
    /// those 10 messages land in **one** transaction (10× fewer fsyncs,
    /// 10× less `Mutex<Connection>` contention) and the agent never blocks
    /// on persistence.
    ///
    /// **No `.await`**: the future is ready the moment the message lands in
    /// the channel. The call sites that still write `self.persist_message(&m).await;`
    /// pay only one poll — the body never yields to a real I/O point.
    fn persist_message(&self, msg: &Message) {
        if self.config.session_id.is_empty() {
            return;
        }
        batcher::send(
            self.config.session_id.clone(),
            msg.clone(),
            self.effective_model().to_string(),
        );
    }

    /// turn 正常完成时清除 pending 标记（中断/取消时不清，供恢复提示）。
    async fn clear_turn_pending(&self) {
        if self.config.session_id.is_empty() {
            return;
        }
        let session_id = self.config.session_id.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || {
            crate::session_store::clear_turn_pending(&session_id)
        })
        .await
        {
            tracing::warn!(error = %e, "clear_turn_pending join failed");
        }
    }

    /// Reject a tool call with a synthetic error ToolResult.
    ///
    /// Shared by the loop-guard, skill-ACL, and PreToolUse-hook block paths:
    /// each emits a `ToolResult { success: false }` stream event, renders the
    /// reason to stderr (one-shot mode only), persists + pushes a `Tool`
    /// message marked `is_error: true`, and records the blocked attempt in the
    /// loop-guard window so the next identical call still sees it.
    async fn reject_tool(&mut self, tc: &crate::message::ToolCall, reason: &str, render: bool) {
        crate::telemetry::record_tool_call(&tc.name, "rejected");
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
            attachments: Vec::new(),
        };
        self.persist_message(&msg);
        self.session.push(msg);
        self.loop_guard
            .record(&tc.name, &tc.arguments, reason, false);
    }

    /// Run the agent loop with a user prompt.
    pub async fn run(&mut self, input: &str) -> Result<()> {
        self.run_turn_core(input, false).await
    }

    /// 阶段 32：带附件的 run 入口（不改现有 `run` 签名）。
    ///
    /// 调用方（REPL/serve）先构造带 Attachment 的 user 消息 push 进 session，
    /// 再调本方法。内部用 `run_inner_opt(input, true)` 跳过重复 push，但完整
    /// 复用采集/触发逻辑（与 `run` 行为一致）。
    ///
    /// 典型用法（REPL 识别用户粘贴的图片路径）：
    /// ```ignore
    /// let msg = Message::user_with_image("描述这张图", "/tmp/x.png", None);
    /// agent.session_push(msg);
    /// agent.run_with_attachments("描述这张图").await?;
    /// ```
    pub async fn run_with_attachments(&mut self, input: &str) -> Result<()> {
        self.run_turn_core(input, true).await
    }

    /// 就地重新生成最后一轮（P2）。
    ///
    /// 持久化语义：保留最后一条 user 行及其之前的历史，删除其后的
    /// assistant/tool 行，再以该 user 内容重跑一个 turn——不新增 user 行、
    /// 不新开会话。文件/命令副作用不回滚（只回滚对话上下文）。
    pub async fn regenerate_last_turn(&mut self) -> Result<()> {
        if self.config.session_id.is_empty() {
            return Err(CoreError::ToolError(
                "regenerate requires a persisted session".into(),
            ));
        }
        // 批量写队列可能还压着 tail 消息：先落盘再删，否则迟到的消息会在
        // 回滚后以 MAX(seq)+1 重新出现在边界之后。
        batcher::flush_barrier().await;

        // 内存与库的边界必须一致。serve 的常驻 agent 通常已持有历史；
        // 全新 Agent（desktop in_process 每轮重建）先按库重建。
        let mut boundary = self.last_user_content();
        if boundary.is_none() {
            self.restore_session()?;
            boundary = self.last_user_content();
        }
        let Some(boundary) = boundary else {
            return Err(CoreError::ToolError(
                "session has no user turn to regenerate".into(),
            ));
        };

        let session_id = self.config.session_id.clone();
        let rewound = tokio::task::spawn_blocking(move || {
            crate::session_store::rewind_last_turn(&session_id)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("regenerate join failed: {e}")))?
        .map_err(|e| CoreError::ToolError(format!("regenerate rewind failed: {e}")))?
        .ok_or_else(|| CoreError::ToolError("session has no user turn to regenerate".into()))?;

        if rewound.input != boundary {
            // 跨端写入/陈旧内存：以库为准重建，保证重跑的就是被回滚到的那条
            // user 消息。附件只存在于内存，重建后图片轮退化为纯文本。
            tracing::warn!(
                session = %self.config.session_id,
                "regenerate boundary mismatch; reloading session from store"
            );
            self.restore_session()?;
        } else {
            // 常规路径：内存截断到同一边界，保留附件（DB 不存 attachments）。
            let kept = self
                .session
                .messages()
                .iter()
                .rposition(|m| m.role == crate::message::Role::User)
                .expect("boundary checked above");
            self.session.messages_mut().truncate(kept + 1);
        }

        // pre_pushed=true：user 消息已在内存且已在库，跳过重复 push/落库。
        self.run_turn_core(&rewound.input, true).await
    }

    fn last_user_content(&self) -> Option<String> {
        self.session
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == crate::message::Role::User)
            .map(|m| m.content.clone())
    }

    /// `run` / `run_with_attachments` 的共享核心。
    ///
    /// `pre_pushed=true` 时表示带附件的 user 消息已由调用方 push 进 session
    /// （`run_inner_opt` 跳过重复 push）。采集/触发逻辑两者完全一致。
    async fn run_turn_core(&mut self, input: &str, pre_pushed: bool) -> Result<()> {
        // turn 代数 +1:正在飞的 cache-warming 任务看到代数变化即自灭。
        self.turn_generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // 在 task_local 作用域内执行本轮对话，使 todowrite / skills 等能读到
        // 当前 agent 的 session_id（替代进程级 env var，消除并发竞态）。
        let session_id = self.config.session_id.clone();
        // 捕获 turn 开始时的 round 计数，结束后算增量（阶段 15 能力数据采集）。
        let rounds_before = self.total_rounds;
        // 阶段 28：捕获 turn 开始时的降级计数快照，结束后读差值判断本 turn 是否降级。
        let failed_over_before = self.failed_over_snapshot();
        // 阶段 29：turn 边界清零 user_overrode_model 标志——本 turn 内若用户
        // 执行了 /model 切换，set_model_override 会置位；采集层读它填 sample。
        self.user_overrode_model = false;
        let model_used = self
            .model_override
            .clone()
            .unwrap_or_else(|| self.provider.name().to_string());

        // 遥测基线：turn 时长与工具数增量（含失败/取消；capability_log 同位
        // 但无条件，未启用时 no-op）。
        let turn_started = std::time::Instant::now();
        let tools_before = self.total_tool_calls;

        let result = crate::SESSION_ID
            .scope(session_id, self.run_inner_opt(input, pre_pushed))
            .await;

        crate::telemetry::record_turn(
            if result.is_ok() {
                "success"
            } else if matches!(result, Err(crate::error::CoreError::Cancelled)) {
                "cancelled"
            } else {
                "error"
            },
            u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
            self.total_rounds.saturating_sub(rounds_before),
            self.total_tool_calls.saturating_sub(tools_before),
        );

        // ── cache 预热([agent].cache_warming,默认关)──
        // 成功 turn 结束后,空闲期间周期性续命前缀缓存。快照在此刻取
        // (turn 已结束、session 稳定);extended thinking 开启时跳过
        // (thinking 参数影响缓存键且 thinking 输出按 budget 计费,预热
        // 会很贵——后续切片解决)。
        if result.is_ok()
            && self.config.cache_warming
            && self.reasoning_effort.is_none()
            && self.last_prompt_tokens >= cache_warming::MIN_WARMABLE_PROMPT_TOKENS
        {
            let provider = std::sync::Arc::clone(&self.provider);
            let messages = self.session.messages_arc();
            let tools = self.tools_snapshot();
            let model = self.model_override.clone();
            let generation = std::sync::Arc::clone(&self.turn_generation);
            let my_generation = generation.load(std::sync::atomic::Ordering::Relaxed);
            let cancel = self.cancel.clone();
            tokio::spawn(async move {
                cache_warming::run_warming(
                    cache_warming::WarmingInputs {
                        provider,
                        messages,
                        tools,
                        model,
                        generation,
                        my_generation,
                        cancel,
                    },
                    cache_warming::WARM_INTERVAL,
                    cache_warming::MAX_WARM_ROUNDS,
                )
                .await;
            });
        }

        // ── 能力数据采集（阶段 15）──
        // turn 结束后写一条 CapabilitySample（任务要求 + 实际结果）。
        // 静默写：采集失败只 warn，绝不阻断主流程。
        // 只在配置了 capability_log handle 时采集。
        if let Some(log) = self.capability_log.clone() {
            let rounds_this_turn = self.total_rounds.saturating_sub(rounds_before);
            let success = result.is_ok();
            // 从结果错误里提取分类（只有 is_capability_issue 才记 capability_error，
            // 瞬态错误记 transient_error——防误杀）。
            let (cap_err, transient_err) = match &result {
                Ok(_) => (None, None),
                Err(e) => {
                    // QuotaExceeded 是 quota_log 检测到超配额（含 429 窗口耗尽，
                    // 如商汤 1500 次/5h）。它不是 provider 错误（provider_kind()
                    // 返回 None），但语义上等同于 RateLimited——记为 transient_error，
                    // 不计能力统计（防误杀：窗口刷新后恢复）。
                    if matches!(e, crate::error::CoreError::QuotaExceeded) {
                        (None, Some(crate::error::ProviderErrorKind::RateLimited))
                    } else {
                        let kind = e
                            .provider_kind()
                            .unwrap_or(crate::error::ProviderErrorKind::Unknown);
                        if kind.is_capability_issue() {
                            (Some(kind), None)
                        } else if kind.is_retryable() {
                            (None, Some(kind))
                        } else {
                            (None, None)
                        }
                    }
                }
            };
            // 粗估本次 turn 消耗的 token（用计数器增量近似）。
            let total_tokens = self.total_prompt_tokens + self.total_completion_tokens;

            // ── 阶段 27：从 turn 内真实 input 推断 requirements ──
            // 此前全填默认值，校准不准（难度/能力要求全是 Standard/false）。
            // 现在用 infer_requirements(input, attachments, session_tokens) 真实推断，
            // 让校准能基于真实的难度分布 + 能力要求统计。
            let session_messages = self.session.messages_arc();
            let attachments: Vec<crate::message::Attachment> = session_messages
                .iter()
                .rev()
                .find(|m| m.role == crate::message::Role::User)
                .map(|m| m.attachments.clone())
                .unwrap_or_default();
            let session_tokens =
                crate::provider_fallback::FallbackProvider::estimate_session_tokens(
                    &session_messages,
                );
            let req =
                crate::capability_router::infer_requirements(input, &attachments, session_tokens);

            let sample = crate::capability_log::CapabilitySample {
                ts: chrono::Utc::now(),
                model: model_used,
                requirements: crate::capability_log::TaskRequirementsSnapshot {
                    vision_required: req.hard.vision,
                    tool_use_required: req.hard.tool_use,
                    reasoning_required: req.hard.reasoning,
                    audio_required: req.hard.audio,
                    long_context_required: req.hard.long_context,
                    difficulty: req.difficulty,
                    min_context: req.min_context,
                    desired_strengths: req.desired_strengths,
                },
                outcome: crate::capability_log::CapabilityOutcome {
                    success,
                    capability_error: cap_err,
                    transient_error: transient_err,
                    rounds: rounds_this_turn,
                    total_tokens,
                    user_overrode_model: self.user_overrode_model, // 阶段29：/model 置位
                    failed_over: self.failed_over_snapshot() > failed_over_before, // 阶段28：降级计数差值
                    // 阶段 34：用户后续动作——对比 last_prompt 判断 Retry
                    user_followup: match self.last_prompt.as_deref() {
                        Some(prev) if prompts_similar(prev, input) => {
                            Some(crate::capability_log::UserFollowup::Retry)
                        }
                        _ => None, // 首次 turn 或正常继续——None（无法判断 Abandoned）
                    },
                },
            };
            log.append_quiet(&sample);

            // 阶段 34：更新 last_prompt 供下一 turn 判断 Retry
            self.last_prompt = Some(input.to_string());

            // ── 阶段 21：按 N 次 turn 触发一次自动校准 ──
            // 避免每个 turn 都跑 recalibrate（读全量 log + 写 preset_overrides
            // 有 I/O 开销）。每 20 个 turn 触发一次，幂等（基于全量样本重算）。
            // 校准失败只 warn，绝不阻断主流程。
            self.total_turns = self.total_turns.saturating_add(1);
            if self.capabilities_config.calibration_enabled && self.total_turns.is_multiple_of(20) {
                if let Some(log_path) = crate::capability_log::CapabilityLog::default_path() {
                    let min_samples = self.capabilities_config.calibration_min_samples;
                    // 后台跑校准——不阻塞当前 turn 返回。校准是全量读 JSONL +
                    // 写回 preset_overrides 的同步重 I/O，必须用 spawn_blocking
                    // 推到阻塞线程池，tokio::spawn 会卡住异步 worker。
                    // fire-and-forget，校准本身的错误只 log。
                    let log_path = log_path.clone();
                    tokio::task::spawn_blocking(move || {
                        match crate::capability_log::run_auto_calibration(&log_path, min_samples) {
                            Ok(n) if n > 0 => {
                                tracing::info!(patches_applied = n, "后台自动校准完成");
                            }
                            Ok(_) => {}
                            Err(e) => {
                                tracing::warn!(error = %e, "后台自动校准失败（不影响主流程）");
                            }
                        }
                    });
                }
            }

            // ── 阶段 22：周期性能力升级探测 ──
            // 比 校准（20 turn）更低频：每 100 turn 触发一次 probe_capability_upgrade。
            // 原因：探测要真实调用模型 API（消耗 token/配额），频率太高会吃配额。
            // 只对"被翻转成 false 且 RuntimeVerified"的能力位重发探针——
            // 检测供应商是否升级了模型（如 glm-4 突然支持 vision）。
            // 探测在后台 spawn，不阻塞当前 turn；失败只 warn。
            if self.capabilities_config.router_enabled && self.total_turns.is_multiple_of(100) {
                let provider = std::sync::Arc::clone(&self.provider);
                let mut candidates = self.capability_candidates.clone();
                // 探测消耗付费 API 调用；会话取消后必须停止，
                // 否则 shutdown 后还在烧配额。
                let session_cancel = self.cancel.clone();
                tokio::spawn(async move {
                    let mut total_upgraded = 0usize;
                    for (name, caps) in candidates.iter_mut() {
                        if session_cancel.is_cancelled() {
                            break;
                        }
                        // probe_capability_upgrade 需要 &dyn Provider，但 Agent 持有的
                        // 是 FallbackProvider（对外是首选名）。这里只对首选模型探测——
                        // 候选列表里的其他模型没有独立 provider 句柄，跳过。
                        // （完整多模型探测留给阶段后续，当前只探测首选。）
                        if name != provider.name() {
                            continue;
                        }
                        let probe = crate::capability_probe::probe_capability_upgrade(
                            provider.as_ref(),
                            caps,
                            &session_cancel,
                        );
                        let outcome = tokio::select! {
                            outcome = probe => outcome,
                            () = session_cancel.cancelled() => break,
                        };
                        match outcome {
                            Ok(n) => total_upgraded += n,
                            Err(e) => {
                                tracing::warn!(
                                    model = %name,
                                    error = %e,
                                    "能力升级探测失败（不影响主流程）"
                                );
                            }
                        }
                    }
                    if total_upgraded > 0 && !session_cancel.is_cancelled() {
                        tracing::info!(
                            upgraded = total_upgraded,
                            "后台能力升级探测完成，部分能力位可能已恢复"
                        );
                        // 把探测后的能力卡写回 preset_overrides，让恢复生效。
                        // 读改写是同步 JSON 文件 I/O，放 spawn_blocking。
                        let result = tokio::task::spawn_blocking(move || {
                            let mut overrides = crate::capabilities::preset_overrides_path()
                                .and_then(|p| std::fs::read_to_string(&p).ok())
                                .and_then(|s| {
                                    serde_json::from_str::<crate::capabilities::PresetOverrides>(&s)
                                        .ok()
                                })
                                .unwrap_or_default();
                            for (name, caps) in &candidates {
                                overrides.overrides.insert(name.clone(), caps.clone());
                            }
                            overrides.source = "capability_upgrade_probe".into();
                            overrides.updated_at = Some(chrono::Utc::now());
                            crate::capabilities::save_preset_overrides(&overrides)
                        })
                        .await;
                        if let Err(e) = result.unwrap_or_else(|je| Err(format!("join error: {je}")))
                        {
                            tracing::warn!(error = %e, "能力升级探测：写 preset_overrides 失败");
                        }
                    }
                });
            }
        }

        // 本 turn 排队的 quota/capability 日志（异步 log batcher）落盘后再
        // 返回——调用方在 run() 返回后即可读到日志，语义同旧的同步 append。
        crate::log_batch::flush().await;

        result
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
                if has_build_failure_signal(&msg.content) {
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
        } else if let Some(hint) = crate::dtframe::verify_hint(&self.files_edited_this_turn) {
            // dt_frame 的陷阱不在编译期（static/* 编译期嵌入、SQL 种子只在空库写入），
            // 通用的“跑一下构建”提示会让模型以为改了没生效。
            hint
        } else {
            format!(
                "[SYSTEM: You edited {files}. Before finishing, verify your changes work. \
                 Run the project's build/check/compile command to catch errors. \
                 Do NOT start any long-running process that does not exit on its own. \
                 If you find errors, fix them now.]"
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

    /// 当前 turn 可用的系统验证命令：显式配置优先，否则按工作区推断。
    /// 推断基于进程当前工作目录（与 bash 工具一致，change_dir 切换后即生效）。
    fn current_verify_command(&self) -> Option<String> {
        if !self.config.verify.commands.is_empty() {
            return Some(self.config.verify.commands.join(" && "));
        }
        let cwd = std::env::current_dir().ok()?;
        crate::system_verify::infer_verify_command(&cwd)
    }

    /// 把系统验证结果注入会话（transient，不持久化，同 verify nudge）。
    /// 失败时输出尾部回灌给模型驱动修复；通过时让模型收尾总结。
    fn inject_verify_result(&mut self, passed: bool, command: &str, tail: &str) {
        let msg = if passed {
            format!(
                "[SYSTEM: Automated verification PASSED (`{command}`). \
                 Summarize the result for the user and finish.]"
            )
        } else {
            let tail = if tail.trim().is_empty() {
                "(no output)".to_string()
            } else {
                tail.trim().to_string()
            };
            format!(
                "[SYSTEM: Automated verification FAILED (`{command}`). \
                 Output (truncated):\n{tail}\n\
                 Fix the errors, then continue. Verification will re-run \
                 automatically when you finish — do not claim success until \
                 it passes.]"
            )
        };
        tracing::info!(passed, command = %command, "system verify result injected");
        // transient steering message，仅对下一轮 LLM 可见（对标 nudge 不落库）。
        self.session.push(Message::user(&msg));
    }

    /// 达到验证轮次上限后注入"停止修复、如实报告"指令（每 turn 只注一次）。
    fn inject_verify_give_up(&mut self) {
        let rounds = self.config.verify.max_rounds;
        let msg = format!(
            "[SYSTEM: Automated verification is still failing after {rounds} \
             attempts. Stop fixing now and clearly report the failure to the \
             user — do not claim the task is complete.]"
        );
        tracing::warn!(rounds, "system verify gave up after max rounds");
        self.session.push(Message::user(&msg));
        self.verify_giveup_injected = true;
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

    /// 当前生效的系统提示词（`set_system_prompt` 的对称读取；serve 侧
    /// plan→build 还原与幂等判断用，评审 C2②）。
    #[must_use]
    pub fn system_prompt(&self) -> &str {
        &self.config.system_prompt
    }

    /// 覆盖单轮最大步数（池内 agent 的 subagent preset 用；0 = 不限）。
    pub fn set_max_steps(&mut self, max_steps: u32) {
        self.config.max_steps = max_steps;
    }

    /// Get a reference to the session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// 阶段 38：push 一条带附件的 user 消息进 session（供 `run_with_attachments` 前置调用）。
    /// `pre_pushed=true` 的 run 路径会跳过重复 push，直接进入 agent loop。
    pub fn push_user_message(&mut self, msg: crate::message::Message) {
        self.persist_message(&msg);
        self.session.push(msg);
    }

    /// Get the session ID.
    #[must_use]
    pub fn session_id(&self) -> &str {
        &self.config.session_id
    }

    /// Set the session ID (used by `/new` to start a fresh persisted
    /// conversation). Tools read it via the `SESSION_ID` task_local that
    /// `run()` installs around every turn — no process-global env var.
    pub fn set_session_id(&mut self, id: String) {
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

    /// Replace the in-memory conversation with persisted messages that the
    /// caller already loaded (e.g. off the async runtime via `spawn_blocking`).
    /// System rows are dropped and the configured system prompt is re-injected.
    pub fn install_session_messages(&mut self, messages: impl IntoIterator<Item = Message>) {
        let system = self.config.system_prompt.clone();
        self.session.clear();
        self.session.push(Message::system(&system));
        for m in messages {
            if m.role != crate::message::Role::System {
                self.session.push(m);
            }
        }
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
        let tokens_before = (self.last_prompt_tokens > 0).then_some(self.last_prompt_tokens);
        crate::compaction::compact_with_session_id(
            &mut self.session,
            &*self.provider,
            &config,
            Some(&self.config.session_id),
            tokens_before,
            &self.cancel,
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
    /// 投影同时落盘（见 `apply_plan` 文档），故为 async——含 batcher 屏障。
    pub async fn compact_apply(
        &mut self,
        plan: &crate::compaction::CompactionPlan,
        summary: String,
    ) -> u32 {
        let sid = if self.config.session_id.is_empty() {
            None
        } else {
            Some(self.config.session_id.as_str())
        };
        let tokens_before = (self.last_prompt_tokens > 0).then_some(self.last_prompt_tokens);
        crate::compaction::apply_plan(&mut self.session, plan, summary, sid, tokens_before).await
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

/// 构建失败信号检测。`should_verify` 每步都会调用，工具输出可能达数十 KB；
/// 纯 ASCII 输出走字节级大小写不敏感匹配，避免整串 `to_lowercase()` 的复制。
/// 非 ASCII 输出保留原来的 Unicode 小写语义（如 U+212A 小写为 `k`）作为回退。
fn has_build_failure_signal(content: &str) -> bool {
    const SIGNALS: [&str; 7] = [
        "build failed",
        "error[",
        "error[e",
        "compilation failed",
        "cargo build failed",
        "make: *** [",
        "task failed with exit",
    ];
    if content.is_ascii() {
        let hay = content.as_bytes();
        return SIGNALS.iter().any(|sig| {
            let needle = sig.as_bytes();
            hay.len() >= needle.len()
                && hay
                    .windows(needle.len())
                    .any(|w| w.eq_ignore_ascii_case(needle))
        });
    }
    let lower = content.to_lowercase();
    SIGNALS.iter().any(|sig| lower.contains(sig))
}

/// 阶段 34：判断两个 prompt 是否"高度相似"（用户重试同一任务）。
///
/// 启发式：归一化（小写 + 去 whitespace + 去标点）后，若完全相同或一方是另一方
/// 的前缀（用户微调重试），判为相似。用于 `user_followup = Retry` 检测。
fn prompts_similar(a: &str, b: &str) -> bool {
    fn normalize(s: &str) -> String {
        s.to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
    let na = normalize(a);
    let nb = normalize(b);
    if na == nb {
        return true;
    }
    // 一方是另一方前缀（用户微调重试，如加了"再试一次"）
    na.starts_with(&nb) || nb.starts_with(&na)
}
