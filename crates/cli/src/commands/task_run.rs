use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

async fn wait_for_cancellation(cancelled: Arc<AtomicBool>) {
    while !cancelled.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Execute a task loaded from the shared task queue directory.
///
/// 1. Load task JSON from `~/.dtcode-task-queue/tasks/<task-id>.json`
/// 2. Execute the task (runs the task's prompt as a one-shot agent)
/// 3. Write completion event to `inbox/<parent-task-id>/`
/// 4. Update registry status
/// 5. Exit
pub async fn run_task(task_id: &str) -> anyhow::Result<()> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let handler_flag = Arc::clone(&cancelled);
    ctrlc::set_handler(move || {
        handler_flag.store(true, Ordering::SeqCst);
    })?;

    let tasks_dir =
        Path::new(&std::env::var("HOME").map_err(|_| anyhow::anyhow!("HOME not set"))?[..])
            .join(".dtcode-task-queue")
            .join("tasks");

    let task_path = tasks_dir.join(format!("{task_id}.json"));
    let content = std::fs::read_to_string(&task_path)
        .map_err(|e| anyhow::anyhow!("Failed to read task file: {e}"))?;
    let task: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Failed to parse task file: {e}"))?;

    let payload = task
        .get("payload")
        .ok_or_else(|| anyhow::anyhow!("No payload in task file"))?;
    let task_prompt = payload.get("task").and_then(|v| v.as_str()).unwrap_or("");
    let parent_task_id = task
        .get("parent_id")
        .and_then(|v| v.as_str())
        .unwrap_or("root");

    let inbox_dir = tasks_dir
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid tasks directory"))?
        .join("inbox")
        .join(parent_task_id);
    std::fs::create_dir_all(&inbox_dir)
        .map_err(|e| anyhow::anyhow!("Failed to create inbox directory: {e}"))?;

    // Update registry status to running
    let conn = dtcloud_code_core::task_registry::init_registry()
        .map_err(|e| anyhow::anyhow!("registry init failed: {e}"))?;
    dtcloud_code_core::task_registry::update_status(&conn, task_id, "running")
        .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;

    // Load config (non-interactive; fail loud if no API key) + shared agent
    // prelude (see `commands::setup_provider_and_registry`). Detached task
    // runner: pass `None` for remote — no --remote SSH routing in background.
    let config = crate::commands::ensure_providers_or_guide(None)?;
    if cancelled.load(Ordering::SeqCst) {
        return Ok(());
    }
    // Provider/plugin setup can perform asynchronous work. Keep Ctrl-C
    // responsive during this phase too; previously cancellation was only
    // observed after setup completed, leaving detached runners alive.
    let setup = tokio::select! {
        setup = crate::commands::setup_provider_and_registry(&config, None) => setup?,
        _ = wait_for_cancellation(Arc::clone(&cancelled)) => return Ok(()),
    };
    let provider = setup.provider;
    let registry = setup.registry;

    // Build agent config for task execution
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: config.agent.max_steps,
        system_prompt: format!(
            "You are a task-runner agent. Execute the following task and report results:\n\n{}",
            task_prompt
        ),
        session_id: format!("task-run-{task_id}"),
        max_subagent_depth: 2,
        context_window: config.agent.context_window,
        auto_mode: false,
        quota: config.quota.clone(),
        guardian: config.guardian.clone(),
    };

    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    // Round-2 review fix: `task_run` was missed by the C1 sweep. Without this
    // attach, every `Chunk::Usage` from this detached task-queue runner is
    // silently dropped (no JSONL line, no `check_quota` visibility). Same
    // pattern as chat/serve/feishu/run — use the `Arc<UsageLog>` returned by
    // `setup_provider_and_registry`.
    agent = agent.with_quota_log(std::sync::Arc::clone(&setup.quota_log));
    // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
    agent = agent.with_capability_candidates(setup.capability_candidates.clone());
    if let Some(log) = &setup.capability_log {
        agent = agent.with_capability_log(std::sync::Arc::clone(log));
    }
    agent = agent.with_capabilities(config.capabilities.clone());

    // Wire sandbox / permission gate / network sandbox (non-interactive, like
    // feishu.rs). task-run reads arbitrary prompts from the queue dir, so it
    // must NOT run with raw disk + bash access and no approval.
    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    if let Some(gate) = super::build_permission_gate(&config, false, approval_policy, sandbox_mode)
    {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(super::build_sandbox(&config, sandbox_mode));
    agent = agent.with_network_sandbox(super::build_network_sandbox(&config, sandbox_mode));

    eprintln!("🚀 Task {task_id} starting (parent: {parent_task_id})");

    let agent_cancel = agent.cancel_token();
    let cancelled_for_wait = Arc::clone(&cancelled);
    let result = tokio::select! {
        result = agent.run(task_prompt) => result,
        _ = wait_for_cancellation(cancelled_for_wait) => {
            agent_cancel.cancel();
            Err(dtcloud_code_core::error::CoreError::Cancelled)
        }
    };
    let result = if cancelled.load(Ordering::SeqCst) {
        Err(dtcloud_code_core::error::CoreError::Cancelled)
    } else {
        result
    };

    // Write completion/error event based on result
    match result {
        Ok(()) => {
            let event_path = inbox_dir.join(format!("done-{task_id}.json"));
            let event = serde_json::json!({
                "type": "done",
                "task_id": task_id,
                "parent_task_id": parent_task_id,
                "result": { "message": "Task completed successfully" }
            });
            std::fs::write(&event_path, event.to_string())
                .map_err(|e| anyhow::anyhow!("Failed to write done event: {e}"))?;
            dtcloud_code_core::task_registry::update_status(&conn, task_id, "done")
                .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
            eprintln!("✅ Task {task_id} completed successfully");
        }
        Err(e) => {
            // User-first: write blocked event so parent can notify user for intervention
            // before escalating to hard error
            let event_path = inbox_dir.join(format!("blocked-{task_id}.json"));
            let event = serde_json::json!({
                "type": "blocked",
                "task_id": task_id,
                "parent_task_id": parent_task_id,
                "reason": e.to_string(),
                "blocked_at": chrono::Utc::now().to_rfc3339()
            });
            std::fs::write(&event_path, event.to_string())
                .map_err(|e| anyhow::anyhow!("Failed to write blocked event: {e}"))?;
            dtcloud_code_core::task_registry::update_status(&conn, task_id, "blocked")
                .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
            eprintln!("⚠️  Task {task_id} blocked for user intervention: {e}");
            // Return Ok to avoid double-logging; the orchestrator receives the blocked
            // event via TaskWatcher and handles escalation (timeout → hard error)
        }
    }

    Ok(())
}
