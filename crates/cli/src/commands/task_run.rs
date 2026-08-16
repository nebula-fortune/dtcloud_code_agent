use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

async fn wait_for_cancellation(cancelled: Arc<AtomicBool>) {
    while !cancelled.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// 在独立线程加载同步配置，使 SIGINT 不必等待磁盘、凭据或终端探测完成。
async fn load_config_until_cancelled(
    cancelled: Arc<AtomicBool>,
) -> anyhow::Result<Option<dtcloud_code_config::Config>> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(crate::commands::ensure_providers_or_guide(None));
    });
    tokio::select! {
        result = receiver => Ok(Some(result.map_err(|_| anyhow::anyhow!("配置加载线程异常退出"))??)),
        _ = wait_for_cancellation(cancelled) => Ok(None),
    }
}

/// 在独立线程初始化任务 registry，避免 SQLite 建库/WAL 切换阻塞取消。
async fn init_registry_until_cancelled(
    cancelled: Arc<AtomicBool>,
) -> anyhow::Result<Option<dtcloud_code_core::task_registry::RegistryConn>> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = dtcloud_code_core::task_registry::init_registry()
            .map_err(|error| anyhow::anyhow!("registry init failed: {error}"));
        let _ = sender.send(result);
    });
    tokio::select! {
        result = receiver => Ok(Some(result.map_err(|_| anyhow::anyhow!("registry 初始化线程异常退出"))??)),
        _ = wait_for_cancellation(cancelled) => Ok(None),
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
        eprintln!("任务取消信号已接收，正在停止 task-run");
    })?;

    let tasks_dir =
        Path::new(&std::env::var("HOME").map_err(|_| anyhow::anyhow!("HOME not set"))?[..])
            .join(".dtcode-task-queue")
            .join("tasks");

    let task_path = tasks_dir.join(format!("{task_id}.json"));
    let content = tokio::task::spawn_blocking(move || std::fs::read_to_string(&task_path))
        .await
        .map_err(|e| anyhow::anyhow!("task file read join failed: {e}"))?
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
    tokio::task::spawn_blocking({
        let inbox_dir = inbox_dir.clone();
        move || std::fs::create_dir_all(&inbox_dir)
    })
    .await
    .map_err(|e| anyhow::anyhow!("inbox dir join failed: {e}"))?
    .map_err(|e| anyhow::anyhow!("Failed to create inbox directory: {e}"))?;

    // Update registry status to running
    let Some(conn) = init_registry_until_cancelled(Arc::clone(&cancelled)).await? else {
        return Ok(());
    };
    let task_id_owned = task_id.to_string();
    let (conn, status_res) =
        tokio::task::spawn_blocking(move || {
            let res = dtcloud_code_core::task_registry::update_status(
                &conn,
                &task_id_owned,
                "running",
            );
            (conn, res)
        })
        .await
        .map_err(|e| anyhow::anyhow!("update status join failed: {e}"))?;
    status_res.map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;

    // Load config (non-interactive; fail loud if no API key) + shared agent
    // prelude (see `commands::setup_provider_and_registry`). Detached task
    // runner: pass `None` for remote — no --remote SSH routing in background.
    let Some(config) = load_config_until_cancelled(Arc::clone(&cancelled)).await? else {
        return Ok(());
    };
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
            "You are a task-runner agent. Execute the following task and report results:\n\n{task_prompt}"
        ),
        session_id: format!("task-run-{task_id}"),
        max_subagent_depth: 2,
        context_window: config.agent.context_window,
        auto_mode: false,
        quota: config.quota.clone(),
        guardian: config.guardian.clone(),
    };

    // Wire sandbox / permission gate / network sandbox (non-interactive, like
    // feishu.rs). task-run reads arbitrary prompts from the queue dir, so it
    // must NOT run with raw disk + bash access and no approval.
    // Round-2 review fix: `task_run` was missed by the C1 sweep — the shared
    // `Arc<UsageLog>` from `setup_provider_and_registry` must be attached or
    // every `Chunk::Usage` from this detached runner is silently dropped.
    let mut agent = super::assemble_agent(
        provider.clone(),
        registry.clone(),
        agent_config,
        super::AgentAssembly {
            subagent_capability: true,
            quota_log: Some(std::sync::Arc::clone(&setup.quota_log)),
            // 阶段 20：注入能力漏斗候选 + 采集日志 + 能力路由配置
            capability_candidates: setup.capability_candidates.clone(),
            capability_log: setup.capability_log.clone(),
            capabilities: true,
            ..super::AgentAssembly::new(&config)
        },
    );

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
            })
            .to_string();
            let task_id_owned = task_id.to_string();
            let (write_res, status_res) =
                tokio::task::spawn_blocking(move || {
                    let write_res = std::fs::write(&event_path, event);
                    let status_res = dtcloud_code_core::task_registry::update_status(
                        &conn,
                        &task_id_owned,
                        "done",
                    );
                    (write_res, status_res)
                })
                .await
                .map_err(|e| anyhow::anyhow!("done event join failed: {e}"))?;
            write_res.map_err(|e| anyhow::anyhow!("Failed to write done event: {e}"))?;
            status_res.map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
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
            })
            .to_string();
            let task_id_owned = task_id.to_string();
            let (write_res, status_res) =
                tokio::task::spawn_blocking(move || {
                    let write_res = std::fs::write(&event_path, event);
                    let status_res = dtcloud_code_core::task_registry::update_status(
                        &conn,
                        &task_id_owned,
                        "blocked",
                    );
                    (write_res, status_res)
                })
                .await
                .map_err(|e| anyhow::anyhow!("blocked event join failed: {e}"))?;
            write_res.map_err(|e| anyhow::anyhow!("Failed to write blocked event: {e}"))?;
            status_res.map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
            eprintln!("⚠️  Task {task_id} blocked for user intervention: {e}");
            // Return Ok to avoid double-logging; the orchestrator receives the blocked
            // event via TaskWatcher and handles escalation (timeout → hard error)
        }
    }

    Ok(())
}
