//! 多任务并行命令。

use crate::commands::agent_components::build_agent_components;
use crate::commands::state::AppState;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Deserialize, Clone)]
pub struct TaskInfo {
    pub id: String,
    pub title: String,
    pub status: String,
    pub progress: f32,
    pub created_at: u64,
}

/// 全局任务列表（进程内存中）。
static TASKS: once_cell::sync::Lazy<
    tokio::sync::RwLock<std::collections::HashMap<String, TaskInfo>>,
> = once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(std::collections::HashMap::new()));

static TASK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 创建并行任务。
#[tauri::command]
pub async fn task_create(app: AppHandle, title: String, prompt: String) -> Result<String, String> {
    let id = format!(
        "task-{}",
        TASK_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    );
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let task = TaskInfo {
        id: id.clone(),
        title: title.clone(),
        status: "running".into(),
        progress: 0.0,
        created_at: now,
    };

    TASKS.write().await.insert(id.clone(), task);

    let _ = app.emit(
        "task-event",
        serde_json::json!({ "event_type": "created", "id": id, "title": title, "status": "running" }),
    );

    // 后台运行 AI 任务
    let task_id = id.clone();
    let task_prompt = prompt.clone();
    let _task_title = title.clone();
    let app_clone = app.clone();

    tokio::spawn(async move {
        let state = app_clone.state::<AppState>();
        let (provider, registry) = match build_agent_components(&state.mcp_manager).await {
            Ok(v) => v,
            Err(e) => {
                update_task_status(&task_id, "error", 0.0).await;
                let _ = app_clone.emit(
                    "task-event",
                    serde_json::json!({
                        "event_type": "error", "id": task_id, "status": "error", "data": e
                    }),
                );
                return;
            }
        };

        let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
            "You are DTCode. Complete the assigned task efficiently.",
        );

        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: 10,
            system_prompt,
            session_id: dtcloud_code_core::session_store::new_session_id(),
            max_subagent_depth: 1,
            context_window: 0,
            auto_mode: false,
            cache_warming: false,
            quota: Default::default(),
            guardian: Default::default(),
            verify: Default::default(),
        };

        let (tx, mut rx) =
            tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
        let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
            .with_chunk_sender(tx);

        // 转发事件
        let app_fwd = app_clone.clone();
        let fwd_id = task_id.clone();
        let forwarder = tokio::spawn(async move {
            use dtcloud_code_core::agent::StreamEvent;
            let mut text = String::new();
            while let Some(event) = rx.recv().await {
                match event {
                    StreamEvent::TextDelta(t) => {
                        text.push_str(&t);
                    }
                    StreamEvent::Done => {
                        let _ = app_fwd.emit(
                            "task-event",
                            serde_json::json!({
                                "event_type": "done", "id": fwd_id, "status": "done", "result": text
                            }),
                        );
                    }
                    StreamEvent::Error(e) => {
                        let _ = app_fwd.emit(
                            "task-event",
                            serde_json::json!({
                                "event_type": "error", "id": fwd_id, "status": "error", "data": e
                            }),
                        );
                    }
                    _ => {}
                }
            }
        });

        // 更新进度
        update_task_status(&task_id, "running", 0.3).await;
        let _ = app_clone.emit(
            "task-event",
            serde_json::json!({
                "event_type": "progress", "id": task_id, "status": "running", "progress": 0.3
            }),
        );

        let agent_result = agent.run(&task_prompt).await;
        let _ = forwarder.await;

        // agent 失败时终态为 error，否则 done（StreamEvent::Error 已发过
        // error 事件，这里对齐内存态与最终 progress 事件）。
        let (final_status, detail) = match &agent_result {
            Ok(()) => ("done", None),
            Err(e) => ("error", Some(format!("{e}"))),
        };
        update_task_status(&task_id, final_status, 1.0).await;
        let _ = app_clone.emit(
            "task-event",
            serde_json::json!({
                "event_type": "progress", "id": task_id, "status": final_status, "progress": 1.0,
                "data": detail.unwrap_or_default(),
            }),
        );
    });

    Ok(id)
}

async fn update_task_status(id: &str, status: &str, progress: f32) {
    let mut tasks = TASKS.write().await;
    if let Some(task) = tasks.get_mut(id) {
        task.status = status.into();
        task.progress = progress;
    }
}

/// 列出所有任务。
#[tauri::command]
pub async fn list_tasks() -> Result<Vec<TaskInfo>, String> {
    let tasks = TASKS.read().await;
    let mut list: Vec<TaskInfo> = tasks.values().cloned().collect();
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(list)
}

/// 删除任务。
#[tauri::command]
pub async fn delete_task(id: String) -> Result<(), String> {
    TASKS.write().await.remove(&id);
    Ok(())
}
