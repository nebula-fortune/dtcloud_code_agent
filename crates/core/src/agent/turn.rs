//! The agent turn: the main loop that drives provider → tool calls → ... → finish.
//!
//! Single entry point: [`Agent::run`] (which scopes `Agent::run_inner_opt` under
//! the `SESSION_ID` task-local so concurrent agents in serve/feishu don't
//! see each other's session ids). This file is the per-turn state machine:
//!
//! 1. Push the user message, gate it through `UserPromptSubmit` hooks.
//! 2. Loop: build a `Request`, stream from the provider, dispatch tool
//!    calls, post-process tool results via `truncate::post_process_tool_results`.
//! 3. On empty-tool round, inject the verify nudge (when files were
//!    edited) and the auto-mode self-eval prompt, then return.
//!
//! The methods it calls (`drain_stream`, `handle_tool_calls`, `maybe_compact`,
//! `execute_subagent`) all live in `dispatch.rs` / `subagent.rs` — `turn.rs`
//! is the orchestrator, not the executor.

use super::Agent;
use super::StreamEvent;
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::Request;

impl Agent {
    /// 每轮 agent 循环的实现：`pre_pushed=true` 时跳过 user 消息构造+push
    /// （调用方已 push 了带附件的消息）。
    pub(crate) async fn run_inner_opt(&mut self, input: &str, pre_pushed: bool) -> Result<()> {
        let (rounds_before, tools_before, prompt_before, completion_before, cached_before) =
            self.session_stats();
        let turn_started = std::time::Instant::now();
        if pre_pushed {
            // 调用方（run_with_attachments）已 push 了带附件的 user 消息——
            // 跳过构造+hook gate+push，直接进入 agent loop。
            // 但仍需处理 hook 的注入/拦截（附件场景也该尊重 hook）。
            if let Some(exe) = &self.hook_executor {
                let cwd = std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let ctx =
                    crate::hook::HookContext::for_prompt(input, &self.config.session_id, &cwd);
                match exe.run_user_prompt_submit(&ctx).await {
                    crate::hook::UserPromptHookResult::Block(reason) => {
                        return Err(CoreError::ToolError(format!(
                            "User prompt blocked by hook: {reason}"
                        )));
                    }
                    crate::hook::UserPromptHookResult::Inject(extra) if !extra.is_empty() => {
                        // 注入内容追加到最后一条 user 消息（已 push 的带附件消息）
                        if let Some(last) = self.session.messages_mut().last_mut() {
                            if last.role == crate::message::Role::User {
                                last.content.push_str("\n\n---\n\n");
                                last.content.push_str(&extra);
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Per-user-message boundary: clear loop guard（与正常路径一致）
            self.loop_guard.clear();
            // 声明式自定义代理的工具子集在此重灌（None = 不限制）。
            self.active_skill_acl = self.allowed_tools.clone();
            self.files_edited_this_turn.clear();
            self.commands_executed_this_turn.clear();
            self.verify_injected = false;
            self.auto_eval_injected = false;
            // 与正常路径对齐：系统级验证闭环按 turn 重置，否则重跑
            // （重新生成/附件重放）会继承上一轮的验证结论。
            self.system_verify_rounds = 0;
            self.system_verify_passed = false;
            self.verify_giveup_injected = false;
            self.runaway_detector.reset();
            self.truncation_retries = 0;
        } else {
            let mut user_msg = Message::user(input);
            // ── UserPromptSubmit hook gate ──
            // Allows hooks bound to `user_prompt_submit` to inject context, block
            // the prompt, or warn before the message reaches the LLM.
            if let Some(exe) = &self.hook_executor {
                let cwd = std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                let ctx =
                    crate::hook::HookContext::for_prompt(input, &self.config.session_id, &cwd);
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
            self.persist_message(&user_msg);
            self.session.push(user_msg);
            // Per-user-message boundary: clear the cross-batch loop guard window
            // so repeats from the prior turn don't bleed into this one.
            self.loop_guard.clear();
            // Per-skill tool ACL is also per-turn: clear so the prior turn's
            // active skill whitelist doesn't bleed into this one (对标参仓 turn
            // runner `allowed_tools` being per-turn, not session-global).
            // 声明式自定义代理的工具子集在此重灌（覆盖 skill ACL；None = 不限制）。
            self.active_skill_acl = self.allowed_tools.clone();
            // Per-turn edited-files tracker and verify-injected flag: clear so
            // edits / verify nudges from the prior turn don't bleed into this one
            // (对标参仓 `files_edited_this_turn` / `verify_injected` clear at
            // turn boundary).
            self.files_edited_this_turn.clear();
            self.commands_executed_this_turn.clear();
            self.verify_injected = false;
            self.auto_eval_injected = false;
            // 系统级验证闭环同样按 turn 重置，避免上一轮的结果污染本轮。
            self.system_verify_rounds = 0;
            self.system_verify_passed = false;
            self.verify_giveup_injected = false;
            // Per-turn boundary: reset the runaway detector so
            // autoregressive-repeats from the prior turn don't bleed in.
            self.runaway_detector.reset();
            // 截断续跑计数同样按 turn 清零，不跨用户消息累积。
            self.truncation_retries = 0;
        }
        let mut step = 0u32;

        // ── 记录 pending turn（中断/取消后供恢复提示）──
        // 低频单条 SQLite upsert，spawn_blocking 隔离异步 worker；
        // 写失败只 warn（不影响 turn 主流程）。
        if !self.config.session_id.is_empty() {
            let session_id = self.config.session_id.clone();
            let input_snapshot = input.chars().take(200).collect::<String>();
            let started_at = chrono::Utc::now().to_rfc3339();
            if let Err(e) = tokio::task::spawn_blocking(move || {
                crate::session_store::mark_turn_pending(&session_id, &input_snapshot, &started_at)
            })
            .await
            {
                tracing::warn!(error = %e, "mark_turn_pending join failed");
            }
        }

        loop {
            if self.cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }
            if self.config.max_steps > 0 && step >= self.config.max_steps {
                return Err(CoreError::MaxStepsExceeded);
            }
            step += 1;

            // ── 模型路由：能力漏斗（阶段14）优先，否则旧 model_routing ──
            // On the first LLM round of each turn, auto-select the best model.
            // 能力漏斗路由（vision/tool_use/long_context 硬门控 + 擅长打分 +
            // 难度匹配）优先；未启用时回退到旧的 plan/code/review 关键词分类。
            // 注意：step 在上方已自增，首轮为 1（不是 0），故这里判 step == 1，
            // 否则整块路由永远不执行（历史 bug：写成 step == 0）。
            if step == 1 && self.model_override.is_none() {
                // 尝试能力漏斗路由（需 router_enabled + 有候选能力卡）
                let routed_via_capability = if self.capabilities_config.router_enabled
                    && !self.capability_candidates.is_empty()
                {
                    // 取一次消息 Arc 供两处复用（推断附件 + 估算 token），
                    // 避免此前每轮两次 messages_arc()+iter() 的重复遍历。
                    let msgs = self.session.messages_arc();
                    // 从会话消息推断附件（最近一条 user 消息的 attachments）
                    let attachments: Vec<crate::message::Attachment> = msgs
                        .iter()
                        .rev()
                        .find(|m| m.role == crate::message::Role::User)
                        .map(|m| m.attachments.clone())
                        .unwrap_or_default();
                    // 粗估当前会话 token 数（用于 long_context 门控）
                    let session_tokens =
                        crate::provider_fallback::FallbackProvider::estimate_session_tokens(&msgs);
                    // 借候选能力卡给路由器
                    let refs: Vec<(&str, &crate::capabilities::ModelCapabilities)> = self
                        .capability_candidates
                        .iter()
                        .map(|(n, c)| (n.as_str(), c))
                        .collect();
                    match crate::capability_router::route(
                        &refs,
                        input,
                        &attachments,
                        session_tokens,
                    ) {
                        Some((model_name, caps)) => {
                            tracing::info!(
                                routed_to = %model_name,
                                "能力漏斗路由选中模型"
                            );
                            self.model_override = Some(model_name.to_string());
                            // ── 阶段 46：路由结果提示 ──
                            // 让"自动选模型"这件事可感知：流式宿主走 StreamEvent::Routed，
                            // 非流式（REPL/--simple）直接打印灰色提示。
                            // 只在路由选中且 router_enabled 时显示（默认 provider 不刷屏）。
                            let tier = caps.max_tier.to_string();
                            // 附件/上下文门控命中判断（vision/audio/long_context 任一要求）
                            let gate = attachments.iter().any(|a| a.is_image() || a.is_audio())
                                || session_tokens > 100_000;
                            self.emit(StreamEvent::Routed {
                                to: model_name.to_string(),
                                tier: tier.clone(),
                                gate,
                            });
                            if self.chunk_tx.is_none() {
                                let gate_tag = if gate { "（门控）" } else { "" };
                                eprintln!("\x1b[2m🎯 路由: {tier} → {model_name}{gate_tag}\x1b[0m");
                            }
                            true
                        }
                        None => {
                            // 无模型满足能力要求（如发图片但没配 vision 模型）——
                            // 不设 model_override，用默认 provider 跑，让错误自然冒出。
                            tracing::warn!("能力漏斗：无模型满足任务能力要求，用默认 provider");
                            false
                        }
                    }
                } else {
                    false
                };

                // 能力漏斗未启用或未命中 → 回退到旧的 model_routing
                if !routed_via_capability && self.routing_config.enabled {
                    let quota_check = |model: &str| -> bool {
                        if let Some(ref enforcer) = self.quota_enforcer {
                            let candidate_enforcer = crate::quota_log::QuotaEnforcer::new(
                                enforcer.config().clone(),
                                enforcer.log().clone(),
                                model,
                            );
                            candidate_enforcer.is_over_quota()
                        } else {
                            false
                        }
                    };
                    if let Some(routed_model) = crate::model_routing::route_model_quota_aware(
                        &self.routing_config,
                        input,
                        quota_check,
                    ) {
                        self.model_override = Some(routed_model);
                    }
                }
            }

            // Capture the current registry version for stale-rejection.
            // If a tool is registered/unregistered between now and when the
            // model's tool call arrives, the tool schemas the model saw no
            // longer match the registry — the call gets rejected as stale.
            let version = self.tool_registry.version();
            self.captured_registry_version
                .store(version.0, std::sync::atomic::Ordering::Relaxed);

            // ── MCP 按需披露：已启用工具的 schema 追加到 registry schemas ──
            // 披露开启时 MCP 工具不在 registry（目录折叠），启用集由模型经
            // `mcp_tools` enable 增长。启用集为空时直接复用 registry 的缓存
            // 快照（Arc 零拷贝），非空才 clone 合并——启用集小且低频变更，
            // 每轮合并的成本远低于缓存同步的复杂度。
            let tools = self.tools_snapshot();

            let request = Request {
                messages: self.session.messages_arc(),
                tools,
                model: self.model_override.clone(),
                reasoning_effort: self.reasoning_effort,
                max_tokens: None,
            };

            let mut rx = self.provider.stream(request, self.cancel.clone()).await?;
            self.total_rounds = self.total_rounds.saturating_add(1);

            // ── 阶段 45：降级实时提示 ──
            // 流建立成功后，读取 FallbackProvider 记录的最近一次降级信息
            // （take 语义），有则 emit StreamEvent::Failover 供 REPL/serve/TUI
            // 展示"换了模型 + 为什么换"，消除静默降级的困惑。
            if let Some(info) = self.provider.take_last_failover() {
                // 提前取出字段（emit 和 eprintln 都要用，避免 move 冲突）
                let from = info.from.clone();
                let to = info.to.clone();
                let reason = info.reason.to_string();
                // 中文原因（emit 前算好——reason 随后会被 move 进事件）
                let reason_cn = crate::provider_error_classify::failover_reason_cn(&reason);
                // 流式宿主（serve/WebUI，chunk_tx 已设置）→ 走 StreamEvent
                self.emit(StreamEvent::Failover {
                    from: info.from,
                    to: info.to,
                    reason,
                });
                // 非流式宿主（REPL/--simple，chunk_tx 为 None）→ 直接打印黄色提示，
                // 否则 emit 是 no-op，用户看不到降级。
                if self.chunk_tx.is_none() {
                    eprintln!("\x1b[33m⚠️ {from} 失败（{reason_cn}），已切换到 {to}\x1b[0m");
                }
            }

            let (mut text, tool_calls, truncated) = self.drain_stream(&mut rx).await?;
            // drain_stream 内的 quota append 走异步 log batcher；下面的
            // QuotaEnforcer 把 usage.jsonl 当唯一事实源，检查前必须先
            // flush，保证本轮 entry 已落盘（语义同旧的同步 append）。
            crate::log_batch::flush().await;
            if self
                .quota_enforcer
                .as_ref()
                .is_some_and(crate::quota_log::QuotaEnforcer::is_over_quota)
            {
                let warning = "quota exceeded for this window; continuing would exceed user's configured limit";
                self.emit(StreamEvent::TextDelta(warning.to_string()));
                let msg = Message::assistant(warning);
                self.persist_message(&msg);
                self.session.push(msg);
                return Err(CoreError::QuotaExceeded);
            }
            if self.chunk_tx.is_none() {
                eprintln!();
            }

            // Goal token 预算闸门（batch13）：只在本轮仍带工具调用时检查——
            // 最终答复后 turn 即将结束，此刻报错只会把正常收尾误判为失败；
            // turn 边界的累计与 Paused 转换由 coordinator 统一处理。
            //
            // 越界后的工具调用一律不执行（再跑只会多花 token），但必须给每个
            // 调用补一条合成 Tool 结果：带 tool_calls 的 assistant 消息后面
            // 必须紧跟对应的 Tool 消息，否则下一次 provider 调用会被拒收
            // （Anthropic / OpenAI 都强制这一顺序），而悬空调用没有修复机制。
            // 首次越界 → 补结果 + 注入收尾 nudge，再给模型一轮；警告后仍在
            // 要工具 → 终止 turn。nudge 沿用下方截断续写的惯例：Message::user、
            // 只进内存会话、不落库。
            if !tool_calls.is_empty() {
                let verdict = self
                    .budget_gate
                    .as_ref()
                    .map(|gate| gate.check(self.token_usage()))
                    .unwrap_or(crate::budget::BudgetCheck::Ok);
                if verdict != crate::budget::BudgetCheck::Ok {
                    let msg = Message::assistant_with_tool_calls(&text, tool_calls.clone());
                    self.persist_message(&msg);
                    self.session.push(msg);
                    for tc in &tool_calls {
                        let notice = "[SYSTEM: tool call NOT executed — the goal token budget \
                                      is exhausted. Do not retry it.";
                        self.emit(StreamEvent::ToolResult {
                            name: tc.name.clone(),
                            id: tc.id.clone(),
                            result: notice.into(),
                            success: false,
                        });
                        let skipped = Message::tool_result(tc.id.clone(), notice, true);
                        self.persist_message(&skipped);
                        self.session.push(skipped);
                    }
                    let headline = if verdict == crate::budget::BudgetCheck::Exceeded {
                        "goal token budget exhausted: wrap-up round still requested tools; \
                         stopping this turn"
                    } else {
                        "goal token budget exhausted: pending tool calls skipped, requesting \
                         wrap-up"
                    };
                    self.emit(StreamEvent::TextDelta(headline.into()));
                    if self.chunk_tx.is_none() {
                        eprintln!("\n\x1b[33m⚠️ {headline}\x1b[0m");
                    }
                    if verdict == crate::budget::BudgetCheck::Exceeded {
                        return Err(CoreError::BudgetExceeded);
                    }
                    self.session.push(Message::user(
                        "[SYSTEM: The goal token budget is exhausted, so the tool calls above \
                         were NOT executed. Do NOT call any more tools. In this final response, \
                         write a SHORT handoff summary of the current state: what was completed, \
                         what is unfinished, and the exact next step. The summary is saved as \
                         the goal's progress checkpoint so the next run can resume from it.]",
                    ));
                    continue;
                }
            }

            self.maybe_compact().await?;

            if tool_calls.is_empty() {
                // ── 预算收尾轮（batch13）──
                // 越界警告之后的第一轮回复不含工具调用 = 软收尾成功：立即结束
                // turn。不进入下面的截断续写 / verify / auto-eval——那些系统注入
                // 的追加轮会继续花 token，而且一旦再要工具就会被闸门判为越界，
                // 把一次成功的收尾变成失败。
                if self
                    .budget_gate
                    .as_ref()
                    .is_some_and(|gate| gate.is_warned())
                {
                    if truncated {
                        text.push_str("\n\n[note: 输出因达到 token 上限被截断]");
                    }
                    let msg = Message::assistant(&text);
                    self.persist_message(&msg);
                    self.session.push(msg);
                    self.emit_turn_summary(
                        turn_started,
                        (
                            rounds_before,
                            tools_before,
                            prompt_before,
                            completion_before,
                            cached_before,
                        ),
                    );
                    self.emit(StreamEvent::Done);
                    self.clear_turn_pending().await;
                    return Ok(());
                }
                // ── Output truncation (OpenAI finish_reason=length /
                // Anthropic stop_reason=max_tokens) ──
                // 部分文本照常保留进历史，注入纠正 nudge 让模型从中断处续写；
                // 上限 2 次，第 3 次仍截断则不再续跑，在最终文本尾部注明后
                // 正常收尾。nudge 只推进内存会话、不持久化（与 verify /
                // auto-eval nudge 一致），且必须用 Message::user 而非
                // Role::System——Claude 的 build_body 会把 system 提到顶层，
                // 破坏 prompt cache。
                if truncated {
                    if self.truncation_retries < 2 {
                        self.truncation_retries += 1;
                        let partial = Message::assistant(&text);
                        self.persist_message(&partial);
                        self.session.push(partial);
                        self.session.push(Message::user(
                            "[SYSTEM: Your previous response was cut off because it hit the \
                             output token limit. Continue from exactly where you left off — do \
                             not repeat the interrupted text and do not restart the answer. \
                             Keep the remainder concise.]",
                        ));
                        continue;
                    }
                    text.push_str("\n\n[note: 输出因达到 token 上限被截断]");
                }
                // ── 系统级验证闭环 ──
                // 模型要结束、但本轮编辑过文件且未跑成功验证（should_verify）时：
                // 1) 若可用系统验证命令 → 系统强制执行（比提示模型自查可靠）：
                //    失败回灌输出让模型修复再验证，轮次上限由 max_rounds 钳制；
                //    通过后让模型收尾总结；达上限后注入"报告失败"并结束。
                // 2) 无验证命令 → 回退到原有提示式 nudge（模型自行验证）。
                if self.should_verify(step) {
                    if self.config.verify.enabled {
                        if self.system_verify_passed {
                            // 已验证通过，本轮是模型的收尾总结——正常结束。
                        } else if self.system_verify_rounds < self.config.verify.max_rounds {
                            if let Some(command) = self.current_verify_command() {
                                self.system_verify_rounds += 1;
                                let timeout = std::time::Duration::from_secs(
                                    self.config.verify.timeout_secs.max(1),
                                );
                                match crate::system_verify::execute_verify_command(
                                    &command, timeout,
                                )
                                .await
                                {
                                    Ok(outcome) => {
                                        if outcome.passed {
                                            self.system_verify_passed = true;
                                        }
                                        if self.chunk_tx.is_none() {
                                            eprintln!(
                                                "\x1b[2m[{}/{}] 系统验证 {}: {}\x1b[0m",
                                                self.system_verify_rounds,
                                                self.config.verify.max_rounds,
                                                if outcome.passed { "通过" } else { "失败" },
                                                command
                                            );
                                        }
                                        self.inject_verify_result(
                                            outcome.passed,
                                            &command,
                                            &outcome.output_tail,
                                        );
                                        continue;
                                    }
                                    Err(e) => {
                                        // 命令无法启动（如推测的运行时缺失）→
                                        // 降级为提示式 nudge，不阻断 turn。
                                        tracing::warn!(
                                            error = %e,
                                            "system verify spawn failed; fallback to nudge"
                                        );
                                        self.inject_verify_prompt();
                                        continue;
                                    }
                                }
                            }
                        } else if !self.verify_giveup_injected {
                            // 已达轮次上限且仍在失败——提醒模型如实报告，随后结束。
                            self.inject_verify_give_up();
                            continue;
                        }
                    } else {
                        // 用户显式禁用系统验证 → 保留原有 nudge 行为。
                        self.inject_verify_prompt();
                        continue;
                    }
                }
                let msg = Message::assistant(&text);
                self.persist_message(&msg);
                self.session.push(msg);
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
                            self.emit_turn_summary(
                                turn_started,
                                (
                                    rounds_before,
                                    tools_before,
                                    prompt_before,
                                    completion_before,
                                    cached_before,
                                ),
                            );
                            self.emit(StreamEvent::Done);
                            self.clear_turn_pending().await;
                            return Ok(());
                        }
                        // NO (or unparseable): model should keep working. Clear
                        // the flag so a subsequent empty round re-evaluates.
                        self.auto_eval_injected = false;
                        // Push the assistant's YES/NO answer to history so the
                        // next round sees the self-assessment in context.
                        let answer_msg = Message::assistant(&text);
                        self.persist_message(&answer_msg);
                        self.session.push(answer_msg);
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
                self.emit_turn_summary(
                    turn_started,
                    (
                        rounds_before,
                        tools_before,
                        prompt_before,
                        completion_before,
                        cached_before,
                    ),
                );
                self.emit(StreamEvent::Done);
                self.clear_turn_pending().await;
                return Ok(());
            }

            let msg = Message::assistant_with_tool_calls(&text, tool_calls.clone());
            self.persist_message(&msg);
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
                // Pre-build the call_id → tool_name map from the ATC
                // message that triggered this round. The old code scanned
                // all session messages (O(n) per round); this is O(k)
                // where k = number of tool calls this round.
                let id_tool_pairs: Vec<(String, String)> = tool_calls
                    .iter()
                    .map(|tc| (tc.id.clone(), tc.name.clone()))
                    .collect();
                // 截短时原文落盘（omp artifact 模式）：目录复用 managed-output
                // 的基底（默认 ~/.dtcloud-code/outputs），truncated 子目录隔离。
                let artifact_dir = self
                    .output_config
                    .output_dir
                    .is_empty()
                    .then(|| std::path::PathBuf::from("outputs"))
                    .or_else(|| {
                        let d = self.output_config.output_dir.clone();
                        (!d.is_empty()).then(|| std::path::PathBuf::from(d))
                    })
                    .map(|base| {
                        crate::tool::resolve_managed_output_base_pub(&base).join("truncated")
                    });
                crate::truncate::post_process_tool_results_with_artifacts(
                    self.session.messages_mut(),
                    tool_calls.len(),
                    current_tool_name,
                    ctx_window,
                    Some(id_tool_pairs),
                    artifact_dir.as_deref(),
                );
            }
            if render {
                eprintln!();
            }
        }
    }

    fn emit_turn_summary(&self, started: std::time::Instant, before: (u32, u32, u32, u32, u32)) {
        let (rounds, tools, prompt, completion, cached) = self.session_stats();
        self.emit(StreamEvent::TurnSummary(super::TurnSummary {
            duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            rounds: rounds.saturating_sub(before.0),
            tool_calls: tools.saturating_sub(before.1),
            prompt_tokens: prompt.saturating_sub(before.2),
            completion_tokens: completion.saturating_sub(before.3),
            cached_tokens: cached.saturating_sub(before.4),
            files_changed: self.files_edited_this_turn.clone(),
            commands: self.commands_executed_this_turn.clone(),
        }));
    }
}
