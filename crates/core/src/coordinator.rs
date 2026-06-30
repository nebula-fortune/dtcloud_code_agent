//! Two-model collaboration: Coordinator runs planner + executor in separate sessions.
//!
//! The planner (low-frequency) inspects files/docs with read-only tools, produces a plan.
//! The executor carries out the plan with full tool access.
//! Sessions never mix, so both stay prefix-cache-stable.

use crate::agent::{Agent, AgentConfig};
use crate::error::{CoreError, Result};
use crate::provider::Provider;
use crate::tool::Registry;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Coordinator configuration.
#[derive(Debug, Clone)]
pub struct CoordinatorConfig {
    /// Planner model agent config.
    pub planner_config: AgentConfig,
    /// Executor model agent config.
    pub executor_config: AgentConfig,
}

/// Coordinator: orchestrates two models (planner + executor) for complex tasks.
pub struct Coordinator {
    planner: Agent,
    executor: Agent,
    cancel: CancellationToken,
}

impl Coordinator {
    /// Create a new coordinator.
    pub fn new(
        planner_provider: Arc<dyn Provider>,
        executor_provider: Arc<dyn Provider>,
        planner_tools: Arc<Registry>,
        executor_tools: Arc<Registry>,
        config: CoordinatorConfig,
    ) -> Self {
        let planner = Agent::new(planner_provider, planner_tools, config.planner_config);
        let executor = Agent::new(executor_provider, executor_tools, config.executor_config);
        let cancel = CancellationToken::new();

        Self {
            planner,
            executor,
            cancel,
        }
    }

    /// Get the cancellation token.
    pub fn cancel_token(&self) -> CancellationToken {
        self.cancel.clone()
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
        if render {
            eprintln!("\n\x1b[1;35m◆ Planning phase\x1b[0m");
        }
        let planner_prompt = format!(
            "Analyze the task and create a concise step-by-step plan. \
             Use read-only tools to inspect files and understand the codebase. \
             Do NOT make any changes.\n\nTask: {}",
            input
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
        if render {
            eprintln!("\n\x1b[1;35m◆ Execution phase\x1b[0m");
        }
        let executor_prompt = format!(
            "Execute the following plan step by step using the available tools.\n\n\
             Original task: {}\n\n\
             Plan:\n{}\n\n\
             Carry out each step. Report what you did after each step.",
            input, plan
        );

        self.executor.run(&executor_prompt).await
    }
}
