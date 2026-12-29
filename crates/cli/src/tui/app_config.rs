//! TUI helper functions: agent building, config setup, git/diff helpers.
//!
//! Extracted from `app.rs` to keep the event loop file manageable.

use crate::tui::app::{TuiConfig, TuiSetup};
use crate::tui::event::{self};
use crate::tui::state::{App, ChangesView, ChatEntry};
use crossterm::terminal::{disable_raw_mode, LeaveAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
pub(crate) fn build_background_agent(
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    quota_config: Arc<dtcloud_code_config::quota::QuotaConfig>,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    system_prompt: String,
) -> dtcloud_code_core::agent::Agent {
    let cfg = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 10,
        system_prompt,
        session_id: String::new(),
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
        cache_warming: false,
        quota: (*quota_config).clone(),
        // 后台 distill agent 无 config 在作用域；guardian 默认关闭（非交互场景）。
        guardian: Default::default(),
        verify: Default::default(),
    };
    dtcloud_code_core::agent::Agent::new(provider, registry, cfg).with_quota_log(quota_log)
}

/// 旁路会话（/btw）系统提示：快速答疑、简短直接、不执行任务。
pub(crate) const SIDE_SYSTEM_PROMPT: &str = "你是一个临时旁路会话中的快速答疑助手。开发者正在主线任务进行中提出简短问题——回答保持简短直接（优先几句话，必要时给一小段代码或一个文件引用），不要主动执行写操作或长任务。";

/// 构建旁路会话的临时 Agent（/btw）。
///
/// 与 [`build_background_agent`] 同族但有三点不同：**ReadOnly 工具集**
/// （plan_registry——旁路问答不写作，写需求回主线）；同样的空 session id
/// （不落 sessions.db / 不标 pending，退出即丢）；独立的旁路系统提示。
pub(crate) fn build_side_agent(
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    plan_registry: Arc<dtcloud_code_core::tool::Registry>,
    quota_config: Arc<dtcloud_code_config::quota::QuotaConfig>,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
) -> dtcloud_code_core::agent::Agent {
    let cfg = dtcloud_code_core::agent::AgentConfig {
        bg_concurrency: 4,
        allow_nested_bg: false,
        max_steps: 10,
        system_prompt: SIDE_SYSTEM_PROMPT.to_string(),
        session_id: String::new(),
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
        cache_warming: false,
        quota: (*quota_config).clone(),
        guardian: Default::default(),
        verify: Default::default(),
    };
    dtcloud_code_core::agent::Agent::new(provider, plan_registry, cfg).with_quota_log(quota_log)
}

pub(crate) fn build_tui_config(
    cfg: TuiConfig,
    shared_terminal: Arc<Mutex<Terminal<CrosstermBackend<std::io::Stdout>>>>,
) -> TuiSetup {
    let TuiConfig {
        provider,
        registry,
        agent_config,
        sandbox,
        network_sandbox,
        config,
        yolo,
        daemon_bg,
        quota_log,
        mcp_disclosure,
        codemode,
    } = cfg;

    let mut app = App::new();
    app.load_project_files();
    // 项目身份（规范化 cwd）：输入历史按项目分文件 + 会话恢复共用同一次
    // 解析。规范化失败（如 cwd 被删）→ 无项目身份，历史落旧全局文件。
    let canonical_project = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok());
    // 输入历史跨会话持久化（按项目分文件）：阻塞小文件读，同 ui-state.json 惯例。
    app.input_history_project = canonical_project.as_ref().map(|p| p.display().to_string());
    app.input_history =
        crate::tui::state::load_history_from_disk(app.input_history_project.as_deref());
    app.input.clear();
    app.cursor_pos = 0;
    app.model_name = provider.model().to_string();
    app.cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ".".to_string());
    app.project_name = std::env::current_dir()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_default();
    app.session_start = Some(std::time::Instant::now());
    app.thinking_at = None;
    app.yolo = yolo;
    // 状态栏逐段开关（[ui].status_*，默认全开；交互反馈段不可关）。
    app.show_status_shortcuts = config.ui.status_shortcuts;
    app.show_status_git = config.ui.status_git;
    app.show_status_tokens = config.ui.status_tokens;
    refresh_git_branch(&mut app);

    let (tx, rx) = mpsc::unbounded_channel();
    // 模型生成建议的后台任务经同一事件通道回传（Event::Suggestion）。
    let suggestion_tx = tx.clone();
    let pause = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _handle = event::spawn_event_loop(tx, pause.clone());

    let base_system_prompt = agent_config.system_prompt.clone();
    let plan_registry =
        Arc::new(registry.excluding(&["write_file", "edit_file", "move_file", "bash"]));
    let webui_max_steps = agent_config.max_steps;
    let webui_max_subagent_depth = agent_config.max_subagent_depth;
    let webui_context_window = agent_config.context_window;
    // Capture the parent's quota so `/bg` and `/distill` can clone it into
    // their spawned agents (C3 fix). Without this Arc, the spawn sites would
    // either need to thread the original through 6+ stack frames or fall
    // back to `QuotaConfig::default()` and silently bypass enforcement.
    let quota_config = Arc::new(agent_config.quota.clone());

    let initial_preset = if yolo {
        dtcloud_code_permission::ModePreset::by_name("yolo").expect("yolo preset exists")
    } else {
        dtcloud_code_permission::ModePreset::by_name("build").expect("build preset exists")
    };
    // 统一装配入口；TUI 的差异通过 override 传入：交互式 TuiApprover gate
    // （build_gate）+ TuiConfig 带入的预构建沙箱。
    let mut agent = crate::commands::assemble_agent(
        provider.clone(),
        registry.clone(),
        agent_config,
        crate::commands::AgentAssembly {
            gate_override: Some(build_gate(&config, yolo, initial_preset, pause.clone())),
            sandbox_override: Some(sandbox),
            network_sandbox_override: Some(network_sandbox),
            subagent_capability: true,
            quota_log: Some(Arc::clone(&quota_log)),
            schema_log: Some(crate::commands::schema_metrics_log()),
            git_workflow: true,
            mcp_disclosure,
            codemode: codemode.clone(),
            ..crate::commands::AgentAssembly::new(&config)
        },
    );

    let project_key = canonical_project
        .clone()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let _ = agent.restore_session();
    let _ = dtcloud_code_core::session_store::save_last_session(&project_key, agent.session_id());
    for m in agent.session().messages() {
        match m.role {
            dtcloud_code_core::message::Role::User if !m.content.trim().is_empty() => {
                app.entries.push(ChatEntry::user(m.content.clone()));
            }
            dtcloud_code_core::message::Role::Assistant if !m.content.trim().is_empty() => {
                app.entries.push(ChatEntry::assistant(m.content.clone()));
            }
            _ => {}
        }
    }
    if !app.entries.is_empty() {
        app.entries.push(ChatEntry::System(
            "已恢复上次对话 (输入 /new 开启新会话)".to_string(),
        ));
    }

    TuiSetup {
        provider,
        registry,
        config,
        yolo,
        daemon_bg,
        quota_log,
        quota_config,
        shared_terminal,
        app,
        codemode,
        rx,
        suggestion_tx,
        pause,
        base_system_prompt,
        plan_registry,
        webui_max_steps,
        webui_max_subagent_depth,
        webui_context_window,
        agent,
        project_key,
        extra_dirs: Vec::new(),
        current_sandbox_mode: dtcloud_code_permission::SandboxMode::default(),
    }
}

pub(crate) static WEBUI_HANDLE: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// RAII 守卫：在 Drop 时恢复终端（关闭 raw mode + 退出备用屏）。
/// 这样 run_tui 中任一 `?` 提前返回也会还原用户 shell，不会停留在
/// raw 模式 + 备用屏。注意：release 构建为 panic=abort，Drop 无法兜住
/// panic，但能覆盖所有 `?` 提前返回路径。
pub(crate) struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), LeaveAlternateScreen);
    }
}

/// 一轮 Agent 执行的结构化结果，避免调用方解析 System 文本判断终态。
pub(crate) struct TurnRunResult {
    pub entries: Vec<ChatEntry>,
    pub status: dtcloud_code_core::agent::TurnStatus,
}

/// Run a single agent turn and capture transcript entries.
pub(crate) async fn run_agent_turn<F>(
    agent: &mut dtcloud_code_core::agent::Agent,
    input: &str,
    mut on_event: F,
) -> anyhow::Result<TurnRunResult>
where
    F: FnMut(&dtcloud_code_core::agent::StreamEvent),
{
    // Mode-specific tool-registry and system-prompt are applied by the caller
    // before invoking this function; here we just drive one agent turn.
    //
    // Attach a chunk sender so the agent treats this as a streaming
    // context (serve/TUI): without one, the agent streams the model's text
    // deltas via `eprint!` straight to stderr. Inside the alternate-screen
    // TUI, stderr writes land on the same terminal surface. Consume events
    // concurrently so callers can update progress while tools are running.
    let (event_tx, mut event_rx) =
        tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let prev_sender = agent.swap_chunk_sender(Some(event_tx));
    let workspace = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let expanded_input = dtcloud_code_core::file_context::expand_file_references(input, &workspace);
    let mut run = Box::pin(agent.run(&expanded_input));
    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(event) = event_rx.recv() => on_event(&event),
        }
    };
    drop(run);
    while let Ok(event) = event_rx.try_recv() {
        on_event(&event);
    }
    agent.swap_chunk_sender(prev_sender);
    let mut entries = Vec::new();

    let status = match result {
        Ok(()) => {
            if let Some(msg) = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| m.role == dtcloud_code_core::message::Role::Assistant)
            {
                entries.push(ChatEntry::assistant(msg.content.clone()));
            }
            dtcloud_code_core::agent::TurnStatus::Completed
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            entries.push(ChatEntry::System("Cancelled.".to_string()));
            dtcloud_code_core::agent::TurnStatus::Cancelled
        }
        Err(e) => {
            entries.push(ChatEntry::System(format!("Error: {e}")));
            dtcloud_code_core::agent::TurnStatus::Failed
        }
    };

    Ok(TurnRunResult { entries, status })
}

/// Try to read an image from the system clipboard and save it.
pub(crate) fn try_paste_clipboard_image() -> Option<String> {
    let commands: &[(&str, &[&str])] = &[
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
        ("wl-paste", &["-t", "image/png"]),
        ("pbpaste", &[]),
    ];

    for (cmd, args) in commands {
        let output = std::process::Command::new(cmd).args(*args).output();
        if let Ok(output) = output {
            if output.status.success() && !output.stdout.is_empty() {
                let data = &output.stdout;
                if data.starts_with(b"\x89PNG")
                    || data.starts_with(b"\xff\xd8")
                    || data.starts_with(b"GIF8")
                {
                    if let Ok(path) =
                        dtcloud_code_tool_builtin::read_image::save_clipboard_image(data)
                    {
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

/// Refresh the data backing whichever `ChangesView` is active. Called on
/// Ctrl+O open and on every Tab switch so the panel never shows a stale
/// snapshot. Diff view re-fetches `git diff`; Files view re-fetches the
/// changed-file list; Log view needs no refresh (recent_changes is updated
/// after each agent turn already).
pub(crate) fn refresh_changes_view(app: &mut App, agent: &dtcloud_code_core::agent::Agent) {
    match app.changes_view {
        ChangesView::Diff => {
            app.diff_text = agent
                .git_workflow
                .as_ref()
                .map(|wf| wf.diff())
                .unwrap_or_default();
        }
        ChangesView::Files => {
            app.files_list = agent
                .git_workflow
                .as_ref()
                .map(|wf| wf.changed_files())
                .unwrap_or_default();
            // Clamp the selection to the new list so ↑↓ never overflows.
            let max = app.files_list.len().saturating_sub(1);
            if app.files_selected > max {
                app.files_selected = max;
            }
        }
        ChangesView::Log => {
            // recent_changes is refreshed after each agent turn (see run_tui);
            // no per-open fetch needed.
        }
    }
}

/// Discard the file highlighted in the Files view (`d` key). Calls
/// `GitWorkflow::discard_file` for the selected path and surfaces the result
/// to the chat transcript via `files_pending_msg` (so the user sees what
/// happened even though the panel stays open). After discard, refreshes the
/// file list and clamps the selection so the next ↑↓ is sane.
pub(crate) fn discard_selected_file(app: &mut App, agent: &dtcloud_code_core::agent::Agent) {
    if app.files_list.is_empty() {
        return;
    }
    let sel = app
        .files_selected
        .min(app.files_list.len().saturating_sub(1));
    let rel = app.files_list[sel].clone();
    // Build an absolute path so `discard_file`'s external-path guard works
    // (relative paths are kept as-is, which is fine inside the repo, but
    // absolute is unambiguous).
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let abs = std::path::PathBuf::from(&rel);
    let abs = if abs.is_absolute() {
        abs
    } else {
        cwd.join(&rel)
    };
    let result = match agent.git_workflow.as_ref() {
        Some(wf) => wf.discard_file(&abs),
        None => Err("git workflow not configured".into()),
    };
    app.files_pending_msg = match result {
        Ok(msg) => format!("[discard] {msg}"),
        Err(e) => format!("[discard failed: {e}]"),
    };
    // Surface in the chat transcript so the user has a record after Esc.
    app.entries
        .push(ChatEntry::System(app.files_pending_msg.clone()));
    app.files_pending_msg.clear();
    // Refresh the file list (the discarded file should be gone) and clamp.
    app.files_list = agent
        .git_workflow
        .as_ref()
        .map(|wf| wf.changed_files())
        .unwrap_or_default();
    let max = app.files_list.len().saturating_sub(1);
    if app.files_selected > max {
        app.files_selected = max;
    }
}

/// 读当前 git 分支（空串 = 不在 git 仓库）。
///
/// **阻塞调用**：`git rev-parse` 是子进程。只在 `spawn_blocking` 内或
/// 事件循环启动前调用——见 [`refresh_git_branch`] / [`refresh_git_branch_async`]。
fn git_branch_now() -> String {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output();
    match out {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        // 非 git 仓库 / git 缺失：清空而非保留旧值（旧值会误导状态栏）。
        _ => String::new(),
    }
}

/// Refresh `app.git_branch` — **仅用于启动阶段**（`build_tui_config`，事件
/// 循环尚未开始，此时阻塞是安全的且无法避免）。
///
/// 事件循环内（turn 收尾、斜杠命令后）必须用 [`refresh_git_branch_async`]：
/// 每轮都 spawn 一次 `git` 子进程，在 Windows 上单次可达数十毫秒，直接卡住
/// 渲染——这正是 AGENTS.md「异步路径不得直接执行可能阻塞的
/// `std::process::Command`」要防的情况。
pub(crate) fn refresh_git_branch(app: &mut App) {
    app.git_branch = git_branch_now();
}

/// 事件循环内的非阻塞版：git 子进程走 `spawn_blocking`，不占 TUI 主线程。
pub(crate) async fn refresh_git_branch_async(app: &mut App) {
    // JoinError（阻塞任务 panic）退化为空串：状态栏字段不值得让整轮失败。
    app.git_branch = tokio::task::spawn_blocking(git_branch_now)
        .await
        .unwrap_or_default();
}

/// Build a permission gate for the given preset (TUI /mode hot-switch).
/// Mirrors `commands::build_permission_gate` but inline (that fn is private to
/// the commands module). `--yolo` / yolo preset short-circuit to None (no gate).
///
/// Unlike the chat/serve/run paths, the TUI injects a `TuiApprover` — the
/// modal-based approver that coordinates with the event loop via `pause`.
/// Without this, an `Ask` decision would call the legacy blocking
/// `prompt_approval` and deadlock against ratatui's raw mode (the original
/// bug: build mode's bash approval never appeared).
pub(crate) fn build_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    preset: dtcloud_code_permission::ModePreset,
    pause: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::agent::PermissionGate>> {
    if yolo
        || (preset.sandbox == dtcloud_code_permission::SandboxMode::DangerFullAccess
            && preset.approval == dtcloud_code_permission::ApprovalPolicy::Never)
    {
        return None;
    }
    // Dual-axis breakdown (Tier 5A): edit auto + command ask for OnRequest.
    let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
        preset.approval,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = dtcloud_code_permission::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    let to_project = config.permissions.persist_target == "project";
    Some(std::sync::Arc::new(
        dtcloud_code_permission::Gate::with_approver(
            policy,
            Some(std::sync::Arc::new(crate::tui::approver::TuiApprover::new(
                pause,
            ))),
        )
        .with_persist_hook(std::sync::Arc::new(move |rule: &str| {
            // AllowAlways 持久化：默认写用户配置 [permissions].allow；
            // [permissions].persist_target = "project" 时写项目配置
            // dtcloud-code.toml（规则随项目走、可入库共享）。失败仅告警
            // （会话内授权不受影响）。
            let result = if to_project {
                dtcloud_code_config::append_permission_allow_rule_to_project(rule)
            } else {
                dtcloud_code_config::append_permission_allow_rule(rule)
            };
            if let Err(e) = result {
                tracing::warn!(rule, error = %e, "persist AllowAlways rule failed");
            }
        })),
    ))
}

/// Build a network egress sandbox for the given preset (TUI /mode hot-switch).
pub(crate) fn build_network_sandbox(
    config: &dtcloud_code_config::Config,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>> {
    let nc = &config.network;
    let default_mode = dtcloud_code_permission::NetworkMode::for_sandbox_mode(sandbox_mode);
    let policy = dtcloud_code_permission::NetworkPolicy::from_config(
        &nc.mode,
        default_mode,
        &nc.allowed_schemes,
        &nc.allowed_hosts,
        &nc.denied_hosts,
    );
    Some(std::sync::Arc::new(policy))
}

/// Try to paste text from the system clipboard.
///
/// Uses `xclip` (X11), `wl-paste` (Wayland), or `powershell` (Windows) via
/// `sh -c`. Returns `None` when no clipboard tool is available or the clipboard
/// is empty. Preserves all whitespace including spaces, tabs and newlines.
pub(crate) fn paste_text_from_clipboard() -> Option<String> {
    let cmds = [
        "xclip -selection clipboard -o 2>/dev/null",
        "wl-paste 2>/dev/null",
        "powershell.exe -NoProfile -Command Get-Clipboard 2>/dev/null",
    ];
    for cmd in &cmds {
        if let Ok(out) = std::process::Command::new("sh").arg("-c").arg(cmd).output() {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout).to_string();
                if !text.is_empty() {
                    return Some(text);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
    use dtcloud_code_core::provider::{Chunk, Provider, Request};
    use dtcloud_code_core::quota_log::UsageLog;
    use dtcloud_code_core::tool::Registry;
    use std::collections::HashMap;

    /// C3 regression: the agent built for `/bg` and `/distill` background
    /// tasks must inherit the parent's `QuotaConfig`. Pre-C3 it was hard-coded
    /// to `QuotaConfig::default()` and silently bypassed the user's
    /// `[quota.*]` enforcement gate. This test asserts the propagated config
    /// survives end-to-end into the spawned Agent's `AgentConfig.quota`.
    #[tokio::test]
    async fn background_agent_inherits_parent_quota_config() {
        struct NoopProvider;
        #[async_trait]
        impl Provider for NoopProvider {
            fn name(&self) -> &str {
                "noop"
            }
            fn model(&self) -> &str {
                "noop-model"
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> dtcloud_code_core::error::Result<
                tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
            > {
                let (tx, rx) = tokio::sync::mpsc::channel(1);
                drop(tx);
                Ok(rx)
            }
        }

        // Build a parent quota with enforcement ON and a known model cap.
        let mut models = HashMap::new();
        models.insert(
            "noop-model".to_string(),
            ModelQuota {
                window: WindowType::Rolling,
                window_hours: 1,
                tokens_per_window: 9_999,
                weekly_tokens: Some(99_999),
            },
        );
        let parent_quota = QuotaConfig {
            quota_enforcement: true,
            models,
        };
        let quota_config = Arc::new(parent_quota.clone());
        let dir = tempfile::TempDir::new().unwrap();
        let quota_log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));

        let provider: Arc<dyn Provider> = Arc::new(NoopProvider);
        let registry = Arc::new(Registry::new());

        // The exact helper the `/bg` and `/distill` spawn sites use.
        let bg = build_background_agent(
            Arc::clone(&provider),
            Arc::clone(&registry),
            Arc::clone(&quota_config),
            Arc::clone(&quota_log),
            "system prompt for bg".to_string(),
        );

        // Inherited enforcement flag and per-model cap must match the parent
        // exactly. Use the public `quota_config()` accessor (C3) so the
        // assertion works without reaching into private fields.
        let roundtrip = bg.quota_config();
        assert!(roundtrip.quota_enforcement, "enforcement must propagate");
        assert_eq!(
            roundtrip
                .models
                .get("noop-model")
                .map(|m| m.tokens_per_window),
            Some(9_999),
            "tokens_per_window must propagate"
        );
        assert_eq!(
            roundtrip
                .models
                .get("noop-model")
                .and_then(|m| m.weekly_tokens),
            Some(99_999),
            "weekly_tokens must propagate"
        );
        // And the log must be attached (Round-2 fix is preserved alongside
        // the new C3 propagation).
        assert!(bg.quota_log().is_some(), "quota_log must remain attached");
    }

    /// C3 regression: when the parent's quota has `quota_enforcement = false`
    /// (the default), the spawned background agent's config must match —
    /// i.e. the helper faithfully forwards whatever it gets. This guards
    /// against a "fix" that hard-coded enforcement=true in the helper.
    #[test]
    fn background_agent_forwards_default_quota_unchanged() {
        let quota_config = Arc::new(QuotaConfig::default());
        let dir = tempfile::TempDir::new().unwrap();
        let quota_log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));

        struct NoopProvider;
        #[async_trait]
        impl Provider for NoopProvider {
            fn name(&self) -> &str {
                "noop"
            }
            fn model(&self) -> &str {
                "noop-model"
            }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> dtcloud_code_core::error::Result<
                tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>,
            > {
                let (tx, rx) = tokio::sync::mpsc::channel(1);
                drop(tx);
                Ok(rx)
            }
        }

        let provider: Arc<dyn Provider> = Arc::new(NoopProvider);
        let registry = Arc::new(Registry::new());
        let bg = build_background_agent(
            Arc::clone(&provider),
            Arc::clone(&registry),
            Arc::clone(&quota_config),
            Arc::clone(&quota_log),
            String::new(),
        );
        assert!(!bg.quota_config().quota_enforcement);
        assert!(bg.quota_config().models.is_empty());
    }

    /// 回归（TUI 阻塞修复）：事件循环内的分支刷新必须与阻塞读取得到**同一个
    /// 值**——`spawn_blocking` 只是换了执行线程，语义不能变。同时覆盖两条
    /// 路径都不 panic（阻塞版用于启动阶段，异步版用于 turn 收尾/命令后）。
    #[tokio::test]
    async fn refresh_git_branch_async_matches_blocking_read() {
        let expected = git_branch_now();
        let mut app = App::new();

        refresh_git_branch_async(&mut app).await;
        assert_eq!(app.git_branch, expected, "异步版必须与阻塞读取一致");

        refresh_git_branch(&mut app);
        assert_eq!(app.git_branch, expected, "阻塞版必须与阻塞读取一致");
    }
}
