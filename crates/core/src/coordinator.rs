//! Two-model collaboration: Coordinator runs planner + executor in separate sessions.
//!
//! The planner (low-frequency) inspects files/docs with read-only tools, produces a plan.
//! The executor carries out the plan with full tool access.
//! Sessions never mix, so both stay prefix-cache-stable.

use crate::agent::{Agent, AgentConfig, PermissionGate};
use crate::error::{CoreError, Result};
use crate::goal_judge::{self, GoalJudgement};
use crate::network::NetworkSandbox;
use crate::provider::Provider;
use crate::quota_log::UsageLog;
use crate::sandbox::FileSandbox;
use crate::tool::Registry;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Coordinator configuration.
#[derive(Clone)]
pub struct CoordinatorConfig {
    /// Planner model agent config.
    pub planner_config: AgentConfig,
    /// Executor model agent config.
    pub executor_config: AgentConfig,
    /// Optional permission gate shared by both agents.
    pub permission_gate: Option<Arc<dyn PermissionGate>>,
    /// Optional file sandbox shared by both agents.
    pub sandbox: Option<Arc<dyn FileSandbox>>,
    /// Optional network sandbox shared by both agents.
    pub network_sandbox: Option<Arc<dyn NetworkSandbox>>,
    /// Optional shared usage log. Attached to both the planner and the
    /// executor so `Chunk::Usage` events from either model are appended to
    /// `~/.dtcloud-code/usage.jsonl`. Without this, `--planner` mode would
    /// silently skip quota tracking (Bug C1).
    pub quota_log: Option<Arc<UsageLog>>,
    /// Goal token 预算上限（batch13，`[goal].budget_tokens`）：per-goal 累计
    /// 口径，耗尽软收尾 + Paused + handoff note。`0`（默认）= 不限。
    pub goal_budget_tokens: u64,
}

/// Coordinator: orchestrates two models (planner + executor) for complex tasks.
pub struct Coordinator {
    planner: Agent,
    executor: Agent,
    cancel: CancellationToken,
    /// Optional independent judge model for Goal/Stop verification
    /// (MiMo Goal/Stop Condition). `None` = judge disabled; the agent's own
    /// stop signal is trusted, as before this field existed. When set,
    /// [`run_goal`](Self::run_goal) consults it after each checkpoint and
    /// marks the goal `Done` only on an explicit `satisfied=true` verdict.
    judge_provider: Option<Arc<dyn Provider>>,
    /// Goal token 预算上限（batch13）。0 = 不限。见 [`CoordinatorConfig`]。
    budget_tokens: u64,
    /// Executor 的 provider 句柄，留给预算耗尽时生成 handoff note（batch13
    /// RFC D3）：没配独立 judge 时的生成句柄。Agent 不暴露自己的 provider，
    /// 所以在构造期留一份。
    executor_provider: Arc<dyn Provider>,
}

impl Coordinator {
    /// Create a new coordinator.
    ///
    /// The `permission_gate`, `sandbox` and `network_sandbox` are applied to
    /// BOTH the planner and the executor. Previously these were dropped here,
    /// so `--planner` mode silently bypassed the entire permission/sandbox
    /// layer (the planner has read tools that could read `~/.ssh`, and the
    /// executor could write `/etc/passwd`). The sandbox especially must cover
    /// both: the planner reads files (`check_read`) and the executor writes
    /// them (`check_write`).
    pub fn new(
        planner_provider: Arc<dyn Provider>,
        executor_provider: Arc<dyn Provider>,
        planner_tools: Arc<Registry>,
        executor_tools: Arc<Registry>,
        config: CoordinatorConfig,
    ) -> Self {
        let mut planner = Agent::new(planner_provider, planner_tools, config.planner_config)
            .with_permission_gate_arc(config.permission_gate.clone())
            .with_sandbox(config.sandbox.clone())
            .with_network_sandbox(config.network_sandbox.clone());
        if let Some(log) = config.quota_log.as_ref() {
            planner = planner.with_quota_log(Arc::clone(log));
        }
        let executor_provider_handle = Arc::clone(&executor_provider);
        let mut executor = Agent::new(executor_provider, executor_tools, config.executor_config)
            .with_permission_gate_arc(config.permission_gate)
            .with_sandbox(config.sandbox)
            .with_network_sandbox(config.network_sandbox);
        if let Some(log) = config.quota_log.as_ref() {
            executor = executor.with_quota_log(Arc::clone(log));
        }
        let cancel = CancellationToken::new();

        Self {
            planner,
            executor,
            cancel,
            judge_provider: None,
            budget_tokens: config.goal_budget_tokens,
            executor_provider: executor_provider_handle,
        }
    }

    /// Attach an independent judge model for Goal/Stop verification
    /// (MiMo Goal/Stop Condition). After each `run_goal` turn the judge
    /// evaluates the goal + checkpoint log; only an explicit
    /// `satisfied=true` marks the goal `Done`. Judge failures are
    /// non-fatal (the agent is trusted as fallback).
    #[must_use]
    pub fn with_judge(mut self, judge: Arc<dyn Provider>) -> Self {
        self.judge_provider = Some(judge);
        self
    }

    /// Get the cancellation token.
    #[must_use]
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
    }

    /// 会话链（headless `--session/--continue` + `--planner`）：把既有会话
    /// 历史灌进 planner 与 executor（共享同一 session_id，见 CLI 装配）。
    /// `restore_session` 对空会话 no-op；存储错误向上抛。
    pub fn restore_sessions(&mut self) -> Result<()> {
        self.planner.restore_session()?;
        self.executor.restore_session()
    }

    /// 给 planner 与 executor 挂同一个 StreamEvent 通道（headless 宿主用，
    /// 见 `Agent::swap_chunk_sender` 的直印抑制语义）。两 agent 事件在通道
    /// 上顺序交错——planner 先跑完、executor 后跑，宿主靠 Coordinator 发的
    /// [`StreamEvent::Phase`] 标记分段。返回旧 sender（通常为 None）。
    pub fn swap_chunk_senders(
        &mut self,
        tx: Option<tokio::sync::mpsc::UnboundedSender<crate::agent::StreamEvent>>,
    ) -> (
        Option<tokio::sync::mpsc::UnboundedSender<crate::agent::StreamEvent>>,
        Option<tokio::sync::mpsc::UnboundedSender<crate::agent::StreamEvent>>,
    ) {
        let planner_old = self.planner.swap_chunk_sender(tx.clone());
        let executor_old = self.executor.swap_chunk_sender(tx);
        (planner_old, executor_old)
    }

    /// Run the coordinated two-model loop.
    /// 1. Planner inspects and produces a plan (read-only tools only).
    /// 2. Plan is handed to the executor as structured context.
    /// 3. Executor carries out the plan (full tool set).
    pub async fn run(&mut self, input: &str) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        // Phase 1: Planning.
        // Render phase markers to stderr only when the executor has no stream
        // sender attached (one-shot `run` / `--simple`). In serve/TUI mode the
        // structured StreamEvent channel is the sole output path.
        let render = !self.executor.has_chunk_sender();
        // headless 宿主（run --output-format）靠 Phase 事件区分 planner /
        // executor 的事件段（两 agent 共用同一通道，见 swap_chunk_senders）。
        self.executor.emit(crate::agent::StreamEvent::Phase {
            phase: "plan".into(),
        });
        if render {
            eprintln!("\n\x1b[1;35m◆ Planning phase\x1b[0m");
        }
        let planner_prompt = format!(
            "Analyze the task and create a concise step-by-step plan. \
             Use read-only tools to inspect files and understand the codebase. \
             Do NOT make any changes.\n\nTask: {input}"
        );

        match self.planner.run(&planner_prompt).await {
            Ok(()) => {}
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(e) => {
                tracing::warn!(error = %e, "planner failed, falling back to direct execution");
                // Fall through to executor with original input.
                return self.executor.run(input).await;
            }
        }

        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        // Get the planner's output (last assistant message).
        let plan = self
            .planner
            .session()
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == crate::message::Role::Assistant)
            .map(|m| m.content.clone())
            .unwrap_or_default();

        if plan.is_empty() {
            tracing::warn!("planner produced no output, falling back to direct execution");
            return self.executor.run(input).await;
        }

        // Phase 2: Execution.
        self.executor.emit(crate::agent::StreamEvent::Phase {
            phase: "execute".into(),
        });
        if render {
            eprintln!("\n\x1b[1;35m◆ Execution phase\x1b[0m");
        }
        let executor_prompt = format!(
            "Execute the following plan step by step using the available tools.\n\n\
             Original task: {input}\n\n\
             Plan:\n{plan}\n\n\
             Carry out each step. Report what you did after each step."
        );

        self.executor.run(&executor_prompt).await
    }

    /// Run one planner→executor turn for a **resumable goal**.
    ///
    /// Loads the goal + all prior checkpoints, injects them into the planner so
    /// it picks up where the previous turn stopped, executes the resulting plan,
    /// then persists the executor's final summary as a new checkpoint. This is
    /// the Codex/ZCode/MiMo "Goal Mode" primitive — the goal survives across
    /// turns and process restarts via `crates/core/src/goal.rs`.
    ///
    /// Returns `Ok(())` on completion. The caller decides whether to mark the
    /// goal `Done` (typically after asking the user or a stop-condition judge).
    ///
    /// batch13（`[goal].budget_tokens` > 0 时生效）：入口拦截已耗尽的目标
    /// （[`CoreError::BudgetExceeded`]）；turn 边界把本轮用量累加进 goals.db，
    /// 越界则目标转 Paused 并落 handoff note；executor 工具轮次内的软收尾见
    /// [`crate::budget`]。记账覆盖所有返回路径（含取消、planner 失败回退）。
    pub async fn run_goal(&mut self, goal_id: &str) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        // goals.db 是同步 rusqlite；goal 轮转每回合都要走这里，必须放到
        // spawn_blocking 上，避免阻塞 serve 模式下并发 agent 的 async worker。
        let goal_id_owned = goal_id.to_string();
        let (goal, checkpoints) = tokio::task::spawn_blocking(move || {
            let goal = crate::goal::load_goal(&goal_id_owned);
            let checkpoints = crate::goal::load_checkpoints(&goal_id_owned);
            (goal, checkpoints)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("goal store unavailable: {e}")))?;
        let goal = goal.ok_or_else(|| {
            CoreError::ToolError(format!("goal '{goal_id}' not found in goal store"))
        })?;
        let checkpoints = checkpoints
            .map_err(|e| CoreError::ToolError(format!("failed to load checkpoints: {e}")))?;
        let render = !self.executor.has_chunk_sender();

        // batch13 预算入口拦截（RFC D5）：预算耗尽（且未显式 reset）的目标
        // 不放行新一轮——防手滑继续烧。note 已在暂停时生成，直接展示。
        let budget = self.budget_tokens;
        if budget > 0 && goal.spent_tokens >= budget {
            if let Some(note) = goal.handoff_note.as_deref() {
                if render {
                    eprintln!(
                        "\n\x1b[1;33m⛔ Goal budget exhausted ({} / {budget} tokens). \
                         Paused with handoff note:\n{note}\x1b[0m",
                        goal.spent_tokens
                    );
                }
            } else if render {
                eprintln!(
                    "\n\x1b[1;33m⛔ Goal budget exhausted ({} / {budget} tokens). \
                     Use --budget-reset to resume with a fresh budget.\x1b[0m",
                    goal.spent_tokens
                );
            }
            return Err(CoreError::BudgetExceeded);
        }

        // ── batch13 记账基线 ──
        // `Agent::token_usage` 是进程生命周期累计（`run()` 不重置），落库的
        // 是 turn 前后的差值。快照必须取在任何模型调用之前。
        let usage_before = self.combined_token_usage();
        let goal_context = crate::goal::render_goal_context(&goal, &checkpoints);

        // 执行本体。无论从哪条路径返回——正常收尾、预算终止、用户取消、
        // planner 失败后的直接执行——都落到下面的 turn 边界记账：已花的
        // token 不因早退而漏记。
        let (exec_result, new_checkpoint_summary) = self
            .run_goal_turn(goal_id, &goal, &goal_context, budget, usage_before, render)
            .await;

        // ── batch13 turn 边界记账 + 软着陆（RFC D2.1/D3/D4）──
        let usage_after = self.combined_token_usage();
        // 摘闸门：越界警告只对本 turn 有效，不能泄漏进同一进程的后续 turn。
        self.executor.set_budget_gate(None);
        let delta = usage_after.saturating_sub(usage_before);
        let new_total = if delta == 0 {
            goal.spent_tokens
        } else {
            let spend_goal_id = goal_id.to_string();
            match tokio::task::spawn_blocking(move || {
                crate::goal::add_spent_tokens(&spend_goal_id, delta)
            })
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(format!("join error: {e}"))))
            {
                Ok(total) => total,
                Err(e) => {
                    tracing::warn!(error = %e, "failed to persist goal spend");
                    goal.spent_tokens.saturating_add(delta)
                }
            }
        };

        if budget > 0 && new_total >= budget {
            self.pause_on_budget(
                goal_id,
                budget,
                new_total,
                new_checkpoint_summary.as_deref(),
                render,
            )
            .await;
        }

        exec_result
    }

    /// [`Self::run_goal`] 的执行本体：planner → executor → checkpoint → judge。
    /// 返回 `(turn 结果, 新落库的 checkpoint 摘要)`；预算记账由调用方在 turn
    /// 边界统一做，所以这里可以放心早退。
    async fn run_goal_turn(
        &mut self,
        goal_id: &str,
        goal: &crate::goal::Goal,
        goal_context: &str,
        budget: u64,
        usage_before: u64,
        render: bool,
    ) -> (Result<()>, Option<String>) {
        // 与 run() 同语义：headless 宿主靠 Phase 事件分段（见 swap_chunk_senders）。
        self.executor.emit(crate::agent::StreamEvent::Phase {
            phase: "plan".into(),
        });
        if render {
            eprintln!("\n\x1b[1;35m◆ Goal: planning next step\x1b[0m");
        }

        // Phase 1: planner, primed with the goal + progress log.
        let planner_prompt = format!(
            "{goal_context}\n\n\
             Based on the objective and the progress log above, decide the \
             NEXT concrete steps to make toward the goal. Use read-only tools \
             to inspect the current state. Do NOT redo completed work. Output \
             a concise, actionable plan for the executor."
        );
        match self.planner.run(&planner_prompt).await {
            Ok(()) => {}
            Err(CoreError::Cancelled) => return (Err(CoreError::Cancelled), None),
            Err(e) => {
                tracing::warn!(error = %e, "goal planner failed, falling back to direct execution");
                self.arm_budget_gate(budget, goal.spent_tokens, usage_before);
                return (self.executor.run(goal_context).await, None);
            }
        }

        if self.cancel.is_cancelled() {
            return (Err(CoreError::Cancelled), None);
        }

        let plan = self
            .last_assistant_content(&self.planner)
            .unwrap_or_default();
        if plan.is_empty() {
            tracing::warn!("goal planner produced no output, falling back to direct execution");
            self.arm_budget_gate(budget, goal.spent_tokens, usage_before);
            return (self.executor.run(goal_context).await, None);
        }

        // Phase 2: executor, carrying the plan + goal context.
        self.executor.emit(crate::agent::StreamEvent::Phase {
            phase: "execute".into(),
        });
        if render {
            eprintln!("\n\x1b[1;35m◆ Goal: executing next step\x1b[0m");
        }
        let executor_prompt = format!(
            "{goal_context}\n\n\
             Plan for this turn:\n{plan}\n\n\
             Carry out the plan. After finishing, end with a SHORT summary of \
             what you accomplished this turn (the summary is persisted as the \
             goal's progress checkpoint so the next turn can resume)."
        );
        self.arm_budget_gate(budget, goal.spent_tokens, usage_before);
        let exec_result = self.executor.run(&executor_prompt).await;

        // Persist a checkpoint from the executor's final assistant message,
        // regardless of whether the turn errored — partial progress is still
        // worth recording so a resume doesn't lose it.
        let mut new_checkpoint_summary: Option<String> = None;
        if let Some(summary) = self.last_assistant_content(&self.executor) {
            let trimmed = summary.trim();
            if !trimmed.is_empty() {
                let append_goal_id = goal_id.to_string();
                let append_summary = trimmed.to_string();
                let append_result = tokio::task::spawn_blocking(move || {
                    crate::goal::append_checkpoint(&append_goal_id, &append_summary)
                })
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(format!("join error: {e}"))));
                if let Err(e) = append_result {
                    tracing::warn!(error = %e, "failed to persist goal checkpoint");
                } else {
                    new_checkpoint_summary = Some(trimmed.to_string());
                }
            }
        }

        // Goal/Stop judge (MiMo Goal/Stop Condition): if an independent judge
        // is attached, ask it whether the objective is genuinely met. Only an
        // explicit `satisfied=true` marks the goal Done; any judge failure is
        // non-fatal and falls back to trusting the agent (never blocks a goal
        // from progressing on a transient network/parse error).
        if let Some(judge) = self.judge_provider.clone() {
            if new_checkpoint_summary.is_some() {
                match Self::evaluate_goal(&judge, goal, &self.cancel).await {
                    Ok(GoalJudgement {
                        satisfied: true,
                        reason,
                    }) => {
                        if render {
                            eprintln!(
                                "\n\x1b[1;32m✓ Goal judged COMPLETE: {}\x1b[0m",
                                if reason.is_empty() {
                                    "(no reason given)"
                                } else {
                                    &reason
                                }
                            );
                        }
                        let status_goal_id = goal_id.to_string();
                        let set_result = tokio::task::spawn_blocking(move || {
                            crate::goal::set_goal_status(
                                &status_goal_id,
                                crate::goal::GoalStatus::Done,
                            )
                        })
                        .await;
                        if let Err(e) = set_result.unwrap_or_else(|je| {
                            Err(std::io::Error::other(format!("join error: {je}")))
                        }) {
                            tracing::warn!(error = %e, "failed to mark goal done");
                        }
                        tracing::info!(goal_id, reason, "goal judged complete");
                    }
                    Ok(GoalJudgement {
                        satisfied: false,
                        reason,
                    }) => {
                        if render {
                            eprintln!(
                                "\n\x1b[1;33m⏳ Goal not yet complete: {}\x1b[0m",
                                if reason.is_empty() {
                                    "(no reason given)"
                                } else {
                                    &reason
                                }
                            );
                        }
                    }
                    Err(e) => {
                        // Judge failed: log and surface, but do NOT abort the
                        // turn (the executor's checkpoint is already saved).
                        tracing::warn!(error = %e, "goal judge failed; trusting agent");
                        if render {
                            eprintln!("\n\x1b[1;33m⚠ Goal judge unavailable: {e}\x1b[0m");
                        }
                    }
                }
            }
        }

        (exec_result, new_checkpoint_summary)
    }

    /// planner + executor 的生命周期累计 token（prompt + completion）。
    fn combined_token_usage(&self) -> u64 {
        let (planner_prompt, planner_completion) = self.planner.token_usage();
        let (executor_prompt, executor_completion) = self.executor.token_usage();
        u64::from(planner_prompt)
            + u64::from(planner_completion)
            + u64::from(executor_prompt)
            + u64::from(executor_completion)
    }

    /// 给 executor 挂上本轮的预算闸门（batch13，RFC D2.2）。必须在每次
    /// `executor.run` 之前调用：已花基数 = goals.db 累计 + 本轮到此刻为止
    /// 已花的部分（planner 在前，差值计入）；闸门基线取 executor 当前的
    /// 生命周期读数，避免把之前 turn 的用量重复计入。`budget == 0` 不挂。
    fn arm_budget_gate(&mut self, budget: u64, goal_spent_tokens: u64, usage_before: u64) {
        if budget == 0 {
            self.executor.set_budget_gate(None);
            return;
        }
        let spent_this_turn_so_far = self.combined_token_usage().saturating_sub(usage_before);
        self.executor
            .set_budget_gate(Some(Arc::new(crate::budget::BudgetGate::new(
                budget,
                goal_spent_tokens.saturating_add(spent_this_turn_so_far),
                self.executor.token_usage(),
            ))));
    }

    /// handoff note 的生成句柄（RFC D3「goal_judge 镜像」）：优先独立的
    /// judge（可配成更轻的模型）；没开 judge 时退回 executor 自己的 provider
    /// ——只设了 `budget_tokens` 的用户同样拿到模型生成的 note，而不是永远
    /// 只有机械拼接。
    fn handoff_provider(&self) -> Option<Arc<dyn Provider>> {
        self.judge_provider
            .clone()
            .or_else(|| Some(Arc::clone(&self.executor_provider)))
    }

    /// 预算耗尽的软着陆（RFC D3/D4）：仍 Active 的目标转 Paused 并落
    /// handoff note。judge 刚判 Done 的目标不动——Done 只归 judge。note 的
    /// 模型生成失败（或用户已取消——不再多等一次模型调用）退机械拼接；
    /// note 失败绝不阻塞暂停本身。
    async fn pause_on_budget(
        &self,
        goal_id: &str,
        budget: u64,
        new_total: u64,
        turn_summary: Option<&str>,
        render: bool,
    ) {
        let reload_id = goal_id.to_string();
        let fresh = tokio::task::spawn_blocking(move || {
            let goal = crate::goal::load_goal(&reload_id);
            let checkpoints = goal
                .as_ref()
                .map(|g| crate::goal::load_checkpoints(&g.id))
                .unwrap_or_else(|| Ok(Vec::new()));
            (goal, checkpoints)
        })
        .await
        .unwrap_or_else(|e| (None, Err(std::io::Error::other(format!("join error: {e}")))));
        let (fresh_goal, fresh_checkpoints) = match fresh {
            (Some(goal), Ok(checkpoints)) => (goal, checkpoints),
            (_, Err(e)) => {
                tracing::warn!(error = %e, "budget pause: failed to load checkpoints");
                return;
            }
            (None, _) => {
                tracing::warn!("budget pause: goal vanished from store");
                return;
            }
        };
        if fresh_goal.status != crate::goal::GoalStatus::Active {
            return;
        }

        let note = if self.cancel.is_cancelled() {
            crate::goal_judge::fallback_handoff_note(&fresh_goal, &fresh_checkpoints)
        } else if let Some(provider) = self.handoff_provider() {
            match crate::goal_judge::generate_handoff_note(
                &provider,
                &fresh_goal,
                &fresh_checkpoints,
                turn_summary.unwrap_or(""),
                &self.cancel,
            )
            .await
            {
                Ok(note) => note,
                Err(e) => {
                    tracing::warn!(error = %e, "handoff note generation failed; using mechanical fallback");
                    crate::goal_judge::fallback_handoff_note(&fresh_goal, &fresh_checkpoints)
                }
            }
        } else {
            crate::goal_judge::fallback_handoff_note(&fresh_goal, &fresh_checkpoints)
        };

        let pause_goal_id = goal_id.to_string();
        let note_for_db = note.clone();
        let pause_result = tokio::task::spawn_blocking(move || {
            crate::goal::set_goal_status(&pause_goal_id, crate::goal::GoalStatus::Paused)?;
            crate::goal::set_handoff_note(&pause_goal_id, Some(&note_for_db))
        })
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(format!("join error: {e}"))));
        if let Err(e) = pause_result {
            tracing::warn!(error = %e, "failed to persist goal pause");
        } else if render {
            eprintln!(
                "\n\x1b[1;33m⛔ Goal budget exhausted ({new_total} / {budget} tokens). \
                 Paused with handoff note:\n{note}\x1b[0m"
            );
        }
        tracing::info!(goal_id, spent = new_total, budget, "goal paused on budget");
    }

    /// Run the judge model against a goal's current state. Re-reads the
    /// checkpoints from disk so the just-persisted one is included.
    async fn evaluate_goal(
        judge: &Arc<dyn Provider>,
        goal: &crate::goal::Goal,
        cancel: &CancellationToken,
    ) -> Result<GoalJudgement> {
        let goal_id = goal.id.clone();
        let checkpoints =
            tokio::task::spawn_blocking(move || crate::goal::load_checkpoints(&goal_id))
                .await
                .map_err(|e| CoreError::ToolError(format!("judge: store unavailable: {e}")))?
                .map_err(|e| CoreError::ToolError(format!("judge: load checkpoints: {e}")))?;
        goal_judge::judge_goal_satisfied(judge, goal, &checkpoints, cancel).await
    }

    /// Extract the last assistant message's text from an agent's session.
    fn last_assistant_content(&self, agent: &Agent) -> Option<String> {
        agent
            .session()
            .messages()
            .iter()
            .rev()
            .find(|m| m.role == crate::message::Role::Assistant)
            .map(|m| m.content.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_coordinator_config_debug() {
        let cfg = CoordinatorConfig {
            planner_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 3,
                system_prompt: "plan".into(),
                session_id: "s1".into(),
                max_subagent_depth: 1,
                context_window: 0,
                auto_mode: false,
                cache_warming: false,
                quota: Default::default(),
                guardian: Default::default(),
                verify: Default::default(),
            },
            executor_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 10,
                system_prompt: "exec".into(),
                session_id: "s2".into(),
                max_subagent_depth: 1,
                context_window: 0,
                auto_mode: false,
                cache_warming: false,
                quota: Default::default(),
                guardian: Default::default(),
                verify: Default::default(),
            },
            permission_gate: None,
            sandbox: None,
            network_sandbox: None,
            quota_log: None,
            goal_budget_tokens: 0,
        };
        assert_eq!(cfg.planner_config.session_id, "s1");
        assert_eq!(cfg.executor_config.session_id, "s2");
        assert!(cfg.permission_gate.is_none());
        assert!(cfg.sandbox.is_none());
        assert!(cfg.network_sandbox.is_none());
        assert!(cfg.quota_log.is_none());
    }

    #[test]
    fn test_coordinator_cancel_token() {
        use crate::provider::Provider;
        use crate::tool::Registry;
        use async_trait::async_trait;
        use std::sync::Arc;

        struct DummyProvider;
        #[async_trait]
        impl Provider for DummyProvider {
            fn name(&self) -> &'static str {
                "dummy"
            }
            fn model(&self) -> &'static str {
                "dummy"
            }
            async fn stream(
                &self,
                _req: crate::provider::Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> Result<tokio::sync::mpsc::Receiver<Result<crate::provider::Chunk>>> {
                let (_, rx) = tokio::sync::mpsc::channel(1);
                Ok(rx)
            }
        }

        #[async_trait]
        impl crate::tool::Tool for DummyTool {
            fn name(&self) -> &'static str {
                "dummy"
            }
            fn description(&self) -> &'static str {
                "dummy"
            }
            fn schema(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<String> {
                Ok(String::new())
            }
        }
        struct DummyTool;

        let provider = Arc::new(DummyProvider) as Arc<dyn Provider>;
        let mut reg = Registry::new();
        reg.register(Arc::new(DummyTool));
        let tools = Arc::new(reg);

        let config = CoordinatorConfig {
            planner_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 1,
                system_prompt: "p".into(),
                session_id: "p".into(),
                max_subagent_depth: 1,
                context_window: 0,
                auto_mode: false,
                cache_warming: false,
                quota: Default::default(),
                guardian: Default::default(),
                verify: Default::default(),
            },
            executor_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 1,
                system_prompt: "e".into(),
                session_id: "e".into(),
                max_subagent_depth: 1,
                context_window: 0,
                auto_mode: false,
                cache_warming: false,
                quota: Default::default(),
                guardian: Default::default(),
                verify: Default::default(),
            },
            permission_gate: None,
            sandbox: None,
            network_sandbox: None,
            quota_log: None,
            goal_budget_tokens: 0,
        };

        let coord = Coordinator::new(provider.clone(), provider, tools.clone(), tools, config);
        let token = coord.cancel_token();
        assert!(!token.is_cancelled());
    }

    // ── batch13：goal 预算的端到端行为（真实 coordinator + 真实 Agent turn）──

    /// goal 预算用例的脚本 provider：planner / executor / handoff 共用一个
    /// FIFO，按调用次序回放并记录每个请求。`fail_handoff` 时对 handoff 生成
    /// 请求直接报错，用来走机械兜底 note。
    struct GoalScriptProvider {
        rounds: std::sync::Mutex<std::collections::VecDeque<Vec<crate::provider::Chunk>>>,
        requests: std::sync::Mutex<Vec<crate::provider::Request>>,
        fail_handoff: bool,
    }

    #[async_trait::async_trait]
    impl Provider for GoalScriptProvider {
        fn name(&self) -> &str {
            "goal-scripted"
        }
        fn model(&self) -> &str {
            "goal-scripted-model"
        }
        async fn stream(
            &self,
            request: crate::provider::Request,
            _cancel: CancellationToken,
        ) -> Result<tokio::sync::mpsc::Receiver<Result<crate::provider::Chunk>>> {
            let is_handoff = request
                .messages
                .last()
                .is_some_and(|m| m.content.contains("Write the handoff note now"));
            self.requests.lock().unwrap().push(request);
            if self.fail_handoff && is_handoff {
                return Err(CoreError::ToolError("handoff provider down".into()));
            }
            let round = self
                .rounds
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| vec![crate::provider::Chunk::TextDelta("done".into())]);
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            for chunk in round {
                let _ = tx.send(Ok(chunk)).await;
            }
            drop(tx);
            Ok(rx)
        }
    }

    impl GoalScriptProvider {
        fn new(rounds: Vec<Vec<crate::provider::Chunk>>, fail_handoff: bool) -> Self {
            Self {
                rounds: std::sync::Mutex::new(rounds.into()),
                requests: std::sync::Mutex::new(Vec::new()),
                fail_handoff,
            }
        }

        fn request_count(&self) -> usize {
            self.requests.lock().unwrap().len()
        }
    }

    struct GoalCountingTool(std::sync::atomic::AtomicUsize);

    #[async_trait::async_trait]
    impl crate::tool::Tool for GoalCountingTool {
        fn name(&self) -> &str {
            "count"
        }
        fn description(&self) -> &str {
            "counts executions (goal budget tests)"
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok("ran".into())
        }
    }

    fn goal_usage(prompt: u32, completion: u32) -> crate::provider::Chunk {
        crate::provider::Chunk::Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            cached_tokens: 0,
        }
    }

    fn goal_count_call(id: &str) -> crate::provider::Chunk {
        crate::provider::Chunk::ToolCall(crate::message::ToolCall {
            id: id.into(),
            name: "count".into(),
            arguments: "{}".into(),
        })
    }

    /// planner 与 executor 共用脚本 provider 与工具集；空 session id =
    /// 不落 sessions.db（只有 goals.db 经 `ScopedGoalHome` 隔离）。
    fn goal_coordinator(
        provider: Arc<GoalScriptProvider>,
        tool: Arc<GoalCountingTool>,
        budget: u64,
    ) -> Coordinator {
        let tools = {
            let mut registry = Registry::new();
            registry.register(tool);
            Arc::new(registry)
        };
        let config = CoordinatorConfig {
            planner_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 10,
                ..Default::default()
            },
            executor_config: AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 10,
                ..Default::default()
            },
            permission_gate: None,
            sandbox: None,
            network_sandbox: None,
            quota_log: None,
            goal_budget_tokens: budget,
        };
        Coordinator::new(
            Arc::clone(&provider) as Arc<dyn Provider>,
            provider,
            Arc::clone(&tools),
            tools,
            config,
        )
    }

    /// 主路径全流程：executor 轮次越界 → 软收尾 → 本轮用量（planner +
    /// executor 两轮）落库 → 目标 Paused + 模型生成的 handoff note →
    /// 再次 resume 被入口拦截且不再调用模型 → `--budget-reset` 后放行。
    #[tokio::test]
    async fn budget_turn_pauses_goal_with_a_model_written_handoff_note() {
        let _home = crate::goal::ScopedGoalHome::new("coord-budget-main");
        let goal_id = crate::goal::create_goal("ship the feature").unwrap();
        let model_note = "已完成: step one 的一半\n未完成: 另一半\n下一步: finish\n风险: 无";
        let provider = Arc::new(GoalScriptProvider::new(
            vec![
                // planner
                vec![
                    crate::provider::Chunk::TextDelta("plan: step one".into()),
                    goal_usage(100, 50),
                ],
                // executor 第一轮：150 + 950 = 1100 ≥ 1000 → 软收尾
                vec![
                    crate::provider::Chunk::TextDelta("working".into()),
                    goal_count_call("c1"),
                    goal_usage(700, 250),
                ],
                // executor 收尾轮
                vec![
                    crate::provider::Chunk::TextDelta(
                        "did half of step one; next: finish it".into(),
                    ),
                    goal_usage(800, 100),
                ],
                // handoff note（provider.complete）
                vec![crate::provider::Chunk::TextDelta(model_note.into())],
            ],
            false,
        ));
        let tool = Arc::new(GoalCountingTool(std::sync::atomic::AtomicUsize::new(0)));
        let mut coord = goal_coordinator(Arc::clone(&provider), Arc::clone(&tool), 1_000);

        coord
            .run_goal(&goal_id)
            .await
            .expect("软收尾成功，turn 正常结束");

        // 记账 = planner 150 + executor 950 + 收尾轮 900。
        let goal = crate::goal::load_goal(&goal_id).unwrap();
        assert_eq!(goal.spent_tokens, 2_000);
        assert_eq!(goal.status, crate::goal::GoalStatus::Paused);
        assert_eq!(
            goal.handoff_note.as_deref(),
            Some(model_note),
            "没开 judge 也用 executor 的 provider 生成 note"
        );
        assert_eq!(
            tool.0.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "越界后的工具调用不得执行"
        );
        let checkpoints = crate::goal::load_checkpoints(&goal_id).unwrap();
        assert_eq!(
            checkpoints.last().map(|c| c.summary.as_str()),
            Some("did half of step one; next: finish it"),
            "收尾总结落为 checkpoint"
        );
        assert_eq!(
            provider.request_count(),
            4,
            "planner + executor×2 + handoff"
        );

        // 入口拦截：不再调用任何模型。
        let err = coord
            .run_goal(&goal_id)
            .await
            .expect_err("预算耗尽的目标不放行");
        assert!(matches!(err, CoreError::BudgetExceeded));
        assert_eq!(provider.request_count(), 4, "拦截发生在任何模型调用之前");
        assert_eq!(
            crate::goal::load_goal(&goal_id).unwrap().status,
            crate::goal::GoalStatus::Paused
        );

        // 显式重算后放行。回放脚本已耗尽，补的 "done" 轮不带 Usage →
        // 增量 0 → 不写库、不暂停。
        crate::goal::reset_budget(&goal_id).unwrap();
        coord.run_goal(&goal_id).await.expect("reset 之后放行");
        let goal = crate::goal::load_goal(&goal_id).unwrap();
        assert_eq!(goal.status, crate::goal::GoalStatus::Active);
        assert_eq!(goal.handoff_note, None);
        assert_eq!(goal.spent_tokens, 0, "无用量增量不产生记账");
        assert_eq!(provider.request_count(), 6, "planner + executor 各一轮");
    }

    /// planner 不出文本 → 回退直接执行：这条路径早退于主流程，用量同样
    /// 必须记账（漏记的话反复触发回退就能绕开预算）。handoff 调用失败时
    /// 落机械兜底 note，暂停本身不受影响。
    #[tokio::test]
    async fn budget_spend_is_recorded_on_the_planner_fallback_path() {
        let _home = crate::goal::ScopedGoalHome::new("coord-budget-fallback");
        let goal_id = crate::goal::create_goal("another objective").unwrap();
        let provider = Arc::new(GoalScriptProvider::new(
            vec![
                // planner 只报用量、不出文本 → plan 为空 → 回退
                vec![goal_usage(600, 100)],
                vec![
                    crate::provider::Chunk::TextDelta("did a bit directly".into()),
                    goal_usage(300, 50),
                ],
            ],
            true,
        ));
        let tool = Arc::new(GoalCountingTool(std::sync::atomic::AtomicUsize::new(0)));
        let mut coord = goal_coordinator(Arc::clone(&provider), Arc::clone(&tool), 1_000);

        coord.run_goal(&goal_id).await.expect("直接执行成功");

        let goal = crate::goal::load_goal(&goal_id).unwrap();
        assert_eq!(goal.spent_tokens, 1_050, "回退路径上的用量必须记账");
        assert_eq!(goal.status, crate::goal::GoalStatus::Paused);
        let note = goal.handoff_note.expect("机械兜底 note");
        assert!(
            note.contains("由下一次运行对照目标自行判断"),
            "handoff 调用失败 → 机械拼接：{note}"
        );
        assert_eq!(
            provider.request_count(),
            3,
            "planner、executor、一次失败的 handoff"
        );
    }

    /// 预算之下跑完一轮：记账但不暂停，闸门对流程透明。
    #[tokio::test]
    async fn turn_under_budget_records_spend_without_pausing() {
        let _home = crate::goal::ScopedGoalHome::new("coord-budget-under");
        let goal_id = crate::goal::create_goal("small task").unwrap();
        let provider = Arc::new(GoalScriptProvider::new(
            vec![
                vec![
                    crate::provider::Chunk::TextDelta("plan: one step".into()),
                    goal_usage(100, 20),
                ],
                vec![goal_count_call("c1"), goal_usage(200, 30)],
                vec![
                    crate::provider::Chunk::TextDelta("all done".into()),
                    goal_usage(250, 40),
                ],
            ],
            false,
        ));
        let tool = Arc::new(GoalCountingTool(std::sync::atomic::AtomicUsize::new(0)));
        let mut coord = goal_coordinator(Arc::clone(&provider), Arc::clone(&tool), 1_000);

        coord.run_goal(&goal_id).await.expect("under-budget turn");

        let goal = crate::goal::load_goal(&goal_id).unwrap();
        assert_eq!(goal.spent_tokens, 640);
        assert_eq!(goal.status, crate::goal::GoalStatus::Active);
        assert_eq!(goal.handoff_note, None);
        assert_eq!(
            tool.0.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "预算之内工具照常执行"
        );
        assert_eq!(provider.request_count(), 3, "没有 handoff 调用");

        // 再跑一轮（脚本已耗尽 → 无用量的 done 轮）：累计保留，不被覆盖。
        coord.run_goal(&goal_id).await.expect("second turn");
        assert_eq!(crate::goal::load_goal(&goal_id).unwrap().spent_tokens, 640);
    }
}
