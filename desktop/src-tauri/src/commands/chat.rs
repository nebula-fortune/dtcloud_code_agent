//! AI 聊天命令。

use crate::commands::agent_components::ensure_initialized;
use crate::commands::state::{AppState, ToolEvent};
use dtcloud_code_core::agent::StreamEvent;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};

/// 将核心流事件转换为 Desktop 稳定的事件协议。
fn stream_event_payload(event: &StreamEvent) -> (&'static str, String) {
    match event {
        StreamEvent::TextDelta(text) => ("text", text.clone()),
        StreamEvent::ReasoningDelta(text) => ("reasoning", text.clone()),
        StreamEvent::ToolCall { name, id, .. } => (
            "tool_call",
            serde_json::json!({ "id": id, "name": name }).to_string(),
        ),
        StreamEvent::ToolResult {
            name,
            id,
            success,
            result,
        } => {
            // 按字符截断，避免在中文或 emoji 的 UTF-8 字节中间切断。
            let summary: String = result.chars().take(80).collect();
            (
                "tool_result",
                serde_json::json!({
                    "id": id,
                    "name": name,
                    "success": success,
                    "summary": summary,
                })
                .to_string(),
            )
        }
        StreamEvent::TurnSummary(summary) => (
            "turn_summary",
            serde_json::to_string(summary).unwrap_or_else(|_| "{}".to_string()),
        ),
        StreamEvent::Done => ("done", String::new()),
        StreamEvent::Error(error) => ("error", error.clone()),
        StreamEvent::Failover { from, to, reason } => (
            "failover",
            serde_json::json!({"from": from, "to": to, "reason": reason}).to_string(),
        ),
        StreamEvent::Routed { to, tier, gate } => (
            "routed",
            serde_json::json!({"to": to, "tier": tier, "gate": gate}).to_string(),
        ),
        // 协调器阶段标记：desktop 转发面透传（前端 switch 对未知类型忽略）。
        StreamEvent::Phase { phase } => ("phase", phase.clone()),
    }
}

/// 发送消息给 AI。
#[tauri::command]
pub async fn chat_send(
    app: AppHandle,
    state: State<'_, AppState>,
    message: String,
    mode: Option<String>,
    expected_workspace_fingerprint: Option<String>,
    // 这一轮属于哪个会话。并行（3b）下前端必须显式指定；缺省回落到当前会话，
    // 单会话调用方（老前端 / 测试）行为不变。
    session_id: Option<String>,
) -> Result<(), String> {
    let plan_mode = match mode.as_deref().unwrap_or("build") {
        "build" => false,
        "plan" => true,
        other => return Err(format!("不支持的聊天模式: {other}")),
    };
    if let Some(expected) = expected_workspace_fingerprint {
        let root = std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
        let current = super::project::workspace_fingerprint_at(&root)?;
        if current != expected {
            // `[plan_stale]` 是给前端的机器可读错误码（useChat.onTurnFailed
            // 据此标记计划过期）；文案本身可自由改写/本地化。
            return Err(
                "[plan_stale] 计划上下文已过期：工作区在规划后发生了变化，请重新规划后再应用"
                    .into(),
            );
        }
    }
    // 显式会话：先跑初始化（首次调用会创建会话 id），再把显式 id 覆盖上去。
    // 顺序反了会被 ensure_initialized 里的 new_session_id() 覆盖掉。
    ensure_initialized(&state).await?;
    if let Some(id) = session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        *state.session_id.lock().await = id.to_string();
    }

    // 按字符(非字节)截断日志预览，避免中文消息在多字节字符中间切断 panic。
    let preview: String = message.chars().take(50).collect();
    eprintln!("[chat_send] 收到消息: {preview}");

    // ── 斜杠命令拦截 ──
    let trimmed = message.trim();
    if trimmed == "/mode" || trimmed.starts_with("/mode ") {
        let args = trimmed.strip_prefix("/mode").unwrap_or("").trim();
        // 桌面端本地化：将沙箱/审批轴的英文标签转为中文
        let sandbox_zh = |s: dtcloud_code_permission::SandboxMode| -> &'static str {
            match s {
                dtcloud_code_permission::SandboxMode::ReadOnly => "只读",
                dtcloud_code_permission::SandboxMode::WorkspaceWrite => "工作区写入",
                dtcloud_code_permission::SandboxMode::DangerFullAccess => "完全访问",
            }
        };
        let approval_zh = |p: dtcloud_code_permission::ApprovalPolicy| -> &'static str {
            match p {
                dtcloud_code_permission::ApprovalPolicy::Untrusted => "全部询问",
                dtcloud_code_permission::ApprovalPolicy::OnRequest => "自动编辑",
                dtcloud_code_permission::ApprovalPolicy::Never => "从不询问",
            }
        };

        // 本地化帮助文本
        let help = {
            let mut s = String::from("**可用模式**\n\n");
            for p in dtcloud_code_permission::ModePreset::all() {
                s.push_str(&format!(
                    "- `/mode {}` → **{}** + {} — {}\n",
                    p.name,
                    sandbox_zh(p.sandbox),
                    approval_zh(p.approval),
                    p.desc
                ));
            }
            s.push_str("\n💡 切换方式: `/mode <名称>`   例如: `/mode plan`");
            s
        };

        let text = if args.is_empty() {
            help
        } else {
            match dtcloud_code_permission::parse_mode_command(args) {
                // 桌面端的模式事实源是前端的模式选择器（每条 chat_send 都显式带
                // mode），后端没有可被 `/mode` 修改的状态——此前这里打印「已切换」
                // 是谎报。如实指引到 UI；模式对应的 gate/沙箱在每轮 turn 装配时
                // 按显式 mode 参数生效（15.0c 起 plan=只读门+只读沙箱）。
                Ok(Some(preset)) => format!(
                    "ℹ️ 桌面端请用**界面的模式选择器**切换模式（当前命令不做切换）。\n\
                     目标模式 **{}**：{} + {}。\n\
                     切换后下一轮 turn 生效：plan = 只读沙箱 + 权限门只放行读操作。",
                    preset.name,
                    sandbox_zh(preset.sandbox),
                    approval_zh(preset.approval),
                ),
                Ok(None) => help,
                Err(msg) => msg,
            }
        };
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "text".into(),
                data: text,
            },
        );
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
        return Ok(());
    }
    if trimmed == "/model" || trimmed.starts_with("/model ") {
        let config = dtcloud_code_config::loader::load_or_auto(None);
        let args = trimmed.strip_prefix("/model").unwrap_or("").trim();
        if args.is_empty() {
            // 显示当前模型和可用列表
            let mut text = format!("**当前模型**: `{}`\n\n", config.default_model);
            if config.providers.is_empty() {
                text.push_str("⚠️ 未配置任何模型提供商。请在设置面板中配置 API Key。");
            } else {
                text.push_str("**可用模型**:\n");
                for p in &config.providers {
                    let marker = if p.name == config.default_model {
                        " ✓"
                    } else {
                        ""
                    };
                    text.push_str(&format!("- `{}` ({}){}\n", p.name, p.kind, marker));
                }
                text.push_str("\n使用 `/model <名称>` 切换模型。");
            }
            let _ = app.emit(
                "chat-event",
                ToolEvent {
                    event_type: "text".into(),
                    data: text,
                },
            );
        } else {
            // 切换模型
            let found = config
                .providers
                .iter()
                .find(|p| p.name.to_lowercase().contains(&args.to_lowercase()));
            match found {
                Some(p) => {
                    // 此前这里只 set_var("DTCLOUD_DEFAULT_MODEL")，但全仓无任何消费方，
                    // 属于死代码已删除。桌面端真正持久化切换走设置面板的 switch_model，
                    // 这里只提示用户去设置面板操作，不再假装切换成功。
                    let text = format!(
                        "模型 `{}` ({}) 可用。请在设置面板中选择它以完成切换。",
                        p.name, p.kind
                    );
                    let _ = app.emit(
                        "chat-event",
                        ToolEvent {
                            event_type: "text".into(),
                            data: text,
                        },
                    );
                }
                None => {
                    let available: Vec<String> =
                        config.providers.iter().map(|p| p.name.clone()).collect();
                    let text = format!(
                        "❌ 未找到模型 `{}`。可用模型: {}",
                        args,
                        available.join(", ")
                    );
                    let _ = app.emit(
                        "chat-event",
                        ToolEvent {
                            event_type: "text".into(),
                            data: text,
                        },
                    );
                }
            }
        }
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
        return Ok(());
    }
    if trimmed == "/compact" {
        let text = "上下文压缩在桌面模式下自动管理，无需手动执行。".to_string();
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "text".into(),
                data: text,
            },
        );
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
        return Ok(());
    }
    if trimmed == "/bg" || trimmed.starts_with("/bg ") {
        // 评审 C4：shared 模式下 /bg 路由到 daemon BgManager（/daemon/bg 族，
        // AttachClient 现成方法），不再占位；in_process 维持原提示。
        if super::daemon::is_shared_mode().await {
            return super::daemon::daemon_bg_command(&app, trimmed).await;
        }
        let text = "后台任务功能暂未在桌面端实现，请使用终端版 (`/bg <prompt>`) 执行。".to_string();
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "text".into(),
                data: text,
            },
        );
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
        return Ok(());
    }
    if trimmed == "/distill" || trimmed.starts_with("/distill ") {
        let text = "技能提炼功能暂未在桌面端实现，请使用终端版 (`/distill`) 执行。".to_string();
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "text".into(),
                data: text,
            },
        );
        let _ = app.emit(
            "chat-event",
            ToolEvent {
                event_type: "done".into(),
                data: String::new(),
            },
        );
        return Ok(());
    }

    // M4（RFC §D3 Desktop 行）：shared 模式下 chat 流经 IPC 走共享 daemon
    //（本地不建 Agent）；in_process 维持现状。评审 C4：本分支必须在斜杠
    // 命令拦截之后——/mode /model /compact /distill 是双模式一致的本地
    // 展示型命令，/bg 在 shared 下已路由 daemon；拦截若在分支之后，斜杠
    // 文本会被原样发给 daemon 当普通消息，静默失效并污染对话历史。
    if super::daemon::is_shared_mode().await {
        return super::daemon::daemon_chat_send(&app, &state, &message, mode.as_deref()).await;
    }

    run_local_turn(&app, &state, plan_mode, LocalTurnAction::Send(message)).await
}

/// 重新生成：就地回滚到最后一个持久化 user 消息并重跑同一 turn。
/// 语义与 serve `/api/chat/regenerate` 一致——不新增 user 行、不换会话；
/// 分支/序号由服务端重写后前端通过历史接口刷新。
#[tauri::command]
pub async fn chat_regenerate(
    app: AppHandle,
    state: State<'_, AppState>,
    mode: Option<String>,
) -> Result<(), String> {
    let plan_mode = match mode.as_deref().unwrap_or("build") {
        "build" => false,
        "plan" => true,
        other => return Err(format!("不支持的聊天模式: {other}")),
    };
    if super::daemon::is_shared_mode().await {
        return super::daemon::daemon_chat_regenerate(&app, &state, mode.as_deref()).await;
    }
    run_local_turn(&app, &state, plan_mode, LocalTurnAction::Regenerate).await
}

/// in_process 模式的 turn 执行入口：send 与 regenerate 共用 agent 装配、
/// 事件转发与终止语义，差异只在最后调用的 agent 方法。
enum LocalTurnAction {
    Send(String),
    Regenerate,
}

async fn run_local_turn(
    app: &AppHandle,
    state: &State<'_, AppState>,
    plan_mode: bool,
    action: LocalTurnAction,
) -> Result<(), String> {
    ensure_initialized(state).await?;

    // 并发上限（3b）：满了就排队等待，而不是让这一轮失败。排队期间把会话标成
    // queued（前端显示「排队中」），拿到空位后由 begin_turn_with 改回 running。
    let _turn_permit = match state.concurrency.try_acquire() {
        Ok(permit) => permit,
        Err(_) => {
            let queued_session = state.session_id.lock().await.clone();
            {
                let mut map = state.runtime.lock().await;
                super::runtime_registry::mark_queued(&mut map, &queued_session);
            }
            state
                .concurrency
                .acquire()
                .await
                .map_err(|e| format!("获取并发槽失败: {e}"))?
        }
    };

    // 取出组件（不持锁运行 agent）
    let provider = state
        .provider
        .lock()
        .await
        .clone()
        .ok_or("provider 未初始化")?;
    // 会话工作根：本会话若配了 worktree，文件工具与 bash 都应在它下面工作。
    // 工具实例的工作根在建注册表时就固化了，所以按根取表；没有 worktree 时沿用
    // 启动时缓存的那份（行为与改动前逐字一致）。
    let turn_session = state.session_id.lock().await.clone();
    let session_root = {
        let map = state.runtime.lock().await;
        super::runtime_registry::worktree_path(&map, &turn_session).map(Arc::new)
    };
    // 全量注册表：plan 模式只过滤顶层工具面（见下），子代理能力仍挂全量——
    // 与 serve 一致，plan 的只读约束靠继承的只读沙箱/权限门与提示词兜底。
    let full_registry = match session_root.as_ref() {
        Some(root) => {
            super::agent_components::registry_for_root(state, Some(Arc::clone(root))).await?
        }
        None => state
            .registry
            .lock()
            .await
            .clone()
            .ok_or("registry 未初始化")?,
    };
    let registry = if plan_mode {
        // 评审 C2②：白名单下沉 core::plan，与 serve plan preset 同一事实源。
        Arc::new(dtcloud_code_core::plan::build_read_only_registry(
            &full_registry,
        ))
    } else {
        Arc::clone(&full_registry)
    };
    let session_id = state.session_id.lock().await.clone();

    eprintln!("[chat_send] provider/model = {}", provider.model());

    // 创建流式事件 channel
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();

    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        "你是 DTCode，一个企业级 AI 编码助手。\
         使用可用工具来读写、编辑、搜索文件以及运行命令，完成用户的任务。\
         请始终使用中文回复，除非用户明确要求使用英文。\
         使用表情符号让回复更清晰（🎯 目标，✅ 完成，📝 备注，⚠️ 警告，💡 提示，🔧 修复，🚀 特性，📖 文档）。\
         使用 Markdown 标题（## / ###）组织内容结构。\
         当需要编辑文件时，优先使用 edit_file 进行精确修改，使用 write_file 创建新文件或完全重写。",
    );
    // Inject DTCloud environment context (framework path, addons_ai dir,
    // module reuse index). Non-DTCloud environments: no-op.
    if let Some(ctx) = dtcloud_code_core::dtcloud::build_dtcloud_context() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    // dt_frame context is keyed on the current workspace (business code lives
    // inside a workspace checkout); no-op everywhere else.
    if let Some(ctx) = dtcloud_code_core::dtframe::build_dtframe_context() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }
    if plan_mode {
        // 评审 C2②：提示词上移 core::plan（回复式变体），与 serve plan
        // preset 共用同一文案。
        system_prompt.push_str("\n\n");
        system_prompt.push_str(dtcloud_code_core::plan::plan_reply_prompt());
    }

    // 读当前 provider 配置：把 context_window（接自动压缩链）和 thinking（接
    // reasoning_effort）注入 agent。配置层与 provider trait 解耦，这里按
    // default_model 名字定位 ProviderEntry。
    let current_cfg = dtcloud_code_config::loader::load_or_auto(None);
    let current_provider_entry = current_cfg
        .providers
        .iter()
        .find(|p| p.name == current_cfg.default_model)
        .or_else(|| current_cfg.providers.first());
    let context_window = current_provider_entry
        .and_then(|p| p.context_window)
        .unwrap_or(0);
    let thinking_str = current_provider_entry
        .and_then(|p| p.thinking.as_deref())
        .unwrap_or("");

    let agent_config = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 0,
        system_prompt,
        session_id,
        max_subagent_depth: 1,
        context_window,
        auto_mode: false,
        cache_warming: false,
        quota: Default::default(),
        guardian: Default::default(),
        verify: Default::default(),
    };

    let mut agent = dtcloud_code_core::agent::Agent::new(provider.clone(), registry, agent_config)
        .with_chunk_sender(tx);

    // 思考程度：核心层 ReasoningEffort 只有 Low/Medium/High，前端用 "max" 复用 High。
    if !thinking_str.is_empty() {
        if let Some(effort) = dtcloud_code_core::provider::ReasoningEffort::parse(thinking_str) {
            agent.set_reasoning_effort(Some(effort));
        }
    }

    // 存取消令牌：chat_cancel 触发它，core 的 turn 循环 / 流式读取 /
    // 工具执行路径都会响应该 token（CancellationToken clone 共享状态）。
    // 同时登记到会话注册表——同一份令牌按会话存放，取消因此不会串台。
    let agent_cancel = agent.cancel_token();
    *state.chat_cancel_token.lock().await = agent_cancel.clone();
    {
        let session_id = state.session_id.lock().await.clone();
        let mut map = state.runtime.lock().await;
        super::runtime_registry::begin_turn_with(&mut map, &session_id, agent_cancel);
    }

    // 沙箱 + 权限门 + 网络沙箱（15.0c 桌面 parity）。
    //
    // 与 CLI/serve 走同一份 `permission::assembly` builder、同一套默认轴：
    // - 沙箱根与会话工作根同源（`turn_sandbox`）：worktree 会话用 worktree 根
    //   （此前 Registry 用 worktree 根、Sandbox 用进程 cwd，两根不一致）；
    // - `[sandbox]` / `[network]` / `[permissions]` 配置首次在桌面端生效；
    // - plan 模式对齐 serve 的 plan preset（只读沙箱 + Untrusted 审批），
    //   build 模式用默认轴（WorkspaceWrite + config）；
    // - 桌面端没有交互 approver：Ask 一律 fail-closed（与 serve 一致）——
    //   这是行为变化：此前桌面端完全不过 gate，连 [permissions].deny 都不生效。
    let sandbox_mode = if plan_mode {
        dtcloud_code_permission::SandboxMode::ReadOnly
    } else {
        dtcloud_code_permission::SandboxMode::default()
    };
    let approval_policy = if plan_mode {
        dtcloud_code_permission::ApprovalPolicy::Untrusted
    } else {
        dtcloud_code_permission::ApprovalPolicy::default()
    };
    agent = agent.with_sandbox(super::agent_components::turn_sandbox(
        &current_cfg,
        session_root.as_ref().map(|root| root.as_path()),
        sandbox_mode,
    ));
    agent = agent.with_network_sandbox(dtcloud_code_permission::assembly::build_network_sandbox(
        &current_cfg,
        sandbox_mode,
    ));
    if let Some(gate) = dtcloud_code_permission::assembly::build_permission_gate(
        &current_cfg,
        false,
        approval_policy,
        sandbox_mode,
    ) {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    // 子代理能力（serve 同款）：子代理继承父 gate/沙箱（core::subagent），
    // registry 用 plan 过滤前的全量（plan 的只读约束对子代理由继承的只读
    // 沙箱/权限门兜底）。此前桌面端的 subagent 工具只会报 "no provider
    // configured"——能力从未接上。
    agent = agent.with_subagent_capability(provider.clone(), Arc::clone(&full_registry));

    // 启动事件转发（并行于 agent.run）
    let app_fwd = app.clone();
    // 本轮会话 id：绑定到转发任务的 task-local，事件信封据此标注来源会话。
    let turn_session = state.session_id.lock().await.clone();
    // 事件缓冲的独立所有权：这个任务拿不到 State，只能捕获克隆。
    let buffers = Arc::clone(&state.events);
    let buffer_session = turn_session.clone();
    let forwarder = tokio::spawn(async move {
        crate::commands::state::EVENT_SESSION
            .scope(turn_session, async move {
                while let Some(event) = rx.recv().await {
                    let (event_type, data) = stream_event_payload(&event);
                    // 先入缓冲再发事件：切回时用它回放缺口。try_lock 拿不到就跳过
                    // —— 宁可少回放一条，也不能让事件转发被锁阻塞。
                    if let Ok(mut map) = buffers.try_lock() {
                        map.entry(buffer_session.clone())
                            .or_default()
                            .push(event_type, data.clone());
                    }
                    let _ = app_fwd.emit(
                        "chat-event",
                        ToolEvent {
                            event_type: event_type.into(),
                            data,
                        },
                    );
                }
            })
            .await;
    });

    // 运行 agent
    eprintln!("[chat_send] 开始运行 agent...");
    let result = match &action {
        LocalTurnAction::Send(message) => {
            let workspace =
                std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
            let expanded =
                dtcloud_code_core::file_context::expand_file_references(message, &workspace);
            agent.run(&expanded).await
        }
        LocalTurnAction::Regenerate => agent.regenerate_last_turn().await,
    };
    match &result {
        Ok(()) => eprintln!("[chat_send] agent 运行结束: ok"),
        // 失败原因必须落 stderr——只打 is_ok() 曾让一次真实故障无从排查。
        Err(e) => eprintln!("[chat_send] agent 运行失败: {e}"),
    }
    // 先释放 agent（其持有的 chunk_tx 是 rx 对端的唯一 sender），再收
    // forwarder——否则 forwarder 等 channel 关闭、channel 等 agent 析构、
    // agent 析构等本函数返回，三者互相等待形成死锁：invoke 永不 resolve，
    // 前端永远停在「思考中」（turn 事件早已送达但没人消费）。
    drop(agent);

    // 等转发结束
    let _ = forwarder.await;

    // 写入终态：取消与失败都记为 failed（前端据此区分「跑完了」与「被打断」）。
    {
        let terminal = match &result {
            Ok(()) => super::runtime_registry::SessionStatus::Done,
            Err(_) => super::runtime_registry::SessionStatus::Failed,
        };
        let session_id = state.session_id.lock().await.clone();
        let mut map = state.runtime.lock().await;
        super::runtime_registry::finish_turn(&mut map, &session_id, terminal);
    }

    match result {
        Ok(()) => Ok(()),
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            // 取消路径：agent 不会自发 StreamEvent::Done，补一个 done 事件
            // 让前端退出加载态。
            let _ = app.emit(
                "chat-event",
                ToolEvent {
                    event_type: "done".into(),
                    data: String::new(),
                },
            );
            Ok(())
        }
        Err(e) => {
            let _ = app.emit(
                "chat-event",
                ToolEvent {
                    event_type: "error".into(),
                    data: format!("{e}"),
                },
            );
            Ok(())
        }
    }
}

/// 取消当前 AI 对话：触发 chat_send 存入 AppState 的取消令牌，
/// core 的 agent 循环 / 流式读取 / 工具执行会响应并中止当前 turn。
/// shared 模式下改为 daemon 侧 abort（与 WebUI cancel 同语义）。
#[tauri::command]
pub async fn chat_cancel(
    state: State<'_, AppState>,
    // 要取消哪个会话。并行（两路并用）下前端必须显式指定——否则只能按
    // 「当前会话」取消，会把另一路正在跑的任务打断。缺省回落到当前会话，
    // 单会话调用方行为不变。
    session_id: Option<String>,
) -> Result<(), String> {
    if super::daemon::is_shared_mode().await {
        return super::daemon::daemon_chat_cancel(&state).await;
    }
    let target = match session_id.as_deref().map(str::trim) {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => state.session_id.lock().await.clone(),
    };
    // 按会话取消：只触发该会话登记的那份令牌。注册表里没有记录时
    // （老路径/共享 daemon）回落到全局令牌，保持既有行为不退化。
    let cancelled = {
        let mut map = state.runtime.lock().await;
        super::runtime_registry::cancel_turn(&mut map, &target)
    };
    if !cancelled {
        state.chat_cancel_token.lock().await.cancel();
    }
    Ok(())
}

/// 未完成 turn 查询：桌面端会话 id 在 AppState（隐式单会话），直接查
/// session_store 的 pending 标记（进程中断/取消留下）。
#[tauri::command]
pub async fn chat_pending_turn(
    state: State<'_, AppState>,
) -> Result<Option<serde_json::Value>, String> {
    let session_id = state.session_id.lock().await.clone();
    if session_id.is_empty() {
        return Ok(None);
    }
    let pending = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::pending_turn(&session_id)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(pending
        .map(|(input, started_at)| serde_json::json!({ "input": input, "started_at": started_at })))
}

/// 注入恢复提示：与 REPL `/resume` / serve `/api/chat/resume` 同一份提示
/// 文案，直接落库为持久化 user 消息（agent 每次 chat_send 按 session_id
/// 重建并载入历史，注入消息自然进入下一轮上下文）。
#[tauri::command]
pub async fn chat_resume_turn(state: State<'_, AppState>) -> Result<bool, String> {
    let session_id = state.session_id.lock().await.clone();
    if session_id.is_empty() {
        return Ok(false);
    }
    let resume_session_id = session_id.clone();
    let pending = tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::pending_turn(&session_id)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let Some((input, started_at)) = pending else {
        return Ok(false);
    };
    let note = dtcloud_code_core::session_store::resume_note(&input, &started_at);
    let msg = dtcloud_code_core::message::Message::user(&note);
    tokio::task::spawn_blocking(move || {
        dtcloud_code_core::session_store::append_message(&resume_session_id, &msg)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_events_preserve_call_id_and_result_summary() {
        let call = StreamEvent::ToolCall {
            name: "shell".into(),
            id: "call-42".into(),
            arguments: r#"{"cmd":"cargo test"}"#.into(),
        };
        let (event_type, data) = stream_event_payload(&call);
        let payload: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(event_type, "tool_call");
        assert_eq!(payload["id"], "call-42");
        assert_eq!(payload["name"], "shell");

        let result = StreamEvent::ToolResult {
            name: "shell".into(),
            id: "call-42".into(),
            result: "测试失败：断言不成立".into(),
            success: false,
        };
        let (event_type, data) = stream_event_payload(&result);
        let payload: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(event_type, "tool_result");
        assert_eq!(payload["id"], "call-42");
        assert_eq!(payload["success"], false);
        assert_eq!(payload["summary"], "测试失败：断言不成立");
    }

    #[test]
    fn result_summary_truncates_by_character() {
        let result = StreamEvent::ToolResult {
            name: "read_file".into(),
            id: "unicode".into(),
            result: "测".repeat(81),
            success: true,
        };
        let (_, data) = stream_event_payload(&result);
        let payload: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(payload["summary"].as_str().unwrap().chars().count(), 80);
    }

    #[test]
    fn turn_summary_preserves_audit_fields() {
        let summary = StreamEvent::TurnSummary(dtcloud_code_core::agent::TurnSummary {
            duration_ms: 1_200,
            rounds: 2,
            tool_calls: 1,
            prompt_tokens: 800,
            completion_tokens: 200,
            cached_tokens: 400,
            files_changed: vec!["src/agent.rs".into()],
            commands: vec![dtcloud_code_core::agent::TurnCommand {
                command: "cargo test -p core".into(),
                success: true,
                is_test: true,
            }],
        });
        let (event_type, data) = stream_event_payload(&summary);
        let payload: serde_json::Value = serde_json::from_str(&data).unwrap();
        assert_eq!(event_type, "turn_summary");
        assert_eq!(payload["files_changed"][0], "src/agent.rs");
        assert_eq!(payload["commands"][0]["is_test"], true);
        assert_eq!(payload["prompt_tokens"], 800);
    }

    #[test]
    fn plan_registry_allowlist_rejects_every_write_surface() {
        // 白名单已上移 core::plan（与 serve plan preset 共享单一事实源）。
        // 注册表过滤行为由 core 侧 build_read_only_registry 测试覆盖（含
        // Fake Tool）；此处钉住桌面路径消费的名单契约本身。
        for name in [
            "write_file",
            "edit_file",
            "move_file",
            "bash",
            "apply_patch",
            "search_replace",
            "subagent",
            "memory_remember",
            "mcp_custom_tool",
        ] {
            assert!(
                !dtcloud_code_core::plan::plan_read_only_tool(name),
                "{name} must be hidden in plan mode"
            );
        }
        assert!(dtcloud_code_core::plan::plan_read_only_tool("read_file"));
        assert!(dtcloud_code_core::plan::plan_read_only_tool(
            "find_references"
        ));
    }
}
