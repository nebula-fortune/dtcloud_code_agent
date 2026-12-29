use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use dtcloud_code_core::task_payload;
use dtcloud_code_core::task_registry::{self, RegistryConn};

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
) -> anyhow::Result<Option<RegistryConn>> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let result = task_registry::init_registry()
            .map_err(|error| anyhow::anyhow!("registry init failed: {error}"));
        let _ = sender.send(result);
    });
    tokio::select! {
        result = receiver => Ok(Some(result.map_err(|_| anyhow::anyhow!("registry 初始化线程异常退出"))??)),
        _ = wait_for_cancellation(cancelled) => Ok(None),
    }
}

/// 在独立线程组装 task-run 的 system prompt（`agents::load_all` 读盘）。
/// 组装失败（声明缺失等）以 `Err` 返回，由调用方落 error 事件。
async fn compose_prompt_until_cancelled(
    payload: task_payload::TaskPayloadV2,
    cancelled: Arc<AtomicBool>,
) -> anyhow::Result<Option<(String, Option<dtcloud_code_core::agents::AgentDeclaration>)>> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = sender.send(task_payload::compose_task_run_system_prompt(&payload));
    });
    tokio::select! {
        result = receiver => Ok(Some(
            result
                .map_err(|_| anyhow::anyhow!("提示词组装线程异常退出"))?
                .map_err(|e| anyhow::anyhow!("{e}"))?,
        )),
        _ = wait_for_cancellation(cancelled) => Ok(None),
    }
}

/// 轮询取消标记文件（`dtcode task-run cancel <id>` 写入的
/// `tasks/<id>.cancel`）。跨进程取消通道（D-01 §3）——不依赖信号，
/// 宿主进程随时可发。
async fn wait_for_cancel_marker(task_id: String) {
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let exists = tokio::task::spawn_blocking({
            let task_id = task_id.clone();
            move || {
                dtcloud_code_core::task_dispatcher::cancel_marker_path(&task_id)
                    .ok()
                    .and_then(|p| std::path::Path::try_exists(&p).ok())
                    .unwrap_or(false)
            }
        })
        .await;
        if exists.unwrap_or(false) {
            return;
        }
    }
}

/// 注册表状态 + inbox 终态事件的成对落盘（nonce 已嵌在 event 信封里）。
async fn finish_task(
    conn: RegistryConn,
    task_id: String,
    parent_task_id: String,
    final_status: &str,
    tokens_prompt: Option<u32>,
    tokens_completion: Option<u32>,
    event: serde_json::Value,
) -> anyhow::Result<()> {
    let inbox_dir = dtcloud_code_core::task_dispatcher::get_tasks_dir()?
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Invalid tasks directory"))?
        .join("inbox")
        .join(parent_task_id.clone());
    let event_path = inbox_dir.join(format!(
        "{}-{task_id}.json",
        event
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("error")
    ));
    let final_status = final_status.to_string();
    let (write_res, status_res) = tokio::task::spawn_blocking(move || {
        let write_res =
            dtcloud_code_core::task_dispatcher::write_event_atomic(&event_path, &event.to_string());
        // 终态回填 usage 与结果引用（15.3a：registry 聚合面的数据来源）。
        let result_ref = event_path.to_string_lossy().into_owned();
        let status_res = task_registry::finish_with_usage(
            &conn,
            &task_id,
            &final_status,
            tokens_prompt,
            tokens_completion,
            Some(&result_ref),
        );
        (write_res, status_res)
    })
    .await
    .map_err(|e| anyhow::anyhow!("finish task join failed: {e}"))?;
    write_res.map_err(|e| anyhow::anyhow!("Failed to write task event: {e}"))?;
    status_res.map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
    Ok(())
}

/// Execute a task loaded from the shared task queue directory (v2 协议).
///
/// 1. 读 `~/.dtcode-task-queue/tasks/<task-id>.json` 并按 v2/legacy 解析
///    （`task_payload::parse_task_payload`——旧 spawn 侧把 payload 字符串化，
///    本函数历史上因此一直拿空提示词）
/// 2. 信任快照重校验：spawn 时受信、当前不受信 → 拒绝（fail-closed）
/// 3. 按 payload 组装角色/声明提示词、模型与工具子集
/// 4. 运行一次性 agent；Ctrl-C 或取消标记文件 → `cancelled`
/// 5. 终态事件（done 带真实回复与 usage / blocked / cancelled）+ registry 状态
pub async fn run_task(task_id: &str) -> anyhow::Result<()> {
    let cancelled = Arc::new(AtomicBool::new(false));
    let handler_flag = Arc::clone(&cancelled);
    ctrlc::set_handler(move || {
        handler_flag.store(true, Ordering::SeqCst);
        eprintln!("任务取消信号已接收，正在停止 task-run");
    })?;

    let tasks_dir = dtcloud_code_core::task_dispatcher::get_tasks_dir()?;
    let task_path = tasks_dir.join(format!("{task_id}.json"));
    let content = tokio::task::spawn_blocking(move || std::fs::read_to_string(&task_path))
        .await
        .map_err(|e| anyhow::anyhow!("task file read join failed: {e}"))?
        .map_err(|e| anyhow::anyhow!("Failed to read task file: {e}"))?;
    let file: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Failed to parse task file: {e}"))?;
    let parsed = task_payload::parse_task_payload(&file, task_id)
        .map_err(|e| anyhow::anyhow!("Invalid task payload: {e}"))?;
    let payload = parsed.payload;
    let task_prompt = payload.task.clone();
    let parent_task_id = parsed.parent_id.clone();
    let nonce = (!payload.nonce.is_empty()).then(|| payload.nonce.clone());

    // Update registry status to running
    let Some(conn) = init_registry_until_cancelled(Arc::clone(&cancelled)).await? else {
        return Ok(());
    };
    let task_id_owned = task_id.to_string();
    let (conn, status_res) = tokio::task::spawn_blocking(move || {
        let res = task_registry::update_status(&conn, &task_id_owned, "running");
        (conn, res)
    })
    .await
    .map_err(|e| anyhow::anyhow!("update status join failed: {e}"))?;
    status_res.map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;

    // 信任快照重校验（fail-closed）：spawn 时刻受信、现在不受信——工作区在
    // 任务排队期间被撤权/内容变更，按 D-01 §3 拒绝执行而不是带着旧授权跑。
    // 快照不受信则照常：不受信工作区的敏感配置段已被 config loader 整段
    // 忽略（15.0a），无提权面。
    if payload.workspace.trusted {
        if let Some(root) = payload.workspace.root.as_deref() {
            let trusted_now = dtcloud_code_config::trust::is_workspace_trusted(Path::new(root));
            if !trusted_now {
                eprintln!("⚠️  Task {task_id} refused: workspace lost trust since spawn");
                let event = task_payload::error_event(
                    task_id,
                    &parent_task_id,
                    nonce.as_deref(),
                    "workspace untrusted at run time (trust snapshot mismatch)",
                );
                finish_task(
                    conn,
                    task_id.to_string(),
                    parent_task_id,
                    "error",
                    None,
                    None,
                    event,
                )
                .await?;
                return Ok(());
            }
        }
    }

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

    // v2：按 payload 组装角色/声明提示词（读盘，独立线程）。声明解不到等
    // 组装失败落 error 事件并置 registry error——静默跑错角色比失败更糟，
    // 留僵尸 running 更糟。
    let composed = compose_prompt_until_cancelled(payload.clone(), Arc::clone(&cancelled)).await;
    let (system_prompt, declared) = match composed {
        Ok(Some(v)) => v,
        Ok(None) => return Ok(()),
        Err(reason) => {
            eprintln!("⚠️  Task {task_id} failed to compose prompt: {reason}");
            let reason = reason.to_string();
            let event =
                task_payload::error_event(task_id, &parent_task_id, nonce.as_deref(), &reason);
            finish_task(
                conn,
                task_id.to_string(),
                parent_task_id,
                "error",
                None,
                None,
                event,
            )
            .await?;
            return Ok(());
        }
    };

    let max_steps = payload
        .agent
        .max_steps
        .unwrap_or(config.agent.max_steps)
        .clamp(1, 100);

    // Build agent config for task execution
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: config.agent.bg_concurrency,
        allow_nested_bg: config.agent.allow_nested_bg,
        max_steps,
        system_prompt,
        session_id: format!("task-run-{task_id}"),
        max_subagent_depth: 2,
        context_window: setup.effective_context_window,
        auto_mode: false,
        cache_warming: false,
        quota: config.quota.clone(),
        guardian: config.guardian.clone(),
        verify: config.verify.clone(),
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
            mcp_disclosure: setup.mcp_disclosure.clone(),
            capabilities: true,
            ..super::AgentAssembly::new(&config)
        },
    );
    // v2 payload 的工具子集与模型覆盖（声明式代理；不做用户动作标记）。
    agent = agent.with_allowed_tools(
        declared
            .as_ref()
            .and_then(|d| d.tools.clone())
            .or_else(|| payload.agent.tools.clone()),
    );
    agent.set_declared_model_override(
        declared
            .as_ref()
            .and_then(|d| d.model.clone())
            .or_else(|| payload.agent.model.clone()),
    );

    eprintln!(
        "🚀 Task {task_id} starting (parent: {parent_task_id}, role: {})",
        payload.agent.role
    );

    let agent_cancel = agent.cancel_token();
    let cancelled_for_wait = Arc::clone(&cancelled);
    let cancel_marker_watcher = wait_for_cancel_marker(task_id.to_string());
    let result = tokio::select! {
        result = agent.run(&task_prompt) => result,
        _ = wait_for_cancellation(cancelled_for_wait) => {
            agent_cancel.cancel();
            Err(dtcloud_code_core::error::CoreError::Cancelled)
        }
        _ = cancel_marker_watcher => {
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
            // v2：done 事件带真实回复与 usage——旧事件只有占位 message，
            // 父侧「completed successfully」拿不到任何结果。
            let reply = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| m.role == dtcloud_code_core::message::Role::Assistant)
                .map_or_else(|| "(no response)".to_string(), |m| m.content.clone());
            let (prompt_tokens, completion_tokens) = agent.token_usage();
            finish_task(
                conn,
                task_id.to_string(),
                parent_task_id.clone(),
                "done",
                Some(prompt_tokens),
                Some(completion_tokens),
                task_payload::done_event(
                    task_id,
                    &parent_task_id,
                    nonce.as_deref(),
                    0,
                    &reply,
                    u64::from(prompt_tokens),
                    u64::from(completion_tokens),
                ),
            )
            .await?;
            eprintln!("✅ Task {task_id} completed successfully");
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            // 取消不是失败：独立事件类型，registry 状态 cancelled——
            // 父侧/编排面不再把它误报成「需要人工介入」。
            finish_task(
                conn,
                task_id.to_string(),
                parent_task_id.clone(),
                "cancelled",
                None,
                None,
                task_payload::cancelled_event(
                    task_id,
                    &parent_task_id,
                    nonce.as_deref(),
                    "cancelled by parent or signal",
                ),
            )
            .await?;
            eprintln!("🛑 Task {task_id} cancelled");
        }
        Err(e) => {
            // User-first: write blocked event so parent can notify user for intervention
            // before escalating to hard error
            finish_task(
                conn,
                task_id.to_string(),
                parent_task_id.clone(),
                "blocked",
                None,
                None,
                task_payload::blocked_event(
                    task_id,
                    &parent_task_id,
                    nonce.as_deref(),
                    &e.to_string(),
                ),
            )
            .await?;
            eprintln!("⚠️  Task {task_id} blocked for user intervention: {e}");
            // Return Ok to avoid double-logging; the orchestrator receives the blocked
            // event via TaskWatcher and handles escalation (timeout → hard error)
        }
    }

    Ok(())
}

/// `dtcode task-run cancel <task_id>`：写取消标记文件，运行中的 task-run
/// 轮询到后自行取消（跨进程取消通道，D-01 §3）。任务不存在或已终态时
/// 写标记也无害——runner 已退出，标记由下次清理回收。
pub async fn cancel_task(task_id: &str) -> anyhow::Result<()> {
    // task_id 与生成侧一致地强校验：标记路径拼自调用方输入。
    uuid::Uuid::parse_str(task_id)
        .map_err(|_| anyhow::anyhow!("invalid task id (expected UUID): {task_id}"))?;
    let marker = dtcloud_code_core::task_dispatcher::cancel_marker_path(task_id)
        .map_err(|e| anyhow::anyhow!("task queue unavailable: {e}"))?;
    tokio::task::spawn_blocking(move || {
        dtcloud_code_core::task_dispatcher::write_event_atomic(&marker, "cancelled")
    })
    .await
    .map_err(|e| anyhow::anyhow!("cancel marker join failed: {e}"))?
    .map_err(|e| anyhow::anyhow!("Failed to write cancel marker: {e}"))?;
    eprintln!("🛑 Cancel marker written for task {task_id}");
    Ok(())
}
