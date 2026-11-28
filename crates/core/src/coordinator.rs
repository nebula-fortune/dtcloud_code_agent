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

        // 软收尾闸门（RFC D2.2/D4）：executor 工具轮次边界查 `spent_before +
        // 本轮实时累计`；planner 是一次性调用不挂。turn 结束后 coordinator
        // 统一把本轮增量落库（单点写）。
        if budget > 0 {
            self.executor
                .set_budget_gate(Some(Arc::new(crate::budget::BudgetGate::new(
                    budget,
                    goal.spent_tokens,
                ))));
        }

        // 本轮增量记账基线：agent 的 token_usage 是进程生命周期累计值，
        // 直接落库会跨 turn 双计——先取快照，turn 边界做差值。
        let usage_before = {
            let (pp, pc) = self.planner.token_usage();
            let (ep, ec) = self.executor.token_usage();
            u64::from(pp) + u64::from(pc) + u64::from(ep) + u64::from(ec)
        };

        let goal_context = crate::goal::render_goal_context(&goal, &checkpoints);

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
            Err(CoreError::Cancelled) => return Err(CoreError::Cancelled),
            Err(e) => {
                tracing::warn!(error = %e, "goal planner failed, falling back to direct execution");
                return self.executor.run(&goal_context).await;
            }
        }

        if self.cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }

        let plan = self
            .last_assistant_content(&self.planner)
            .unwrap_or_default();
        if plan.is_empty() {
            tracing::warn!("goal planner produced no output, falling back to direct execution");
            return self.executor.run(&goal_context).await;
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
                match Self::evaluate_goal(&judge, &goal, &self.cancel).await {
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

        // ── batch13 turn 边界记账 + 软着陆（RFC D2.1/D3/D4）──
        // 本轮增量（planner+executor 生命周期累计的差值）落库；超预算 →
        // Paused + handoff note。放在 judge 之后：judge 若已判 Done，预算
        // 暂停不再覆盖（Done 只归 judge，RFC D4）。记账对 Err 路径同样生效
        // （部分进度也要计费）。
        let usage_after = {
            let (pp, pc) = self.planner.token_usage();
            let (ep, ec) = self.executor.token_usage();
            u64::from(pp) + u64::from(pc) + u64::from(ep) + u64::from(ec)
        };
        // 摘闸门：软收尾状态（warned 标记）随 turn 生命周期丢弃，防泄漏进
        // 同一进程的下一个非 goal turn。
        self.executor.set_budget_gate(None);
        let delta = usage_after.saturating_sub(usage_before);
        let spend_goal_id = goal_id.to_string();
        let spent_result = tokio::task::spawn_blocking(move || {
            crate::goal::add_spent_tokens(&spend_goal_id, delta)
        })
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(format!("join error: {e}"))));
        let new_total = match spent_result {
            Ok(total) => total,
            Err(e) => {
                tracing::warn!(error = %e, "failed to persist goal spend");
                goal.spent_tokens.saturating_add(delta)
            }
        };

        if budget > 0 && new_total >= budget {
            // judge 可能刚把目标置 Done——重读状态，只对仍 Active 的目标暂停。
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
            let fresh_pair = match fresh {
                (Some(goal), Ok(cks)) => Some((goal, cks)),
                (_, Err(e)) => {
                    tracing::warn!(error = %e, "budget pause: failed to load checkpoints");
                    None
                }
                (None, _) => {
                    tracing::warn!("budget pause: goal vanished from store");
                    None
                }
            };
            if let Some((fresh_goal, fresh_cks)) = fresh_pair {
                if fresh_goal.status == crate::goal::GoalStatus::Active {
                    let turn_summary = new_checkpoint_summary.clone().unwrap_or_default();
                    // note 生成（RFC D3）：judge provider 模型生成优先，失败
                    // 或缺省退机械拼接——note 失败绝不阻塞 pause 本身。
                    let note = match self.judge_provider.as_ref() {
                        Some(judge) => {
                            match crate::goal_judge::generate_handoff_note(
                                judge,
                                &fresh_goal,
                                &fresh_cks,
                                &turn_summary,
                                &self.cancel,
                            )
                            .await
                            {
                                Ok(note) => note,
                                Err(e) => {
                                    tracing::warn!(error = %e, "handoff note generation failed; using mechanical fallback");
                                    crate::goal_judge::fallback_handoff_note(
                                        &fresh_goal,
                                        &fresh_cks,
                                    )
                                }
                            }
                        }
                        None => crate::goal_judge::fallback_handoff_note(&fresh_goal, &fresh_cks),
                    };
                    let pause_goal_id = goal_id.to_string();
                    let note_for_db = note.clone();
                    let pause_result = tokio::task::spawn_blocking(move || {
                        crate::goal::set_goal_status(
                            &pause_goal_id,
                            crate::goal::GoalStatus::Paused,
                        )?;
                        crate::goal::set_handoff_note(&pause_goal_id, Some(&note_for_db))
                    })
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(format!("join error: {e}"))));
                    if let Err(e) = pause_result {
                        tracing::warn!(error = %e, "failed to persist goal pause");
                    } else if render {
                        eprintln!(
                            "\n\x1b[1;33m⛔ Goal budget exhausted ({} / {budget} tokens). \
                             Paused with handoff note:\n{note}\x1b[0m",
                            new_total
                        );
                    }
                    tracing::info!(goal_id, spent = new_total, budget, "goal paused on budget");
                }
            }
        }

        exec_result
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
}
