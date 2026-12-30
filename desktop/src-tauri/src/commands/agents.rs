//! Agent / Subagent 管理命令。

use super::config::home_str;
use crate::commands::agent_components::build_agent_components;
use crate::commands::state::AppState;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Serialize, Deserialize, Clone)]
pub struct AgentInfo {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub system_prompt: String,
    pub is_builtin: bool,
    pub is_subagent: bool,
}

/// 校验自定义 Agent 文件名，限制其位于项目 agents 目录的一层内。
fn validate_agent_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.contains(['/', '\\'])
        || name.contains("..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err("Agent 名称只能包含字母、数字、下划线、连字符和点".to_string());
    }
    Ok(())
}

/// 列出所有 Agent（内置 + 自定义）。
#[tauri::command]
pub async fn list_agents() -> Result<Vec<AgentInfo>, String> {
    // 内置 agents
    let mut agents = vec![
        AgentInfo {
            name: "build".into(),
            description: "全权限构建模式 — 读写文件、运行命令".into(),
            model: None,
            provider: None,
            system_prompt: "Full-access build agent.".into(),
            is_builtin: true,
            is_subagent: false,
        },
        AgentInfo {
            name: "plan".into(),
            description: "只读规划模式 — 探查代码并生成计划".into(),
            model: None,
            provider: None,
            system_prompt: "Read-only plan agent.".into(),
            is_builtin: true,
            is_subagent: false,
        },
        AgentInfo {
            name: "general".into(),
            description: "通用助手 — 回答问题、提供建议".into(),
            model: None,
            provider: None,
            system_prompt: "General assistant.".into(),
            is_builtin: true,
            is_subagent: false,
        },
        AgentInfo {
            name: "explore".into(),
            description: "代码探索 — 快速浏览项目结构".into(),
            model: None,
            provider: None,
            system_prompt: "Code explorer subagent.".into(),
            is_builtin: true,
            is_subagent: true,
        },
    ];

    // 自定义 agents（从 .dtcloud-code/agents/ 加载）
    let home = home_str();
    let custom_dirs = [
        format!("{home}/.dtcloud-code/agents"),
        ".dtcloud-code/agents".to_string(),
    ];

    for dir in &custom_dirs {
        let dir = dir.clone();
        let found = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            let dir_path = Path::new(&dir);
            if let Ok(entries) = std::fs::read_dir(dir_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if !name.ends_with(".md") {
                        continue;
                    }
                    let agent_name = name.trim_end_matches(".md").to_string();
                    let content = std::fs::read_to_string(&path).unwrap_or_default();
                    let (desc, model, provider, prompt) = parse_agent_md(&content);
                    found.push(AgentInfo {
                        name: agent_name,
                        description: desc,
                        model,
                        provider,
                        system_prompt: prompt,
                        is_builtin: false,
                        is_subagent: false,
                    });
                }
            }
            found
        })
        .await
        .map_err(|e| format!("扫描 Agent 失败: {e}"))?;
        agents.extend(found);
    }

    Ok(agents)
}

/// 解析 agent markdown 文件（frontmatter + body）。
fn parse_agent_md(content: &str) -> (String, Option<String>, Option<String>, String) {
    let mut desc = String::new();
    let mut model = None;
    let mut provider = None;
    let mut prompt = String::new();

    if content.starts_with("---") {
        let parts: Vec<&str> = content.splitn(3, "---").collect();
        if parts.len() >= 3 {
            let frontmatter = parts[1];
            prompt = parts[2].trim().to_string();
            for line in frontmatter.lines() {
                let line = line.trim();
                if let Some(v) = line.strip_prefix("description:") {
                    desc = v.trim().trim_matches('"').to_string();
                } else if let Some(v) = line.strip_prefix("model:") {
                    model = Some(v.trim().trim_matches('"').to_string());
                } else if let Some(v) = line.strip_prefix("provider:") {
                    provider = Some(v.trim().trim_matches('"').to_string());
                }
            }
        }
    } else {
        prompt = content.to_string();
        // 第一段作为描述
        desc = content.lines().next().unwrap_or("").trim().to_string();
    }

    (desc, model, provider, prompt)
}

/// 创建自定义 Agent。
#[tauri::command]
pub async fn create_agent(
    name: String,
    description: String,
    system_prompt: String,
    model: Option<String>,
) -> Result<(), String> {
    validate_agent_name(&name)?;
    let dir = ".dtcloud-code/agents";
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("创建目录失败: {e}"))?;

    let path = format!("{dir}/{name}.md");
    let mut content = String::new();
    content.push_str("---\n");
    content.push_str(&format!("description: \"{description}\"\n"));
    if let Some(m) = &model {
        content.push_str(&format!("model: \"{m}\"\n"));
    }
    content.push_str("---\n\n");
    content.push_str(&system_prompt);

    tokio::fs::write(&path, content)
        .await
        .map_err(|e| format!("写入失败: {e}"))?;
    Ok(())
}

/// 删除自定义 Agent。
#[tauri::command]
pub async fn delete_agent(name: String) -> Result<(), String> {
    validate_agent_name(&name)?;
    let path = format!(".dtcloud-code/agents/{name}.md");
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        tokio::fs::remove_file(&path)
            .await
            .map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct SubagentTask {
    pub id: String,
    pub name: String,
    pub task: String,
    pub status: String,
    pub result: String,
}

/// 调用子智能体执行特定任务。
///
/// 子代理类型 → system prompt（preset 映射表**留在 desktop**：daemon 不做
/// preset 知识，只收 options——工单① 切片 2 方案风险③）。
fn subagent_system_prompt(agent_name: &str) -> &'static str {
    match agent_name {
        "search" => "You are a code search subagent. Find relevant code, files, and symbols. Report findings concisely.",
        "review" => "You are a code review subagent. Review code for bugs, security issues, and best practices.",
        "test" => "You are a testing subagent. Write and run tests for the given code.",
        "docs" => "You are a documentation subagent. Generate or improve documentation.",
        "security" => "You are a security audit subagent. Identify security vulnerabilities.",
        _ => "You are a helpful subagent. Complete the assigned task.",
    }
}

/// 子智能体在独立上下文中运行，适合模块化任务。
///
/// 15.3b 改为真后台（!301 语义对齐）：spawn 即登记运行态并立即返回 id，
/// 子代理在后台任务里跑；事件经 `subagent-event` 推送（payload 为 JSON
/// 对象——前端契约见 tauri.ts 的 `SubagentEventPayload`）。运行态经
/// `subagents_list` 查询、`subagent_cancel` 取消（此前命令阻塞到跑完，
/// 且前端无消费方，语义变更安全）。
#[tauri::command]
pub async fn subagent_run(
    app: AppHandle,
    agent_name: String,
    task: String,
) -> Result<String, String> {
    // shared 模式（工单① 切片 2）：子代理任务进 daemon 的 bg 会话池（与
    // chat/automation 同池），preset（system prompt / 只读沙箱 / max_steps）
    // 经 `/daemon/bg` options 传达。daemon bg 的运行态走 /daemon/bg 轮询
    // （TasksPanel 范式），不经本端注册表。
    if super::daemon::is_shared_mode().await {
        let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
            subagent_system_prompt(&agent_name),
        );
        let workspace_root = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| ".".into());
        let body = serde_json::json!({
            "prompt": task,
            "system_prompt": system_prompt,
            "read_only_root": workspace_root,
            "max_steps": 5,
        });
        let (code, value) = dtcloud_code_core::daemon_client::AttachClient
            .request_json("POST", "/daemon/bg", Some(&body.to_string()))
            .await
            .map_err(|e| format!("[daemon_off] {e}"))?;
        if !(200..300).contains(&code) {
            let msg = value
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown daemon error");
            return Err(format!("daemon 拒绝子代理任务（{code}）：{msg}"));
        }
        let bg_id = value
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string();
        return Ok(bg_id);
    }

    let task_id = format!(
        "sub-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    );

    // 根据子 Agent 类型选择系统提示
    let system_prompt = subagent_system_prompt(&agent_name);

    let state = app.state::<AppState>();
    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let full_prompt = dtcloud_code_core::project_instructions::build_system_prompt(system_prompt);

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 5,
        system_prompt: full_prompt,
        session_id,
        max_subagent_depth: 0,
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

    // 只读沙箱 + 权限门（15.0c 桌面 parity）：与 CLI/serve 同一份
    // `permission::assembly` builder，读 `[sandbox]` / `[permissions]` 配置
    // （此前硬编码进程 cwd + 空列表，配置边界失效）。桌面端无交互 approver，
    // Ask 一律 fail-closed；depth 0 不给子代理能力。
    let config = dtcloud_code_config::loader::load_or_auto(None);
    agent = agent.with_sandbox(super::agent_components::turn_sandbox(
        &config,
        None,
        dtcloud_code_permission::SandboxMode::ReadOnly,
    ));
    agent = agent.with_network_sandbox(dtcloud_code_permission::assembly::build_network_sandbox(
        &config,
        dtcloud_code_permission::SandboxMode::ReadOnly,
    ));
    if let Some(gate) = dtcloud_code_permission::assembly::build_permission_gate(
        &config,
        false,
        dtcloud_code_permission::ApprovalPolicy::Untrusted,
        dtcloud_code_permission::SandboxMode::ReadOnly,
    ) {
        agent = agent.with_permission_gate_arc(Some(gate));
    }

    // 登记运行态（cancel token = agent 自身令牌：取消走协作路径）
    let cancel_token = agent.cancel_token();
    super::subagent_runs::register(
        task_id.clone(),
        agent_name.clone(),
        task.clone(),
        cancel_token.clone(),
    );

    let _ = app.emit(
        "subagent-event",
        serde_json::json!({
            "event_type": "start",
            "id": task_id,
            "agent": agent_name,
            "task": task,
        }),
    );

    // 后台任务：事件转发 + run + 终态回填（命令立即返回 id）。
    let task_owned = task;
    let task_id_for_run = task_id.clone();
    tokio::spawn(async move {
        use dtcloud_code_core::agent::StreamEvent;
        let mut full_text = String::new();
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::TextDelta(t) => {
                    full_text.push_str(&t);
                    let _ = app.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "text",
                            "id": task_id_for_run,
                            "data": t,
                        }),
                    );
                }
                StreamEvent::Done => {
                    let _ = app.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "done",
                            "id": task_id_for_run,
                            "result": full_text,
                        }),
                    );
                }
                StreamEvent::Error(e) => {
                    let _ = app.emit(
                        "subagent-event",
                        serde_json::json!({
                            "event_type": "error",
                            "id": task_id_for_run,
                            "data": e,
                        }),
                    );
                }
                _ => {}
            }
        }

        let run_result = agent.run(&task_owned).await;
        let (pt, ct) = agent.token_usage();
        match run_result {
            Ok(()) => {
                super::subagent_runs::finish(
                    &task_id_for_run,
                    "done",
                    Some(full_text),
                    None,
                    Some(pt),
                    Some(ct),
                );
            }
            Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                let _ = app.emit(
                    "subagent-event",
                    serde_json::json!({
                        "event_type": "cancelled",
                        "id": task_id_for_run,
                    }),
                );
                super::subagent_runs::finish(
                    &task_id_for_run,
                    "cancelled",
                    Some(full_text),
                    None,
                    Some(pt),
                    Some(ct),
                );
            }
            Err(e) => {
                let _ = app.emit(
                    "subagent-event",
                    serde_json::json!({
                        "event_type": "error",
                        "id": task_id_for_run,
                        "data": e.to_string(),
                    }),
                );
                super::subagent_runs::finish(
                    &task_id_for_run,
                    "error",
                    Some(full_text),
                    Some(e.to_string()),
                    Some(pt),
                    Some(ct),
                );
            }
        }
    });

    Ok(task_id)
}

/// 列出子代理运行态（15.3b）：desktop 内嵌运行（本注册表）+ cross-process
/// （task_registry，15.3a 的 usage/result_ref 列）。shared 模式下内嵌表
/// 恒空，跨进程面仍可见 daemon 派生的任务。
#[tauri::command]
pub async fn subagents_list() -> Result<Vec<serde_json::Value>, String> {
    let mut items: Vec<serde_json::Value> = super::subagent_runs::list()
        .into_iter()
        .map(|run| {
            serde_json::json!({
                "id": run.id,
                "kind": "inline",
                "role": run.agent_name,
                "status": run.status,
                "prompt": run.task,
                "result": run.result,
                "error": run.error,
                "tokens_prompt": run.tokens_prompt,
                "tokens_completion": run.tokens_completion,
                "started_at": run.started_at,
                "finished_at": run.finished_at,
                "result_ref": serde_json::Value::Null,
            })
        })
        .collect();
    // cross-process 读独立 SQLite（阻塞）→ spawn_blocking。
    let cross = tokio::task::spawn_blocking(dtcloud_code_core::subagent_state::from_registry)
        .await
        .map_err(|e| format!("subagent snapshot join failed: {e}"))?;
    for snap in cross {
        items.push(serde_json::to_value(&snap).map_err(|e| e.to_string())?);
    }
    Ok(items)
}

/// 取消一个子代理：desktop 内嵌走 cancel token；cross-process（uuid 形态）
/// 走 15.2a 的取消标记文件（task-run 轮询后自行取消）。
#[tauri::command]
pub async fn subagent_cancel(id: String) -> Result<bool, String> {
    if super::subagent_runs::cancel(&id) {
        return Ok(true);
    }
    // uuid 形态视为 cross-process 任务；非 uuid（"sub-<millis>" 之外的
    // 外来输入）直接拒绝——标记路径拼自调用方输入。
    if uuid::Uuid::parse_str(&id).is_err() {
        return Ok(false);
    }
    let marker = dtcloud_code_core::task_dispatcher::cancel_marker_path(&id)
        .map_err(|e| format!("task queue unavailable: {e}"))?;
    tokio::task::spawn_blocking(move || {
        dtcloud_code_core::task_dispatcher::write_event_atomic(&marker, "cancelled")
    })
    .await
    .map_err(|e| format!("cancel marker join failed: {e}"))?
    .map_err(|e| format!("Failed to write cancel marker: {e}"))?;
    Ok(true)
}

/// 列出可用的子智能体类型。
#[tauri::command]
pub async fn list_subagents() -> Result<Vec<serde_json::Value>, String> {
    Ok(vec![
        serde_json::json!({ "name": "search", "icon": "🔍", "desc": "代码搜索 — 快速定位代码、文件、符号" }),
        serde_json::json!({ "name": "review", "icon": "🔬", "desc": "代码审查 — 检查 bug、安全、最佳实践" }),
        serde_json::json!({ "name": "test", "icon": "🧪", "desc": "测试生成 — 编写和运行测试" }),
        serde_json::json!({ "name": "docs", "icon": "📖", "desc": "文档生成 — 创建或改进文档" }),
        serde_json::json!({ "name": "security", "icon": "🔐", "desc": "安全审计 — 识别安全漏洞" }),
    ])
}

#[cfg(test)]
mod tests {
    use super::{subagent_system_prompt, validate_agent_name};

    #[test]
    fn agent_name_rejects_path_traversal() {
        assert!(validate_agent_name("code-reviewer").is_ok());
        assert!(validate_agent_name("../outside").is_err());
        assert!(validate_agent_name("nested/helper").is_err());
    }

    #[test]
    fn subagent_preset_mapping_covers_known_types_and_falls_back() {
        // 工单① 切片 2：preset 映射表留在 desktop（in_process 与 shared 共用）。
        assert!(subagent_system_prompt("search").contains("code search"));
        assert!(subagent_system_prompt("review").contains("code review"));
        assert!(subagent_system_prompt("security").contains("security audit"));
        assert_eq!(
            subagent_system_prompt("unknown-type"),
            "You are a helpful subagent. Complete the assigned task."
        );
    }
}
