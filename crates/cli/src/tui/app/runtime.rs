//! TUI 运行上下文与主事件循环。
//!
//! `TuiRuntime` 把 `TuiSetup` 的各个字段聚合成一个状态结构，
//! 主循环（`run`）、事件分发（`handle_event`）与按键处理
//! （`handle_key_event` / `handle_ctrl_key` / `handle_changes_panel_key`）
//! 都是其方法，避免在拆分出的 handler 之间传递十几个参数。
//! slash/shell 命令处理在 `commands.rs` 的 `impl TuiRuntime` 中。

use super::{capture_tool_outputs, handle_mouse_event, update_active_tool, TuiSetup};
use crate::tui::app_config::{
    build_background_agent, build_gate, build_network_sandbox, discard_selected_file,
    paste_text_from_clipboard, refresh_changes_view, refresh_git_branch_async, run_agent_turn,
    try_paste_clipboard_image,
};
use crate::tui::event::Event;
use crate::tui::state::{App, ChangesView, ChatEntry};
use crate::tui::ui;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::VecDeque;

/// 流式增量合并的重绘间隔：约 20fps。
///
/// 文本/推理增量是每 token 一条的高频事件；不合并会把主线程耗在终端 IO 上。
/// 工具、摘要、终态事件不合并，立即重绘。
const STREAM_DRAW_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// 流式事件的绘制节流器。
///
/// 抽取原因：主 turn 与旁路 turn（`/btw`）此前各写一份节流逻辑，且实现已经
/// 分叉——主 turn 用闭包捕获的 `Option<Instant>`（每轮重置），旁路用
/// `thread_local!` Cell（**跨轮累积**：上一轮刚画过，会让下一轮首个增量被吞，
/// 表现为新 turn 的首个 token 不刷新）。节流状态本就应当每轮独立，现在两边
/// 都用「每轮新建一个实例」。
struct StreamDrawThrottle {
    interval: std::time::Duration,
    last: Option<std::time::Instant>,
}

impl StreamDrawThrottle {
    fn new() -> Self {
        Self {
            interval: STREAM_DRAW_INTERVAL,
            last: None,
        }
    }

    /// 本次事件是否需要重绘；返回 `true` 时已记录本次绘制时间。
    fn should_draw(&mut self, event: &dtcloud_code_core::agent::StreamEvent) -> bool {
        self.should_draw_at(event, std::time::Instant::now())
    }

    /// 可注入当前时间的版本——让节流判定能被确定性单测覆盖。
    fn should_draw_at(
        &mut self,
        event: &dtcloud_code_core::agent::StreamEvent,
        now: std::time::Instant,
    ) -> bool {
        let coalesce = matches!(
            event,
            dtcloud_code_core::agent::StreamEvent::TextDelta(_)
                | dtcloud_code_core::agent::StreamEvent::ReasoningDelta(_)
        );
        if coalesce
            && self
                .last
                .is_some_and(|prev| now.duration_since(prev) < self.interval)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

/// 画一帧——TUI 里所有绘制的唯一入口。
///
/// 审批浮层是用 crossterm 直接画在屏幕上的（见 `approver.rs`），关闭时清掉了
/// 输入框和状态栏那一大片。ratatui 的 draw 是对上一帧的差量，缓冲区里那些
/// 格子并没有变，于是不会被重画——实测授权之后输入框只剩顶边、状态栏缺字，
/// 直到用户打字才零星恢复。浮层关闭时会置标记，这里取到就先 `Terminal::clear`：
/// 它让 ratatui 丢掉上一帧的缓冲，这一帧整屏重画。
pub(crate) fn paint<B: ratatui::backend::Backend>(
    terminal: &mut ratatui::Terminal<B>,
    app: &mut App,
) -> std::io::Result<()> {
    if crate::tui::approver::TuiApprover::take_screen_dirty() {
        terminal.clear()?;
    }
    terminal.draw(|f| ui::render(f, app)).map(|_| ())
}

/// 主循环单次迭代后的流向，精确对应原巨型函数中的 `continue` / `break` /
/// 落尾（fall-through）三种路径，保证重构前后时序一致。
pub(crate) enum LoopFlow {
    /// 对应原循环体中的 `continue`：跳过循环体底部的 should_quit 检查。
    Continue,
    /// 对应原循环体中的 `break`：退出主循环。
    Break,
    /// 落到循环体尾部：执行 `if app.should_quit { break }` 检查。
    CheckQuit,
}

/// TUI 主循环的全部可变状态（由 `TuiSetup` 聚合而来）。
pub(crate) struct TuiRuntime {
    pub(crate) provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider>,
    pub(crate) registry: std::sync::Arc<dtcloud_code_core::tool::Registry>,
    pub(crate) config: dtcloud_code_config::Config,
    pub(crate) yolo: bool,
    /// M3：daemon attach 客户端（/bg 双模式；None = 本地 detached spawn）。
    pub(crate) daemon_bg: Option<crate::commands::attach::AttachClient>,
    pub(crate) quota_log: std::sync::Arc<dtcloud_code_core::quota_log::UsageLog>,
    pub(crate) quota_config: std::sync::Arc<dtcloud_code_config::quota::QuotaConfig>,
    pub(crate) shared_terminal: std::sync::Arc<
        std::sync::Mutex<ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::Stdout>>>,
    >,
    pub(crate) app: crate::tui::state::App,
    pub(crate) rx: tokio::sync::mpsc::UnboundedReceiver<Event>,
    /// 事件发送端克隆：模型生成建议的后台任务经它回传
    /// [`Event::Suggestion`]。
    pub(crate) suggestion_tx: tokio::sync::mpsc::UnboundedSender<Event>,
    pub(crate) pause: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub(crate) base_system_prompt: String,
    pub(crate) plan_registry: std::sync::Arc<dtcloud_code_core::tool::Registry>,
    pub(crate) webui_max_steps: u32,
    pub(crate) webui_max_subagent_depth: u32,
    pub(crate) webui_context_window: u32,
    pub(crate) agent: dtcloud_code_core::agent::Agent,
    /// 旁路会话（/btw）的临时 Agent：空 session id = 不落库；ReadOnly 工具
    /// 集（plan_registry）；None = 尚未开启。随 /btw discard 或 TUI 退出丢弃。
    pub(crate) side_agent: Option<dtcloud_code_core::agent::Agent>,
    /// 旁路 turn 进行中（串行互斥：主/旁路 turn 不并发）。
    pub(crate) side_busy: bool,
    pub(crate) project_key: String,
    pub(crate) extra_dirs: Vec<std::path::PathBuf>,
    pub(crate) current_sandbox_mode: dtcloud_code_permission::SandboxMode,
    /// Code Mode 句柄：/mode 热切时回灌 gate 与宿主防线（切片 3c）。
    pub(crate) codemode: Option<dtcloud_code_tool_codemode::CodeModeHandle>,
    /// Shift+Tab 权限 preset 循环（plan → build → auto → yolo）的当前下标。
    /// 从初始 sandbox mode 推导；/mode 与 Shift+Tab 都会同步更新它。
    pub(crate) current_preset_idx: usize,
    /// 空闲时 Ctrl-C 双击退出的第一次按下时间（None = 未在双击窗口内）。
    pub(crate) last_idle_ctrl_c: Option<std::time::Instant>,
}

impl TuiRuntime {
    pub(crate) fn new(setup: TuiSetup) -> Self {
        let TuiSetup {
            provider,
            registry,
            config,
            yolo,
            daemon_bg,
            quota_log,
            quota_config,
            shared_terminal,
            app,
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
            extra_dirs,
            current_sandbox_mode,
            codemode,
        } = setup;
        let current_preset_idx: usize = match current_sandbox_mode {
            dtcloud_code_permission::SandboxMode::ReadOnly => 0,
            dtcloud_code_permission::SandboxMode::WorkspaceWrite => 1,
            dtcloud_code_permission::SandboxMode::DangerFullAccess => 3,
        };
        Self {
            provider,
            registry,
            config,
            yolo,
            daemon_bg,
            quota_log,
            quota_config,
            shared_terminal,
            app,
            rx,
            suggestion_tx,
            pause,
            base_system_prompt,
            plan_registry,
            webui_max_steps,
            webui_max_subagent_depth,
            webui_context_window,
            agent,
            side_agent: None,
            side_busy: false,
            project_key,
            extra_dirs,
            current_sandbox_mode,
            codemode,
            current_preset_idx,
            last_idle_ctrl_c: None,
        }
    }

    /// Auto-distill trigger (shared with `chat` REPL — see
    /// `commands::auto_distill::check_and_record_auto_distill`). The TUI
    /// was previously silent here; round-2 carry #7 brought it online so
    /// TUI users get the same periodic workflow packaging as REPL users.
    /// The trigger stamps `distill_meta.json` BEFORE handing the task
    /// off, so a session crash mid-spawn can't double-fire next launch.
    pub(crate) async fn trigger_auto_distill(&mut self) {
        let now_secs: i64 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        match crate::commands::auto_distill::check_and_record_auto_distill(now_secs).await {
            crate::commands::auto_distill::AutoDistillOutcome::Spawn {
                interval_days,
                task,
                ..
            } => {
                // Build a minimal agent for the background distill (same
                // pattern the `/distill` slash command uses; see
                // build_background_agent). TUI shares the foreground's
                // quota log + provider + registry so spawned runs respect
                // the same gates and quotas.
                let bg_provider = self.provider.clone();
                let bg_registry = self.registry.clone();
                let bg_quota_config = std::sync::Arc::clone(&self.quota_config);
                let bg_quota_log = std::sync::Arc::clone(&self.quota_log);
                self.app.entries.push(ChatEntry::System(format!(
                    "[auto-distill spawned: interval {interval_days}d; 用 /bg list 查进度]"
                )));
                tokio::spawn(async move {
                    let mut da = build_background_agent(
                        bg_provider,
                        bg_registry,
                        bg_quota_config,
                        bg_quota_log,
                        task,
                    );
                    let _ = da
                        .run("Auto-distill recent workflows and package high-confidence patterns as skills.")
                        .await;
                });
            }
            crate::commands::auto_distill::AutoDistillOutcome::Skip(reason) => {
                // Don't pollute the TUI status line with skip messages when
                // auto-distill is disabled in config; only surface the
                // interval-driven skips so users can see why it's silent.
                if !reason.contains("auto disabled") {
                    self.app.entries.push(ChatEntry::System(format!(
                        "[auto-distill skipped: {reason}]"
                    )));
                }
            }
        }
    }

    /// 主事件循环：渲染 → 收事件 → 分发，直到 should_quit。
    pub(crate) async fn run(&mut self) -> anyhow::Result<()> {
        loop {
            self.app.animation_frame = self.app.animation_frame.wrapping_add(1);
            self.draw();

            if let Some(ev) = self.rx.recv().await {
                match self.handle_event(ev).await? {
                    LoopFlow::Continue => continue,
                    LoopFlow::Break => break,
                    LoopFlow::CheckQuit => {}
                }
            }

            if self.app.should_quit {
                break;
            }
        }
        // 退出前把仍存活的后台任务报出来（只报告，不终止）。
        dtcloud_code_tool_builtin::bg_registry::report_surviving();
        Ok(())
    }

    /// 重绘（忽略绘制错误），对应原循环顶部与流式回调中的 `.ok()` 画法。
    pub(crate) fn draw(&mut self) {
        let shared_terminal = &self.shared_terminal;
        let app = &mut self.app;
        paint(
            &mut shared_terminal.lock().unwrap_or_else(|e| e.into_inner()),
            app,
        )
        .ok();
    }

    /// 重绘（`?` 传播错误），对应原面板消费后与 agent turn 前的画法。
    pub(crate) fn draw_strict(&mut self) -> anyhow::Result<()> {
        let shared_terminal = &self.shared_terminal;
        let app = &mut self.app;
        paint(
            &mut shared_terminal.lock().unwrap_or_else(|e| e.into_inner()),
            app,
        )?;
        Ok(())
    }

    async fn handle_event(&mut self, ev: Event) -> anyhow::Result<LoopFlow> {
        match ev {
            Event::Key(key) => self.handle_key_event(key).await,
            Event::Mouse(mouse) => {
                handle_mouse_event(&mut self.app, mouse);
                Ok(LoopFlow::CheckQuit)
            }
            Event::Suggestion(text) => {
                // 模型建议落地（异步到达，守卫必须重验）：仅当空闲、输入仍
                // 为空时覆盖当前建议；用户已开始打字 / 有 turn 在跑则丢弃。
                // 模型建议只做占位（Tab 填入），**不进自动驾驶链**——模型
                // 总能生成「下一条」，链会变成无界循环。
                let idle = !self.app.turn_status.as_ref().is_some_and(|s| s.is_active());
                if idle && self.app.input.is_empty() && self.app.suggestion.is_none() {
                    self.app.suggestion = Some(text);
                    self.draw();
                }
                Ok(LoopFlow::CheckQuit)
            }
        }
    }

    async fn handle_key_event(&mut self, key: KeyEvent) -> anyhow::Result<LoopFlow> {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            self.handle_ctrl_key(key).await;
        }

        if self.app.should_quit {
            return Ok(LoopFlow::Break);
        }

        // While the changes panel is open, navigation keys drive
        // the panel (scroll / switch view / close) and are NOT
        // forwarded to the chat input or the agent turn.
        if self.app.show_changes && self.handle_changes_panel_key(key) {
            self.draw_strict()?;
            return Ok(LoopFlow::Continue);
        }

        // Shift+Tab — 循环权限 preset（plan → build → auto → yolo），
        // 与 `/mode <name>` 走同一条 Gate+Sandbox+Network 重建路径
        // （对标 Codex `EscalationPermissions` 的运行时升级/降级；
        // crossterm 把 Shift+Tab 报为 BackTab）。
        if key.code == KeyCode::BackTab {
            self.cycle_permission_preset();
            return Ok(LoopFlow::Continue);
        }

        // Ctrl+/ — 主/旁路视图切换（MiniMax side conversations 的 /side
        // 键位）。旁路会话尚不存在时给出开启提示。三种到达形态见
        // `is_side_view_toggle`。
        if super::keys::is_side_view_toggle(&key) {
            if self.app.toggle_side_view() {
                let target = if self.app.side_view {
                    "旁路会话"
                } else {
                    "主会话"
                };
                self.app
                    .visible_entries_mut()
                    .push(ChatEntry::System(format!("已切换到{target}视图。")));
            } else {
                self.app.entries.push(ChatEntry::System(
                    "没有旁路会话——用 /btw <问题> 开启临时旁路问答。".into(),
                ));
            }
            self.draw_strict()?;
            return Ok(LoopFlow::Continue);
        }

        if let Some(user_input) = self.app.handle_key(key) {
            // New turn: snap the transcript back to the tail so
            // fresh output is visible rather than staying parked
            // at a historical scroll offset.
            self.app.chat_scroll = 0;
            if self.app.should_quit {
                return Ok(LoopFlow::Break);
            }
            // 旁路视图：文本直接进旁路会话（v1 串行）；斜杠命令不旁路——
            // 回主视图执行（/btw 自身除外，走主分发以复用其 discard/帮助语义）。
            if self.app.side_view {
                if !user_input.starts_with('/') {
                    self.execute_side_turn(&user_input).await?;
                    return Ok(LoopFlow::CheckQuit);
                }
                if !user_input.starts_with("/btw") {
                    self.app.input = user_input;
                    self.app.cursor_pos = self.app.input.len();
                    self.app.side_entries.push(ChatEntry::System(
                        "旁路会话不支持斜杠命令——回主视图（Ctrl+/）执行，或继续旁路提问。".into(),
                    ));
                    return Ok(LoopFlow::Continue);
                }
            }
            match self.dispatch_user_input(&user_input).await? {
                super::commands::InputFlow::Handled => Ok(LoopFlow::Continue),
                super::commands::InputFlow::AgentTurn => {
                    // 用户提交 = 新一条自动驾驶链（auto 轮数从 0 起计）。
                    self.app.autopilot_turns = 0;
                    self.execute_turn(&user_input).await?;
                    self.run_autopilot().await?;
                    Ok(LoopFlow::CheckQuit)
                }
            }
        } else {
            Ok(LoopFlow::CheckQuit)
        }
    }

    async fn handle_ctrl_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('d') => {
                self.app.should_quit = true;
            }
            KeyCode::Char('o') => {
                self.toggle_changes_panel();
            }
            KeyCode::Char('g') | KeyCode::Char('G') => {
                // Ctrl+Shift+G — toggle Git changes panel
                // (only when Shift is also held)
                if key.modifiers.contains(KeyModifiers::SHIFT) {
                    self.toggle_changes_panel();
                }
            }
            KeyCode::Char('v') => {
                self.paste_from_clipboard().await;
            }
            KeyCode::Char('c') => {
                // 空闲时 Ctrl-C 双击退出（Windows 终端惯例）。turn 进行期间
                // 主循环不消费按键（取消由 run_turn_with_ui 的 select 处理）；
                // 审批模态活跃时忽略，避免误退出。
                if self.pause.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                if self.app.turn_status.as_ref().is_some_and(|s| s.is_active()) {
                    return;
                }
                let now = std::time::Instant::now();
                match self.last_idle_ctrl_c {
                    Some(t) if now.duration_since(t) < std::time::Duration::from_secs(2) => {
                        self.app.should_quit = true;
                    }
                    _ => {
                        self.last_idle_ctrl_c = Some(now);
                        self.app.entries.push(ChatEntry::System(
                            "再按一次 Ctrl-C 退出（Ctrl-D 直接退出）。".to_string(),
                        ));
                    }
                }
            }
            _ => {}
        }
    }

    /// 开关 changes 面板；打开时刷新数据并复位滚动，保证面板反映
    /// 当前工作区而非过期快照。
    fn toggle_changes_panel(&mut self) {
        let opening = !self.app.show_changes;
        self.app.show_changes = opening;
        if opening {
            // Refresh whichever view is active so the
            // panel reflects the current working tree,
            // not a stale snapshot.
            self.app.diff_scroll = 0;
            refresh_changes_view(&mut self.app, &self.agent);
        }
    }

    async fn paste_from_clipboard(&mut self) {
        // 输入被编辑：未填入的建议作废；退出历史浏览态。
        self.app.invalidate_suggestion();
        self.app.exit_history_browsing();
        // 剪贴板读取是子进程（xclip / wl-paste / powershell），Windows 上
        // powershell 启动可达秒级——必须离开 TUI 主线程，否则按键处理期
        // 界面完全冻住。两次读取都走 spawn_blocking。
        // 先尝试粘贴图片（截屏等二进制内容）
        let image = tokio::task::spawn_blocking(try_paste_clipboard_image)
            .await
            .ok()
            .flatten();
        if let Some(image_path) = image {
            self.app
                .entries
                .push(ChatEntry::System(format!("[image pasted: {image_path}]")));
            self.app.input = format!("read_image {{\"path\": \"{image_path}\"}}");
            self.app.cursor_pos = self.app.input.len();
        } else {
            // 文本粘贴: 从系统剪贴板读入, 保留所有空格/缩进
            let text = tokio::task::spawn_blocking(paste_text_from_clipboard)
                .await
                .ok()
                .flatten();
            if let Some(text) = text {
                let trimmed = text.trim_end_matches('\n');
                for ch in trimmed.chars() {
                    self.app.input.insert(self.app.cursor_pos, ch);
                    self.app.cursor_pos += ch.len_utf8();
                }
            }
        }
    }

    /// changes 面板打开时的导航按键处理；返回 true 表示按键已被面板消费。
    fn handle_changes_panel_key(&mut self, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Up => {
                if self.app.changes_view == ChangesView::Files {
                    self.app.files_selected = self.app.files_selected.saturating_sub(1);
                } else {
                    self.app.diff_scroll = self.app.diff_scroll.saturating_sub(1);
                }
                true
            }
            KeyCode::Down => {
                if self.app.changes_view == ChangesView::Files {
                    let max = self.app.files_list.len().saturating_sub(1);
                    if self.app.files_selected < max {
                        self.app.files_selected += 1;
                    }
                } else {
                    self.app.diff_scroll = self.app.diff_scroll.saturating_add(1);
                }
                true
            }
            KeyCode::PageUp => {
                self.app.diff_scroll = self.app.diff_scroll.saturating_sub(10);
                true
            }
            KeyCode::PageDown => {
                self.app.diff_scroll = self.app.diff_scroll.saturating_add(10);
                true
            }
            KeyCode::Home => {
                if self.app.changes_view == ChangesView::Files {
                    self.app.files_selected = 0;
                } else {
                    self.app.diff_scroll = 0;
                }
                true
            }
            KeyCode::End => {
                if self.app.changes_view == ChangesView::Files {
                    self.app.files_selected = self.app.files_list.len().saturating_sub(1);
                } else {
                    self.app.diff_scroll = self.app.diff_text.lines().count();
                }
                true
            }
            KeyCode::Tab => {
                // Cycle Diff → Files → Log → Diff. Refresh the
                // incoming view's data so it stays fresh.
                self.app.changes_view = match self.app.changes_view {
                    ChangesView::Diff => ChangesView::Files,
                    ChangesView::Files => ChangesView::Log,
                    ChangesView::Log => ChangesView::Diff,
                };
                self.app.diff_scroll = 0;
                self.app.files_selected = 0;
                refresh_changes_view(&mut self.app, &self.agent);
                true
            }
            // `d` discards the highlighted file's changes in the
            // Files view (Edit History per-file裁决). Tracked files
            // restore to HEAD; untracked files are deleted. We do
            // NOT touch the file in Diff/Log views — `d` there is
            // inert so users don't lose work by mispressing while
            // scrolling.
            KeyCode::Char('d') if self.app.changes_view == ChangesView::Files => {
                discard_selected_file(&mut self.app, &self.agent);
                true
            }
            // `a` accepts the highlighted file (no-op, just clears
            // the highlight by leaving the list — the file is
            // kept as-is). Mirrors ZCode's accept/discard pair
            // so users have a symmetric key binding.
            KeyCode::Char('a') if self.app.changes_view == ChangesView::Files => {
                // No-op: accept means "keep". We just move the
                // selection down so the user can裁决 the next file.
                let max = self.app.files_list.len().saturating_sub(1);
                if self.app.files_selected < max {
                    self.app.files_selected += 1;
                }
                true
            }
            KeyCode::Esc => {
                self.app.show_changes = false;
                true
            }
            KeyCode::Char('q') | KeyCode::Char('Q') => {
                self.app.show_changes = false;
                true
            }
            _ => false,
        }
    }

    /// Shift+Tab：循环到下一个权限 preset 并应用。
    fn cycle_permission_preset(&mut self) {
        let presets = dtcloud_code_permission::ModePreset::all();
        self.current_preset_idx = (self.current_preset_idx + 1) % presets.len();
        let preset = presets[self.current_preset_idx];
        self.apply_mode_preset(preset);
        self.app.entries.push(ChatEntry::System(format!(
            "模式已切换 → {} (Shift+Tab 循环)",
            preset.label()
        )));
    }

    /// 应用权限 preset：重建 Gate + Sandbox + NetworkSandbox 并挂到 agent。
    /// Shift+Tab 与 `/mode <name>` 共用这条路径。
    pub(crate) fn apply_mode_preset(&mut self, preset: dtcloud_code_permission::ModePreset) {
        self.current_sandbox_mode = preset.sandbox;
        let gate = build_gate(&self.config, self.yolo, preset, self.pause.clone());
        let sb = crate::commands::build_sandbox_with_extras(
            &self.config,
            preset.sandbox,
            &self.extra_dirs,
        );
        let net = build_network_sandbox(&self.config, preset.sandbox);
        self.agent.set_permission_gate(gate);
        self.agent.set_sandbox(sb);
        self.agent.set_network_sandbox(net);
        // Batch 7.1 切片 3c：/mode 热切回灌 codemode——gate 与宿主防线
        // （sandbox + approval_lock）与 agent 保持同源，修复已知限制
        // （此前 TUI 热切后 codemode 手里的 gate/沙箱与主链脱钩）。
        if let Some(handle) = &self.codemode {
            handle.set_gate(self.agent.permission_gate_arc());
            handle.set_nested_guard(self.agent.nested_guard_context());
        }
    }

    /// 跑一轮 agent turn 并在流式事件里推进活跃工具指示 + 重绘。
    /// `/skill` 与普通输入共用这条路径；含 Esc / Ctrl-C 取消接线
    /// （select 事件通道 → cancel agent 的 cancel token）。
    pub(crate) async fn run_turn_with_ui(
        &mut self,
        input: &str,
    ) -> anyhow::Result<crate::tui::app_config::TurnRunResult> {
        self.app.turn_status = Some(dtcloud_code_core::agent::TurnStatus::Running);
        self.app.turn_summary = None;
        let cancel_token = self.agent.cancel_token();
        let esc_closes_panel = self.app.show_changes;
        let turn_result = {
            // 字段级拆分借用：turn future 占 agent/app/shared_terminal，
            // select 的另一分支要同时读 rx / pause，不能走 &mut self 方法。
            let mut pending_tools = VecDeque::new();
            // 文本/推理增量是每 token 一条的高频事件：合并为约 20fps 重绘，
            // 避免终端 IO 挤占流式期间的主线程。工具、摘要、终态事件立即重绘；
            // turn 返回后主循环顶部还会再画一次最终状态，丢弃的末次增量不会
            // 留下过期画面。
            let mut throttle = StreamDrawThrottle::new();
            let app = &mut self.app;
            let shared_terminal = &self.shared_terminal;
            let agent = &mut self.agent;
            let rx = &mut self.rx;
            let pause = &self.pause;
            let turn = run_agent_turn(agent, input, move |event| {
                update_active_tool(app, &mut pending_tools, event);
                if !throttle.should_draw(event) {
                    return;
                }
                paint(
                    &mut shared_terminal.lock().unwrap_or_else(|e| e.into_inner()),
                    app,
                )
                .ok();
            });
            tokio::pin!(turn);
            let mut rx_open = true;
            loop {
                tokio::select! {
                    r = &mut turn => break r,
                    maybe_ev = rx.recv(), if rx_open => {
                        match maybe_ev {
                            Some(Event::Key(key))
                                if Self::is_cancel_key(&key, esc_closes_panel) =>
                            {
                                // 审批模态活跃时 crossterm 事件源归模态
                                // 所有——不从这里偷事件触发取消。
                                if !pause.load(std::sync::atomic::Ordering::SeqCst) {
                                    cancel_token.cancel();
                                }
                            }
                            Some(_) => {}
                            None => rx_open = false,
                        }
                    }
                }
            }
        };
        // cancel token 是粘性的：取消过必须换新，否则下一轮 turn 会在
        // turn.rs 首个 is_cancelled 检查处立即返回 Cancelled。
        if cancel_token.is_cancelled() {
            self.agent.reset_cancel_token();
        }
        turn_result
    }

    /// turn 运行期间的取消键判定：Ctrl-C，或 changes 面板未打开时的 Esc。
    /// raw mode 下 ISIG 关闭，Ctrl-C 不产生 SIGINT，只是普通按键事件。
    /// 面板打开时 Esc 保留「关面板」语义（面板键在 turn 结束后由主循环
    /// 消费），此时只有 Ctrl-C 取消，避免误杀 turn。
    fn is_cancel_key(key: &KeyEvent, esc_closes_panel: bool) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char('c')) {
            return true;
        }
        matches!(key.code, KeyCode::Esc) && !esc_closes_panel
    }

    /// 执行一轮普通用户输入的 agent turn：Plan/Build 模式切换、
    /// thinking 指示、逐轮统计摘要、状态栏刷新。
    async fn execute_turn(&mut self, user_input: &str) -> anyhow::Result<()> {
        self.draw_strict()?;

        // Apply the current mode to the agent before running the turn:
        // Plan mode hides write tools from the registry and augments the
        // system prompt with a read-only constraint; Build mode restores
        // the full registry and the original system prompt.
        let plan_mode = self.app.mode.denies_writes();
        if plan_mode {
            self.agent
                .set_tool_registry(std::sync::Arc::clone(&self.plan_registry));
            let base_system_prompt = &self.base_system_prompt;
            self.agent.set_system_prompt(format!(
                "{base_system_prompt}\n\n\
                 NOTE: You are in PLAN mode — read-only. Write-capable tools \
                 (write_file, edit_file, move_file, bash) are not available. \
                 Do not attempt to create, modify, or delete files. Investigate \
                 using the read-only tools and report findings only."
            ));
            self.app.entries.push(ChatEntry::System(
                "Plan mode: write tools hidden from the agent.".to_string(),
            ));
        } else {
            self.agent
                .set_tool_registry(std::sync::Arc::clone(&self.registry));
            self.agent
                .set_system_prompt(self.base_system_prompt.clone());
        }

        // Snapshot stats before the turn so we can compute
        // per-turn deltas (rounds / tools / tokens / cache).
        let (r0, t0, p0, c0, cache0) = self.agent.session_stats();
        let turn_start = std::time::Instant::now();

        // ── Thinking indicator ──
        // Push a Thinking entry so the user sees "🤔 思考中..." with
        // a live elapsed-time clock. The elapsed time is computed
        // from start_time at render time, so it updates on every
        // redraw. After run_agent_turn returns, the event loop
        // will redraw with the correct elapsed time shown.
        self.app.entries.push(ChatEntry::Thinking {
            start_time: std::time::Instant::now(),
        });
        self.app.turn_status = Some(dtcloud_code_core::agent::TurnStatus::Running);
        self.app.turn_summary = None;
        // 新 turn 开始：上一轮的建议作废（提交路径里已清过一次，这里兜底
        // 覆盖 /skill 等不经 handle_key 的提交）。
        self.app.invalidate_suggestion();
        // Clear any active tool left over from a previous turn.
        self.app.active_tool = None;

        // ── Esc / Ctrl-C 取消接线 ──
        // 主循环在 turn 的 .await 上停驻时不消费 rx（approver.rs 模块注释
        // 有说明），所以这里把 turn future 与事件通道 select：读到
        // Esc / Ctrl-C 就取消 agent 的 cancel token——core 侧每轮
        // is_cancelled 检查、drain_stream 的 select、工具执行的 select
        // 都会接住它并把 CoreError::Cancelled 传播上来，
        // run_agent_turn 将其渲染为 "Cancelled." 条目。turn 期间的其它
        // 按键丢弃（现状是堆在通道里等 turn 结束才处理，行为本就未定义）。
        // 取消接线（Esc / Ctrl-C → cancel token）在 run_turn_with_ui 内，
        // 与 `/skill` 路径共用同一实现。
        let turn_result = self.run_turn_with_ui(user_input).await;

        match turn_result {
            Ok(turn_result) => {
                self.app.turn_status = Some(turn_result.status);
                for entry in turn_result.entries {
                    self.app.entries.push(entry);
                }
                // Pipe tool outputs to bottom panel
                capture_tool_outputs(&self.agent, &mut self.app);
            }
            Err(e) => {
                self.app.turn_status = Some(dtcloud_code_core::agent::TurnStatus::Failed);
                self.app
                    .entries
                    .push(ChatEntry::System(format!("Error: {e}")));
            }
        }
        self.app.active_tool = None;

        // ── 下一步建议（[chat].prompt_suggestions，对标 MiniMax Code）──
        // turn 落定且输入框为空时，本地规则从本轮结果推导「可能想说的下一句」，
        // 空输入框里灰色显示、Tab 整句填入（keys.rs 的 Tab 臂）。打字即失效。
        // 首期是确定性规则；模型生成只需替换这一个调用点（见 suggestion.rs）。
        if self.config.chat.prompt_suggestions && self.app.input.is_empty() {
            let outcome = super::suggestion::TurnOutcome {
                status: self
                    .app
                    .turn_status
                    .unwrap_or(dtcloud_code_core::agent::TurnStatus::Completed),
                summary: self.app.turn_summary.as_ref(),
                last_prompt: Some(self.agent.last_prompt().unwrap_or_default()),
            };
            self.app.suggestion = super::suggestion::next_suggestion(&outcome);
        }

        // ── turn 结束自动 checkpoint（[checkpoint].auto）──
        // 有文件改动即打本地 tag（dtcloud/cp-*，不随 push 上远端），可
        // /checkpoint restore 跨多步回滚——自动提交只保单步（/undo），两者互补。
        // 非git 目录每轮都会失败：错误只进日志，绝不刷会话。
        if self.config.checkpoint.auto {
            if let Some(summary) = self.app.turn_summary.as_ref() {
                if !summary.files_changed.is_empty() {
                    let cwd =
                        std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
                    // 摘要 = 本轮任务的首行（截 60 字符），对齐 /checkpoint 手动打点
                    // 的「命令参数」语义。
                    let text = dtcloud_code_core::checkpoint::summary_from_prompt(user_input);
                    let result = tokio::task::spawn_blocking(move || {
                        dtcloud_code_core::checkpoint::create_checkpoint(&cwd, &text)
                    })
                    .await
                    .unwrap_or_else(|e| Err(format!("checkpoint task failed: {e}")));
                    match result {
                        Ok(entry) => self.app.entries.push(ChatEntry::System(format!(
                            "⚑ 已自动创建检查点 {}（/checkpoint restore {} 可回滚）",
                            entry.id, entry.id
                        ))),
                        Err(e) => tracing::debug!(error = %e, "auto-checkpoint skipped"),
                    }
                }
            }
        }

        // ── 模型生成建议（[chat].model_suggestions，默认关）──
        // 规则建议的增强层：turn 成功结束后后台用当前模型生成「下一个可能的
        // 输入」，经 Event::Suggestion 回传（异步，不阻塞主循环）。到达时
        // 重验空闲与空输入，且只做占位——不进自动驾驶链（模型总能生成下
        // 一条，链会无界）。MiniMax 同款语义；成本可见故默认关。
        if self.config.chat.model_suggestions
            && self.config.chat.prompt_suggestions
            && self.app.turn_status == Some(dtcloud_code_core::agent::TurnStatus::Completed)
        {
            let provider = std::sync::Arc::clone(&self.provider);
            let tx = self.suggestion_tx.clone();
            let last_prompt = self.agent.last_prompt().unwrap_or_default().to_string();
            tokio::spawn(async move {
                let system = "\
You suggest the user's likely NEXT message to a coding agent, based on what \
just happened. Reply with ONE short line (at most 80 characters), in the \
same language as the conversation, no quotes, no explanation, no list.";
                let user = format!(
                    "The user just asked:\n{last_prompt}\n\nWrite the single most likely \
                     follow-up message the user would send next. One line only."
                );
                let request = dtcloud_code_core::provider::Request {
                    messages: std::sync::Arc::new(vec![
                        dtcloud_code_core::message::Message::system(system),
                        dtcloud_code_core::message::Message::user(user),
                    ]),
                    tools: std::sync::Arc::new(Vec::new()),
                    model: None,
                    reasoning_effort: None,
                    // 生成的是一句话，硬顶成本。
                    max_tokens: Some(64),
                };
                let cancel = tokio_util::sync::CancellationToken::new();
                let attempt = tokio::time::timeout(std::time::Duration::from_secs(8), async {
                    let resp = provider.complete(request, &cancel).await?;
                    Ok::<_, dtcloud_code_core::error::CoreError>(resp.text)
                })
                .await;
                let Ok(Ok(text)) = attempt else {
                    return; // 超时 / provider 失败：保留规则建议，静默放弃。
                };
                if let Some(parsed) = super::suggestion::parse_model_suggestion(&text) {
                    let _ = tx.send(Event::Suggestion(parsed));
                }
            });
        }

        // ── End thinking ──
        // Remove the now-stale Thinking entry.
        self.app
            .entries
            .retain(|e| !matches!(e, ChatEntry::Thinking { .. }));

        // 优先使用 core 的结构化摘要；异常终止时回退到本地计数差值。
        // 这里只借用、不 take：turn 结束后的自动驾驶推送判断
        // （run_autopilot → push_after_turn）还要靠它知道本轮改没改文件。
        // 下一轮开始时会被重置。
        let (r1, t1, p1, c1, cache1) = self.agent.session_stats();
        let streamed = self.app.turn_summary.clone();
        let rounds = streamed
            .as_ref()
            .map_or_else(|| r1.saturating_sub(r0), |s| s.rounds);
        let tools = streamed
            .as_ref()
            .map_or_else(|| t1.saturating_sub(t0), |s| s.tool_calls);
        let prompt_tokens = streamed
            .as_ref()
            .map_or_else(|| p1.saturating_sub(p0), |s| s.prompt_tokens);
        let completion_tokens = streamed
            .as_ref()
            .map_or_else(|| c1.saturating_sub(c0), |s| s.completion_tokens);
        let cached_tokens = streamed
            .as_ref()
            .map_or_else(|| cache1.saturating_sub(cache0), |s| s.cached_tokens);
        let cached_pct = cached_tokens
            .saturating_mul(100)
            .checked_div(prompt_tokens)
            .unwrap_or(0)
            .min(100) as u8;
        self.app.entries.push(ChatEntry::Summary {
            rounds,
            tools,
            duration: streamed.as_ref().map_or_else(
                || turn_start.elapsed(),
                |s| std::time::Duration::from_millis(s.duration_ms),
            ),
            tokens: prompt_tokens.saturating_add(completion_tokens),
            cached_pct,
            files_changed: streamed
                .as_ref()
                .map_or_else(Vec::new, |s| s.files_changed.clone()),
            commands: streamed.map_or_else(Vec::new, |s| s.commands),
        });

        self.app.recent_changes = self
            .agent
            .git_workflow
            .as_ref()
            .map(|wf| {
                wf.log(20)
                    .iter()
                    .map(|e| format!("{} {}", e.sha, e.subject))
                    .collect()
            })
            .unwrap_or_default();

        // Refresh status-bar dynamic fields after the turn:
        // accumulated token usage + git branch (commits may
        // change branch via auto-commit workflow).
        let (p, c) = self.agent.token_usage();
        self.app.tokens_used = p.saturating_add(c);
        refresh_git_branch_async(&mut self.app).await;
        // Refresh task chain tree from registry after each turn.
        self.app.refresh_task_tree();
        Ok(())
    }

    /// 旁路会话的一轮 turn（/btw）：在临时 Agent（ReadOnly 工具集、不落库）
    /// 上执行一轮问答，流式重绘旁路转录。串行互斥：主 turn 期间按键本就不
    /// 消费、旁路 turn 期间 `side_busy` 拦截新的 /btw——两侧永不并发。
    /// Esc / Ctrl-C 取消当前旁路回答（对话上下文保留，可继续追问）。
    pub(crate) async fn execute_side_turn(&mut self, prompt: &str) -> anyhow::Result<()> {
        if self.side_busy {
            anyhow::bail!("side turn already in flight");
        }
        let agent = self.side_agent.get_or_insert_with(|| {
            crate::tui::app_config::build_side_agent(
                std::sync::Arc::clone(&self.provider),
                std::sync::Arc::clone(&self.plan_registry),
                std::sync::Arc::clone(&self.quota_config),
                std::sync::Arc::clone(&self.quota_log),
            )
        });
        agent.reset_cancel_token();
        let side_cancel = agent.cancel_token();
        let esc_closes_panel = self.app.show_changes;
        self.app
            .side_entries
            .push(ChatEntry::user(prompt.to_string()));
        self.app.side_entries.push(ChatEntry::Thinking {
            start_time: std::time::Instant::now(),
        });
        self.side_busy = true;

        // 字段级拆分借用：turn future 持有 &mut side_agent 与 &mut app（经
        // Box::pin 存活），select 的另一分支借 self.rx / self.pause——不相交
        // 字段，编译器允许。Esc 分支经 cancel token 触发取消。
        let mut turn = {
            let app = &mut self.app;
            let shared_terminal = &self.shared_terminal;
            // 每轮独立节流（此前的 thread_local 会跨轮累积）。
            let mut throttle = StreamDrawThrottle::new();
            Box::pin(run_agent_turn(agent, prompt, move |event| {
                if !throttle.should_draw(event) {
                    return;
                }
                paint(
                    &mut shared_terminal.lock().unwrap_or_else(|e| e.into_inner()),
                    app,
                )
                .ok();
            }))
        };
        let mut rx_open = true;
        let result = loop {
            tokio::select! {
                r = &mut turn => break r,
                maybe_ev = self.rx.recv(), if rx_open => {
                    match maybe_ev {
                        Some(Event::Key(key))
                            if Self::is_cancel_key(&key, esc_closes_panel) =>
                        {
                            if !self.pause.load(std::sync::atomic::Ordering::SeqCst) {
                                side_cancel.cancel();
                            }
                        }
                        Some(_) => {}
                        None => rx_open = false,
                    }
                }
            }
        };
        self.side_busy = false;
        // turn future 持有 &mut self.app / &mut side_agent——先 drop 掉再写
        // 旁路转录（主路径在同作用域内不写，无此问题）。
        drop(turn);
        let turn_result = result.unwrap_or_else(|_| crate::tui::app_config::TurnRunResult {
            entries: Vec::new(),
            status: dtcloud_code_core::agent::TurnStatus::Failed,
        });
        self.app
            .side_entries
            .retain(|e| !matches!(e, ChatEntry::Thinking { .. }));
        for entry in turn_result.entries {
            self.app.side_entries.push(entry);
        }
        Ok(())
    }

    /// 自动驾驶链（`/autopilot on`）：刚落定的 turn 先推送其自动提交，然后
    /// 把建议直接作为下一轮输入执行，循环到停止条件（见 `app/autopilot.rs`
    /// 模块文档：无建议 / 失败 / 取消 / 轮数上限 / 斜杠建议）。
    ///
    /// 链内 Esc / Ctrl-C 会取消当前 turn（`run_turn_with_ui` 的 select 路径），
    /// `Cancelled` 终态在循环顶被识别并停链——用户永远可以用 Esc 叫停。
    async fn run_autopilot(&mut self) -> anyhow::Result<()> {
        if !self.app.autopilot {
            return Ok(());
        }
        // 刚落定的这一轮（用户提交的）也可能产生了自动提交——先推。
        self.push_after_turn().await;
        loop {
            let status = self
                .app
                .turn_status
                .unwrap_or(dtcloud_code_core::agent::TurnStatus::Completed);
            let suggestion = self.app.suggestion.clone();
            match super::autopilot::autopilot_next(
                status,
                suggestion.as_deref(),
                self.app.autopilot_turns,
                self.app.autopilot_max,
            ) {
                super::autopilot::AutoAction::Stop(note) => {
                    match note {
                        // 斜杠建议不自动执行：填回输入框待用户确认。
                        None => {
                            if let Some(s) = suggestion {
                                self.app.input = s;
                                self.app.cursor_pos = self.app.input.len();
                            }
                            self.app.entries.push(ChatEntry::System(
                                "♾ 建议是斜杠命令，已填入输入框待你确认；自动驾驶停止。".into(),
                            ));
                        }
                        Some(message) => {
                            self.app.suggestion = None;
                            self.app
                                .entries
                                .push(ChatEntry::System(message.to_string()));
                        }
                    }
                    break;
                }
                super::autopilot::AutoAction::Run(suggestion) => {
                    self.app.suggestion = None;
                    self.app.autopilot_turns += 1;
                    self.app.entries.push(ChatEntry::System(format!(
                        "♾ 自动驾驶 #{}：{suggestion}",
                        self.app.autopilot_turns
                    )));
                    self.execute_turn(&suggestion).await?;
                    self.push_after_turn().await;
                }
            }
        }
        Ok(())
    }

    /// 把本轮的自动提交推上远端（`GitWorkflow::push_auto`，阻塞子进程调用 →
    /// `spawn_blocking`）。结果只在有意义时打进会话（`autopilot::push_note`）；
    /// 任何失败都不打断链。
    ///
    /// 依赖 `app.turn_summary` 在 `execute_turn` 返回之后仍然在——`execute_turn`
    /// 结尾渲染摘要行时曾把它 `take()` 走，这里读到的就永远是空，推送静默跳过
    /// （2026-11-28 在伪终端里用 mock 模型跑真实 turn 才发现：本地领先 1 个
    /// 提交、远端没动、没有任何提示）。
    async fn push_after_turn(&mut self) {
        let Some(status) = self.app.turn_status else {
            return;
        };
        if !super::autopilot::should_push_after(status, self.app.turn_summary.as_ref()) {
            return;
        }
        let Some(wf) = self.agent.git_workflow.clone() else {
            return;
        };
        let outcome = tokio::task::spawn_blocking(move || wf.push_auto())
            .await
            .unwrap_or_else(|e| Err(format!("push task failed: {e}")))
            .unwrap_or_else(dtcloud_code_core::git_workflow::PushOutcome::Failed);
        if let Some(note) = super::autopilot::push_note(&outcome) {
            self.app.entries.push(ChatEntry::System(note));
        }
    }
}

/// `paint` 与审批浮层的配合：浮层直接改过屏幕之后，下一帧必须整屏重画。
#[cfg(test)]
mod tests {
    use super::paint;
    use crate::tui::approver::TuiApprover;
    use crate::tui::state::App;
    use ratatui::backend::Backend;
    use ratatui::buffer::Cell;
    use ratatui::layout::{Position, Size};
    use ratatui::Terminal;
    use std::io;

    /// 包一层的 TestBackend：数每一帧真正送到终端的格子数。差量为零时
    /// ratatui 什么都不送——这正是浮层清掉的那片屏幕迟迟不恢复的原因。
    struct CountingBackend {
        inner: ratatui::backend::TestBackend,
        cells: usize,
    }

    impl CountingBackend {
        fn new() -> Self {
            Self {
                inner: ratatui::backend::TestBackend::new(40, 12),
                cells: 0,
            }
        }

        fn take_cells(&mut self) -> usize {
            std::mem::take(&mut self.cells)
        }
    }

    impl Backend for CountingBackend {
        fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
        where
            I: Iterator<Item = (u16, u16, &'a Cell)>,
        {
            let items: Vec<(u16, u16, &Cell)> = content.collect();
            self.cells += items.len();
            self.inner.draw(items.into_iter())
        }
        fn hide_cursor(&mut self) -> io::Result<()> {
            self.inner.hide_cursor()
        }
        fn show_cursor(&mut self) -> io::Result<()> {
            self.inner.show_cursor()
        }
        fn get_cursor_position(&mut self) -> io::Result<Position> {
            self.inner.get_cursor_position()
        }
        fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
            self.inner.set_cursor_position(position)
        }
        fn clear(&mut self) -> io::Result<()> {
            self.inner.clear()
        }
        fn size(&self) -> io::Result<Size> {
            self.inner.size()
        }
        fn window_size(&mut self) -> io::Result<ratatui::backend::WindowSize> {
            self.inner.window_size()
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    #[test]
    fn a_steady_screen_sends_nothing_until_the_approval_modal_touches_it() {
        TuiApprover::take_screen_dirty();
        let mut terminal = Terminal::new(CountingBackend::new()).unwrap();
        let mut app = App::new();

        paint(&mut terminal, &mut app).unwrap();
        let first_frame = terminal.backend_mut().take_cells();
        assert!(first_frame > 0, "首帧整屏");

        // 什么都没变：差量为空，终端上一个格子都不会被重画。
        paint(&mut terminal, &mut app).unwrap();
        assert_eq!(terminal.backend_mut().take_cells(), 0);

        // 审批浮层直接清过屏幕：下一帧必须整屏重画，而不是零格。
        TuiApprover::mark_screen_dirty();
        paint(&mut terminal, &mut app).unwrap();
        assert_eq!(
            terminal.backend_mut().take_cells(),
            first_frame,
            "浮层之后整屏重画"
        );

        // 标记只生效一次。
        paint(&mut terminal, &mut app).unwrap();
        assert_eq!(terminal.backend_mut().take_cells(), 0);
    }
}

#[cfg(test)]
mod throttle_tests {
    use super::{StreamDrawThrottle, STREAM_DRAW_INTERVAL};
    use dtcloud_code_core::agent::StreamEvent;
    use std::time::{Duration, Instant};

    fn text() -> StreamEvent {
        StreamEvent::TextDelta("tok".to_string())
    }

    #[test]
    fn first_stream_delta_draws() {
        let mut throttle = StreamDrawThrottle::new();
        let t0 = Instant::now();
        assert!(throttle.should_draw_at(&text(), t0));
    }

    #[test]
    fn deltas_within_interval_are_coalesced() {
        let mut throttle = StreamDrawThrottle::new();
        let t0 = Instant::now();
        assert!(throttle.should_draw_at(&text(), t0));
        // 间隔内的增量不重绘（约 20fps 上限）。
        assert!(!throttle.should_draw_at(&text(), t0 + Duration::from_millis(10)));
        assert!(!throttle.should_draw_at(
            &text(),
            t0 + STREAM_DRAW_INTERVAL - Duration::from_millis(1)
        ));
    }

    #[test]
    fn delta_after_interval_draws_again() {
        let mut throttle = StreamDrawThrottle::new();
        let t0 = Instant::now();
        assert!(throttle.should_draw_at(&text(), t0));
        assert!(throttle.should_draw_at(&text(), t0 + STREAM_DRAW_INTERVAL));
    }

    #[test]
    fn reasoning_delta_is_also_coalesced() {
        let mut throttle = StreamDrawThrottle::new();
        let t0 = Instant::now();
        assert!(throttle.should_draw_at(&StreamEvent::ReasoningDelta("think".into()), t0));
        assert!(!throttle.should_draw_at(
            &StreamEvent::ReasoningDelta("think".into()),
            t0 + Duration::from_millis(5)
        ));
    }

    #[test]
    fn non_stream_events_always_draw() {
        // 工具、终态、错误等事件必须立即重绘，不受节流影响——否则等工具结果
        // 的界面会停在旧画面上。
        let mut throttle = StreamDrawThrottle::new();
        let t0 = Instant::now();
        assert!(throttle.should_draw_at(&text(), t0));
        let close = t0 + Duration::from_millis(1);
        assert!(throttle.should_draw_at(&StreamEvent::Done, close));
        assert!(throttle.should_draw_at(&StreamEvent::Error("boom".into()), close));
        assert!(throttle.should_draw_at(
            &StreamEvent::ToolResult {
                name: "bash".into(),
                id: "1".into(),
                result: "ok".into(),
                success: true,
            },
            close
        ));
    }

    /// 回归：节流状态必须每轮独立。
    ///
    /// 旁路 turn 此前用 `thread_local!` 保存 last-draw，跨轮累积——上一轮刚
    /// 画过会让下一轮首个增量被吞，表现为新 turn 的首个 token 不刷新。
    #[test]
    fn fresh_throttle_per_turn_does_not_inherit_previous_state() {
        let t0 = Instant::now();
        let mut first_turn = StreamDrawThrottle::new();
        assert!(first_turn.should_draw_at(&text(), t0));

        // 新一轮：新建实例，即便与上一轮相隔不到 interval 也必须重绘。
        let mut second_turn = StreamDrawThrottle::new();
        assert!(second_turn.should_draw_at(&text(), t0 + Duration::from_millis(1)));
    }
}
