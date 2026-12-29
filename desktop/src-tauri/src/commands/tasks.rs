//! 多任务并行命令。
//!
//! 双 transport（M4 工单①切片，RFC batch7 §D3 Desktop 行）：`[daemon].mode =
//! "shared"` 时任务走 daemon 的 `/daemon/bg` 族（与 chat/automation 同会话池，
//! 跨端可见、stop 排空可感知）；`in_process`（缺省）维持进程内直跑现状。
//! daemon 未运行时返回 `[daemon_off]` 机器可读前缀（与 chat.rs 约定一致，
//! 绝不隐式拉起 daemon）。
//!
//! 语义映射（daemon bg 契约无 title 字段）：create 把 `title` 作为 prompt
//! 首段前缀存储（`{title}` 换行 `{prompt}`），list 侧首行还原 title——daemon
//! 的 agent 收到含标题的 prompt，对任务理解反而更完整；id 统一 `bg-{n}` 前缀
//! 避免与旧 `task-{n}` 混淆。

use crate::commands::agent_components::build_agent_components;
use crate::commands::state::AppState;
use dtcloud_code_core::daemon_client::AttachClient;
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

/// 全局任务列表（进程内存中；shared 模式下仅缓存 in_process 任务）。
static TASKS: once_cell::sync::Lazy<
    tokio::sync::RwLock<std::collections::HashMap<String, TaskInfo>>,
> = once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(std::collections::HashMap::new()));

static TASK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// daemon bg 行 → TaskInfo（纯函数，可测）：title 取 prompt 首行，余下为
/// 真正的任务描述；状态词表与 in_process 完全一致（running/done/error）。
fn task_info_from_bg_row(row: &serde_json::Value) -> Option<TaskInfo> {
    let id = row.get("id")?.as_u64()?;
    let prompt = row.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
    let status = row
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("running");
    let first_line = prompt.lines().next().unwrap_or("").trim();
    let title = if first_line.is_empty() {
        format!("任务 {id}")
    } else {
        first_line.to_string()
    };
    let progress = match status {
        "running" => 0.3,
        "done" => 1.0,
        _ => 0.0,
    };
    Some(TaskInfo {
        id: format!("bg-{id}"),
        title,
        status: status.to_string(),
        progress,
        // daemon bg 无时间戳：前端只做展示排序，全 0 时保持 bg 的 id 升序。
        created_at: 0,
    })
}

/// `bg-{n}` → daemon 侧 usize id；非 bg 前缀返回 None（旧 in_process 任务）。
fn bg_id_from_task_id(task_id: &str) -> Option<usize> {
    task_id.strip_prefix("bg-")?.parse().ok()
}

/// daemon 未运行/请求失败 → 带 `[daemon_off]` 前缀的错误（与 chat.rs 约定）。
fn daemon_err(e: impl std::fmt::Display) -> String {
    format!("[daemon_off] {e}")
}

/// 创建并行任务。
#[tauri::command]
pub async fn task_create(app: AppHandle, title: String, prompt: String) -> Result<String, String> {
    // shared：任务进 daemon BgManager（同会话池）；title 以首行前缀承载。
    if super::daemon::is_shared_mode().await {
        let merged = format!("{title}\n{prompt}");
        let body = serde_json::json!({ "prompt": merged }).to_string();
        let (code, value) = AttachClient
            .request_json("POST", "/daemon/bg", Some(&body))
            .await
            .map_err(daemon_err)?;
        if !(200..300).contains(&code) {
            let msg = value
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown daemon error");
            return Err(format!("daemon 拒绝创建任务（{code}）：{msg}"));
        }
        let id = value.get("id").and_then(|v| v.as_u64()).unwrap_or_default();
        return Ok(format!("bg-{id}"));
    }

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
            bg_concurrency: 4,
            allow_nested_bg: false,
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

        // 沙箱 + 权限门 + 网络沙箱（15.0c 桌面 parity）：任务 agent 此前**完全
        // 没有**沙箱与权限门——所有路径无约束。对齐 chat build 模式的默认轴
        // （WorkspaceWrite + config `[permissions]`），桌面端无交互 approver，
        // Ask fail-closed。
        let config = dtcloud_code_config::loader::load_or_auto(None);
        agent = agent.with_sandbox(super::agent_components::turn_sandbox(
            &config,
            None,
            dtcloud_code_permission::SandboxMode::default(),
        ));
        agent =
            agent.with_network_sandbox(dtcloud_code_permission::assembly::build_network_sandbox(
                &config,
                dtcloud_code_permission::SandboxMode::default(),
            ));
        if let Some(gate) = dtcloud_code_permission::assembly::build_permission_gate(
            &config,
            false,
            dtcloud_code_permission::ApprovalPolicy::default(),
            dtcloud_code_permission::SandboxMode::default(),
        ) {
            agent = agent.with_permission_gate_arc(Some(gate));
        }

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

/// 列出所有任务。shared 模式下以 daemon 的 bg 列表为准（与 in_process 的
/// 内存表合并——切换模式时旧任务仍可见）。
#[tauri::command]
pub async fn list_tasks() -> Result<Vec<TaskInfo>, String> {
    let mut list: Vec<TaskInfo> = {
        let tasks = TASKS.read().await;
        tasks.values().cloned().collect()
    };
    if super::daemon::is_shared_mode().await {
        let (code, value) = AttachClient
            .request_json("GET", "/daemon/bg", None)
            .await
            .map_err(daemon_err)?;
        if !(200..300).contains(&code) {
            return Err(format!("daemon 任务列表失败（{code}）"));
        }
        let rows = value
            .get("backgrounds")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        list.extend(rows.iter().filter_map(task_info_from_bg_row));
    }
    list.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(list)
}

/// 删除任务。`bg-{n}` 走 daemon 的 DELETE /daemon/bg/{n}（丢弃会话），
/// 其余仍删进程内表项。
#[tauri::command]
pub async fn delete_task(id: String) -> Result<(), String> {
    if let Some(bg_id) = bg_id_from_task_id(&id) {
        let (code, _value) = AttachClient
            .request_json("DELETE", &format!("/daemon/bg/{bg_id}"), None)
            .await
            .map_err(daemon_err)?;
        if !(200..300).contains(&code) {
            return Err(format!("daemon 拒绝删除任务（{code}）"));
        }
        return Ok(());
    }
    TASKS.write().await.remove(&id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bg_row_maps_to_task_info_with_first_line_title() {
        let row = serde_json::json!({
            "id": 3,
            "prompt": "修复登录 bug\n详细描述：点击后无响应",
            "status": "running",
            "error": null
        });
        let info = task_info_from_bg_row(&row).expect("合法的 bg 行必须可映射");
        assert_eq!(info.id, "bg-3");
        assert_eq!(info.title, "修复登录 bug");
        assert_eq!(info.status, "running");
        assert!((info.progress - 0.3).abs() < f32::EPSILON);
    }

    #[test]
    fn bg_row_status_vocab_matches_in_process() {
        for (status, progress) in [("done", 1.0), ("error", 0.0), ("running", 0.3)] {
            let row = serde_json::json!({ "id": 1, "prompt": "x", "status": status });
            let info = task_info_from_bg_row(&row).expect("合法行");
            assert_eq!(info.status, status);
            assert!((info.progress - progress).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn bg_row_without_id_is_skipped() {
        let row = serde_json::json!({ "prompt": "x", "status": "done" });
        assert!(task_info_from_bg_row(&row).is_none());
    }

    #[test]
    fn bg_id_parsing_only_accepts_bg_prefix() {
        assert_eq!(bg_id_from_task_id("bg-7"), Some(7));
        assert_eq!(bg_id_from_task_id("task-7"), None);
        assert_eq!(bg_id_from_task_id("bg-x"), None);
    }
}
