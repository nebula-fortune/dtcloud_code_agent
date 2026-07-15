use std::path::Path;

/// Execute a task loaded from the shared task queue directory.
///
/// 1. Load task JSON from `~/.dtcode-task-queue/tasks/<task-id>.json`
/// 2. Execute the task (runs the task's prompt as a one-shot agent)
/// 3. Write completion event to `inbox/<parent-task-id>/`
/// 4. Update registry status
/// 5. Exit
pub async fn run_task(task_id: &str) -> anyhow::Result<()> {
    let tasks_dir = Path::new(
        &std::env::var("HOME").map_err(|_| anyhow::anyhow!("HOME not set"))?[..]
    ).join(".dtcode-task-queue")
        .join("tasks");

    let task_path = tasks_dir.join(format!("{task_id}.json"));
    let content = std::fs::read_to_string(&task_path)
        .map_err(|e| anyhow::anyhow!("Failed to read task file: {e}"))?;
    let task: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Failed to parse task file: {e}"))?;

    let payload = task
        .get("payload")
        .ok_or_else(|| anyhow::anyhow!("No payload in task file"))?;
    let task_prompt = payload
        .get("task")
        .and_then(|v| v.as_str())
        .unwrap_or("");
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

    // Load config (non-interactive; fail loud if no API key)
    let config = crate::commands::ensure_providers_or_guide(None)?;

    // Register provider factories
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    // Instantiate the default provider
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    // Build tool registry
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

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
    };

    let mut agent = dtcloud_code_core::agent::Agent::new(
        provider.clone(),
        registry.clone(),
        agent_config,
    );
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());

    // Wire sandbox / permission gate / network sandbox (non-interactive, like
    // feishu.rs). task-run reads arbitrary prompts from the queue dir, so it
    // must NOT run with raw disk + bash access and no approval.
    let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
    let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
    if let Some(gate) =
        super::build_permission_gate(&config, false, approval_policy, sandbox_mode)
    {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(super::build_sandbox(&config, sandbox_mode));
    agent = agent.with_network_sandbox(super::build_network_sandbox(&config, sandbox_mode));

    eprintln!("🚀 Task {task_id} starting (parent: {parent_task_id})");

    // Execute the task
    let result = agent.run(task_prompt).await;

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
