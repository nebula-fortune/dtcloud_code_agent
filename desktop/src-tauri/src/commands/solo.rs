//! SOLO 模式命令。

use crate::commands::agent_components::build_agent_components;
use crate::commands::state::AppState;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// SOLO 任务状态。
pub struct SoloState {
    pub cancel_token: Mutex<Option<CancellationToken>>,
    pub confirmed: Mutex<bool>,
}

impl Default for SoloState {
    fn default() -> Self {
        Self {
            cancel_token: Mutex::new(None),
            confirmed: Mutex::new(false),
        }
    }
}

/// 启动 SOLO 任务（规划阶段）。
///
/// AI 分析需求 → 生成计划 → 发送 plan 事件 → 等待用户确认。
#[tauri::command]
pub async fn solo_start(
    app: AppHandle,
    state: State<'_, SoloState>,
    prompt: String,
) -> Result<(), String> {
    let token = CancellationToken::new();
    *state.cancel_token.lock().await = Some(token.clone());
    *state.confirmed.lock().await = false;

    let app_clone = app.clone();
    let token_clone = token.clone();

    tokio::spawn(async move {
        if let Err(e) = run_solo_planning(app_clone.clone(), &prompt, token_clone).await {
            let _ = app_clone.emit(
                "solo-event",
                serde_json::json!({ "event_type": "error", "data": format!("{e}") }),
            );
        }
    });

    Ok(())
}

/// SOLO 规划阶段：用 AI 生成计划。
async fn run_solo_planning(
    app: AppHandle,
    prompt: &str,
    _cancel: CancellationToken,
) -> Result<(), String> {
    use dtcloud_code_core::agent::StreamEvent;

    let state = app.state::<AppState>();
    let (provider, registry) = build_agent_components(&state.mcp_manager).await?;

    // SOLO 系统提示
    let solo_prompt = format!(
        "You are DTCode in SOLO mode. \
         The user wants: {prompt}\n\n\
         Analyze the request and create a detailed execution plan. \
         Output the plan in Markdown format with:\n\
         ## 需求分析\n\
         Brief analysis of what needs to be done.\n\n\
         ## 执行步骤\n\
         A numbered list of concrete steps to complete the task.\n\n\
         ## 涉及文件\n\
         List of files that will be created or modified.\n\n\
         ## 技术方案\n\
         Key technical decisions.\n\n\
         Use the available tools to explore the project structure first, \
         then generate the plan. Respond in Chinese."
    );

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(&solo_prompt);

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 10,
        system_prompt,
        session_id,
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
        cache_warming: false,
        quota: Default::default(),
        guardian: Default::default(),
        verify: Default::default(),
    };

    // 创建事件 channel
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();

    let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config)
        .with_chunk_sender(tx);

    // 只读沙箱 + 权限门（15.0c 桌面 parity）：SOLO 规划阶段只读，与 CLI/serve
    // 同一份 `permission::assembly` builder（读 `[sandbox]` / `[permissions]` 配置，
    // 此前硬编码进程 cwd + 空列表）。桌面端无交互 approver，Ask fail-closed。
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

    // 转发事件到前端
    let app_fwd = app.clone();
    let forwarder = tokio::spawn(async move {
        let mut full_text = String::new();
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::TextDelta(t) => {
                    full_text.push_str(&t);
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "text", "data": t }),
                    );
                }
                StreamEvent::Done => {
                    // 发送完整计划
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "plan", "data": full_text }),
                    );
                }
                StreamEvent::Error(e) => {
                    let _ = app_fwd.emit(
                        "solo-event",
                        serde_json::json!({ "event_type": "error", "data": e }),
                    );
                }
                _ => {}
            }
        }
    });

    let _ = agent.run("请分析需求并生成计划").await;
    let _ = forwarder.await;

    Ok(())
}

/// 确认 SOLO 计划，开始执行。
#[tauri::command]
pub async fn solo_confirm(app: AppHandle, state: State<'_, SoloState>) -> Result<(), String> {
    *state.confirmed.lock().await = true;

    let token = state
        .cancel_token
        .lock()
        .await
        .clone()
        .ok_or("没有活跃的 SOLO 任务")?;

    let app_clone = app.clone();
    let token_clone = token.clone();

    tokio::spawn(async move {
        if let Err(e) = run_solo_execution(app_clone.clone(), token_clone).await {
            let _ = app_clone.emit(
                "solo-event",
                serde_json::json!({ "event_type": "error", "data": format!("{e}") }),
            );
        }
    });

    Ok(())
}

/// SOLO 执行阶段（占位——后续接入完整 agent）。
async fn run_solo_execution(app: AppHandle, _cancel: CancellationToken) -> Result<(), String> {
    // 发送执行进度
    for i in 1..=3 {
        let _ = app.emit(
            "solo-event",
            serde_json::json!({
                "event_type": "step_start",
                "step_id": i,
                "data": format!("步骤 {i}")
            }),
        );

        tokio::time::sleep(std::time::Duration::from_secs(1)).await;

        let _ = app.emit(
            "solo-event",
            serde_json::json!({
                "event_type": "step_done",
                "step_id": i,
                "data": "完成"
            }),
        );
    }

    let _ = app.emit(
        "solo-event",
        serde_json::json!({
            "event_type": "done",
            "data": "SOLO 执行完成"
        }),
    );

    Ok(())
}

/// 取消 SOLO 任务。
#[tauri::command]
pub async fn solo_cancel(state: State<'_, SoloState>) -> Result<(), String> {
    if let Some(token) = state.cancel_token.lock().await.take() {
        token.cancel();
    }
    Ok(())
}
