//! TUI application: key handling, event loop, and agent integration.

use crate::tui::event::{self, Event};
use crate::tui::state::{App, BottomPanelTab, ChangesView, ChatEntry, Mode};
use crate::tui::ui;
use crate::webui;
use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

impl App {
    /// Handle a key event. Returns `Some(input)` when the user submits a message.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        // File picker takes priority.
        if self.file_picker.active {
            return self.handle_picker_key(key);
        }
        // Skill picker takes priority when active.
        if self.skill_picker.active {
            return self.handle_skill_picker_key(key);
        }
        // Help panel takes priority when active.
        if self.help_panel.active {
            return self.handle_help_panel_key(key);
        }

        // File explorer navigation (when sidebar is focused).
        if self.file_explorer_focused && self.sidebar_visible && !self.all_files.is_empty() {
            match key.code {
                KeyCode::Up => {
                    self.file_explorer_selected =
                        self.file_explorer_selected.saturating_sub(1);
                    return None;
                }
                KeyCode::Down => {
                    let tree = crate::tui::state::flatten_dir_tree(
                        &self.all_files,
                        &self.expanded_dirs,
                    );
                    if self.file_explorer_selected + 1 < tree.len() {
                        self.file_explorer_selected += 1;
                    }
                    return None;
                }
                KeyCode::Enter => {
                    let tree = crate::tui::state::flatten_dir_tree(
                        &self.all_files,
                        &self.expanded_dirs,
                    );
                    if let Some((_, _, path, is_dir, is_expanded)) = tree.get(self.file_explorer_selected) {
                        if *is_dir {
                            if *is_expanded {
                                self.expanded_dirs.remove(path);
                            } else {
                                self.expanded_dirs.insert(path.clone());
                            }
                        }
                    }
                    return None;
                }
                KeyCode::Esc => {
                    self.file_explorer_focused = false;
                    self.file_search_query.clear();
                    return None;
                }
                KeyCode::Char(c) => {
                    self.file_search_query.push(c);
                    self.file_explorer_selected = 0;
                    return None;
                }
                KeyCode::Backspace => {
                    self.file_search_query.pop();
                    self.file_explorer_selected = 0;
                    return None;
                }
                _ => {}
            }
        }

        // Ctrl+K — open the skill picker overlay.
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('k') | KeyCode::Char('K'))
        {
            self.skill_picker.refresh();
            self.skill_picker.active = true;
            return None;
        }

        // Ctrl+H — open the help panel overlay.
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('h') | KeyCode::Char('H'))
        {
            self.help_panel.active = true;
            self.help_panel.scroll = 0;
            return None;
        }

        // Ctrl+B — toggle sidebar visibility.
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('b') | KeyCode::Char('B'))
        {
            self.sidebar_visible = !self.sidebar_visible;
            self.entries.push(ChatEntry::System(format!(
                "侧边栏已{}",
                if self.sidebar_visible {
                    "显示"
                } else {
                    "隐藏"
                }
            )));
            return None;
        }

        // Ctrl+J — toggle bottom panel visibility.
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('j') | KeyCode::Char('J'))
        {
            self.bottom_panel_visible = !self.bottom_panel_visible;
            self.entries.push(ChatEntry::System(format!(
                "底部面板已{}",
                if self.bottom_panel_visible {
                    "显示"
                } else {
                    "隐藏"
                }
            )));
            return None;
        }

        // Ctrl+` — toggle terminal (bottom panel, terminal tab).
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && key.code == KeyCode::Char('`')
        {
            if self.bottom_panel_visible && self.bottom_panel_tab == BottomPanelTab::Terminal {
                self.bottom_panel_visible = false;
            } else {
                self.bottom_panel_visible = true;
                self.bottom_panel_tab = BottomPanelTab::Terminal;
            }
            return None;
        }

        // Ctrl+Shift+E — toggle file explorer focus.
        if key.modifiers
            == (crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Char('e') | KeyCode::Char('E'))
        {
            self.file_explorer_focused = !self.file_explorer_focused;
            if self.file_explorer_focused {
                self.sidebar_visible = true;
            }
            self.entries.push(ChatEntry::System(format!(
                "文件浏览器已{}",
                if self.file_explorer_focused {
                    "聚焦"
                } else {
                    "取消聚焦"
                }
            )));
            return None;
        }

        // Ctrl+Shift+F — focus file search (sidebar).
        if key.modifiers
            == (crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Char('f') | KeyCode::Char('F'))
        {
            self.file_explorer_focused = true;
            self.sidebar_visible = true;
            self.file_search_query = String::new();
            self.entries.push(ChatEntry::System(
                "全局搜索已打开 (在侧边栏输入搜索)".to_string(),
            ));
            return None;
        }

        // Ctrl+Shift+G — toggle Git changes panel.
        if key.modifiers
            == (crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::SHIFT)
            && matches!(key.code, KeyCode::Char('g') | KeyCode::Char('G'))
        {
            self.show_changes = !self.show_changes;
            if self.show_changes {
                self.diff_scroll = 0;
                // Note: refresh_changes_view will be called from run_tui
            }
            return None;
        }

        // Ctrl+T — toggle theme (Dark/Light).
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('t') | KeyCode::Char('T'))
        {
            self.theme = self.theme.toggle();
            self.entries.push(ChatEntry::System(format!(
                "主题已切换为 {}",
                match self.theme {
                    crate::tui::state::Theme::Dark => "暗色",
                    crate::tui::state::Theme::Light => "亮色",
                }
            )));
            return None;
        }

        match key.code {
            KeyCode::Enter => {
                let input = self.input.trim().to_string();
                if !input.is_empty() {
                    self.entries.push(ChatEntry::user(input.clone()));
                    self.input.clear();
                    self.cursor_pos = 0;
                    return Some(input);
                }
                None
            }
            KeyCode::Char(c) => {
                if c == '@' {
                    self.input.insert(self.cursor_pos, c);
                    self.cursor_pos += c.len_utf8();
                    self.file_picker.active = true;
                    self.file_picker.query.clear();
                    self.file_picker.matches.clear();
                    self.file_picker.selected = 0;
                    // Anchor = the byte offset OF the '@' itself, so the
                    // splice range is [anchor, cursor_pos) and covers
                    // exactly '@<query>'. Cursor_pos is already past '@'.
                    self.picker_anchor = Some(self.cursor_pos - c.len_utf8());
                    self.file_picker.refresh(&self.all_files);
                    return None;
                }
                // cursor_pos is a BYTE index (String's native unit); advance
                // by the char's byte length so multibyte chars (中文/emoji)
                // don't desync it and panic on the next insert/remove.
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += c.len_utf8();
                None
            }
            KeyCode::Backspace => {
                if self.cursor_pos > 0 {
                    // Delete the whole char (1-4 bytes) before the cursor.
                    let prev_len = self.input[..self.cursor_pos]
                        .chars()
                        .next_back()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos -= prev_len;
                    self.input.remove(self.cursor_pos);
                }
                None
            }
            KeyCode::Delete => {
                if self.cursor_pos < self.input.len() {
                    self.input.remove(self.cursor_pos);
                }
                None
            }
            KeyCode::Left => {
                if self.cursor_pos > 0 {
                    // Move back one char (not one byte).
                    let prev_len = self.input[..self.cursor_pos]
                        .chars()
                        .next_back()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos -= prev_len;
                }
                None
            }
            KeyCode::Right => {
                if self.cursor_pos < self.input.len() {
                    // Move forward one char (not one byte).
                    let next_len = self.input[self.cursor_pos..]
                        .chars()
                        .next()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos += next_len;
                }
                None
            }
            KeyCode::Home => {
                self.cursor_pos = 0;
                None
            }
            KeyCode::End => {
                self.cursor_pos = self.input.len();
                None
            }
            KeyCode::Tab => {
                self.mode = match self.mode {
                    Mode::Plan => Mode::Build,
                    Mode::Build => Mode::Plan,
                };
                self.entries
                    .push(ChatEntry::System(format!("已切换到 {} 模式", self.mode)));
                None
            }
            KeyCode::Esc => {
                self.should_quit = true;
                None
            }
            _ => None,
        }
    }

    /// Handle keys while the @ file picker is active.
    fn handle_picker_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Char(c) => {
                // Typing while the picker is active extends the query and
                // (because the user is implicitly still inside the '@<query>'
                // span) also appends into the input buffer at the cursor so
                // the visual state stays consistent.
                self.file_picker.query.push(c);
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += c.len_utf8();
                self.file_picker.refresh(&self.all_files);
                None
            }
            KeyCode::Backspace => {
                if self.file_picker.query.is_empty() {
                    // Backspace on empty query closes the picker and
                    // strips the trailing '@' from input.
                    self.exit_picker_strip_query();
                } else {
                    self.file_picker.query.pop();
                    if self.cursor_pos > 0 {
                        let prev_len = self.input[..self.cursor_pos]
                            .chars()
                            .next_back()
                            .map(|c| c.len_utf8())
                            .unwrap_or(0);
                        self.cursor_pos -= prev_len;
                        self.input.remove(self.cursor_pos);
                    }
                    self.file_picker.refresh(&self.all_files);
                }
                None
            }
            KeyCode::Up => {
                if self.file_picker.selected > 0 {
                    self.file_picker.selected -= 1;
                }
                None
            }
            KeyCode::Down => {
                if self.file_picker.selected + 1 < self.file_picker.matches.len() {
                    self.file_picker.selected += 1;
                }
                None
            }
            KeyCode::Enter | KeyCode::Tab => {
                if let Some(path) = self.file_picker.selected_path() {
                    let ref_text = format!("{{{path}}}");
                    self.splice_picker_with_replacement(&ref_text);
                } else {
                    self.exit_picker_strip_query();
                }
                None
            }
            KeyCode::Esc => {
                self.exit_picker_strip_query();
                None
            }
            _ => None,
        }
    }

    /// Handle keys while the skill picker (Ctrl+K) is active.
    fn handle_skill_picker_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Up => {
                if self.skill_picker.selected > 0 {
                    self.skill_picker.selected -= 1;
                }
                None
            }
            KeyCode::Down => {
                let max = self.skill_picker.skills.len().saturating_sub(1);
                if self.skill_picker.selected < max {
                    self.skill_picker.selected += 1;
                }
                None
            }
            KeyCode::Home => {
                self.skill_picker.selected = 0;
                None
            }
            KeyCode::End => {
                self.skill_picker.selected = self.skill_picker.skills.len().saturating_sub(1);
                None
            }
            KeyCode::Enter => {
                let input = self.skill_picker.build_input();
                self.skill_picker.active = false;
                if !input.is_empty() {
                    self.entries.push(ChatEntry::user(input.clone()));
                    self.input.clear();
                    self.cursor_pos = 0;
                    Some(input)
                } else {
                    self.skill_picker.refresh();
                    None
                }
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                self.skill_picker.active = false;
                None
            }
            _ => None,
        }
    }

    /// Handle keys while the help panel (Ctrl+H) is active.
    fn handle_help_panel_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.help_panel.scroll = self.help_panel.scroll.saturating_sub(1);
                None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.help_panel.scroll = self.help_panel.scroll.saturating_add(1);
                None
            }
            KeyCode::PageUp => {
                self.help_panel.scroll = self.help_panel.scroll.saturating_sub(10);
                None
            }
            KeyCode::PageDown => {
                self.help_panel.scroll = self.help_panel.scroll.saturating_add(10);
                None
            }
            KeyCode::Home => {
                self.help_panel.scroll = 0;
                None
            }
            KeyCode::End => {
                self.help_panel.scroll = usize::MAX;
                None
            }
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('Q') => {
                self.help_panel.active = false;
                None
            }
            _ => None,
        }
    }

    /// Strip the `@<query>` span (anchor..cursor_pos) from input and exit
    /// the picker. Used by Esc and by Backspace-on-empty-query.
    fn exit_picker_strip_query(&mut self) {
        if let Some(anchor) = self.picker_anchor.take() {
            if self.cursor_pos > anchor {
                self.input.replace_range(anchor..self.cursor_pos, "");
            }
            self.cursor_pos = anchor;
        }
        self.file_picker.active = false;
        self.file_picker.query.clear();
        self.file_picker.matches.clear();
        self.file_picker.selected = 0;
    }

    /// Replace the `@<query>` span (anchor..cursor_pos) with `replacement`,
    /// place the cursor right after the replacement, and exit the picker.
    /// Used by Enter/Tab when the user picked a file.
    fn splice_picker_with_replacement(&mut self, replacement: &str) {
        if let Some(anchor) = self.picker_anchor.take() {
            if self.cursor_pos > anchor {
                self.input
                    .replace_range(anchor..self.cursor_pos, replacement);
            } else {
                self.input.insert_str(anchor, replacement);
            }
            self.cursor_pos = anchor + replacement.len();
        } else {
            // Fallback (anchor missing — should not happen in normal flow):
            // insert at cursor.
            self.input.insert_str(self.cursor_pos, replacement);
            self.cursor_pos += replacement.len();
        }
        self.file_picker.active = false;
        self.file_picker.query.clear();
        self.file_picker.matches.clear();
        self.file_picker.selected = 0;
    }
}

/// Configuration for the TUI chat loop.
pub struct TuiConfig {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub agent_config: dtcloud_code_core::agent::AgentConfig,
    pub sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>>,
    pub network_sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>>,
    pub config: dtcloud_code_config::Config,
    pub yolo: bool,
    /// Shared usage log handle. Attached via `with_quota_log` so every
    /// `Chunk::Usage` from the provider is appended to
    /// `~/.dtcloud-code/usage.jsonl`. Same handle as the one passed to the
    /// `CheckQuota` tool in `setup_provider_and_registry`; sharing keeps the
    /// tool reads and the agent writes hitting the same file.
    pub quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
}

struct TuiSetup {
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    config: dtcloud_code_config::Config,
    yolo: bool,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    /// User's quota config propagated from the parent `AgentConfig`. Stored
    /// here so the `/bg` and `/distill` spawn sites can build their child
    /// agents with the same quota — pre-C3 these hard-coded
    /// `QuotaConfig::default()` which meant background tasks silently bypassed
    /// the enforcement gate the user's `[quota.*]` config was supposed to
    /// enable.
    quota_config: Arc<dtcloud_code_config::quota::QuotaConfig>,
    shared_terminal: Arc<Mutex<Terminal<CrosstermBackend<std::io::Stdout>>>>,
    app: App,
    rx: mpsc::UnboundedReceiver<Event>,
    pause: std::sync::Arc<std::sync::atomic::AtomicBool>,
    base_system_prompt: String,
    plan_registry: Arc<dtcloud_code_core::tool::Registry>,
    webui_max_steps: u32,
    webui_max_subagent_depth: u32,
    webui_context_window: u32,
    agent: dtcloud_code_core::agent::Agent,
    project_key: String,
    extra_dirs: Vec<std::path::PathBuf>,
    current_sandbox_mode: dtcloud_code_permission::SandboxMode,
}

/// Handle mouse clicks in the TUI. Maps click coordinates to actionable
/// UI elements: bottom panel tabs, close buttons, sidebar items, mode toggle.
fn handle_mouse_event(app: &mut App, mouse: MouseEvent) {

    let MouseEvent {
        kind,
        column,
        row,
        ..
    } = mouse;

    // Only handle left-click press events.
    if !matches!(kind, MouseEventKind::Down(MouseButton::Left)) {
        return;
    }
    let col = column as u16;
    let row = row as u16;

    // ── Bottom panel tab bar (row = terminal_height - 1) ──
    // Click on a tab name to switch tabs; click on "✕" to close panel.
    if app.bottom_panel_visible && row == app_bottom_bar_row(app) {
        handle_bottom_bar_click(app, col);
        return;
    }

    // ── Bottom panel close button (top row of bottom panel) ──
    if app.bottom_panel_visible && row == app_bottom_panel_tab_row(app) {
        // Tab bar is at the top of the bottom panel area
        let tabs = [(">_\x20终端", "Terminal"), ("✕\x20问题", "Problems"), ("≡\x20输出", "Output"), ("◆\x20调试", "Debug")];
        let mut offset = 2u16;
        for &(label, id) in &tabs {
            let label_width = unicode_width::UnicodeWidthStr::width(label) as u16;
            if col >= offset && col < offset + label_width + 2 {
                app.bottom_panel_tab = match id {
                    "Terminal" => BottomPanelTab::Terminal,
                    "Problems" => BottomPanelTab::Problems,
                    "Output" => BottomPanelTab::Output,
                    "Debug" => BottomPanelTab::Debug,
                    _ => return,
                };
                return;
            }
            offset += label_width + 3;
        }
        // The "✕" close button is far right
        if col > 20 {
            app.bottom_panel_visible = false;
        }
        return;
    }

    // ── Title bar mode toggle (row 0) ──
    // Click on "BUILD" or "PLAN" badge to toggle
    if row == 0 && col > 20 && col < 50 {
        // Simple heuristic: the mode badge is around col 25-45
        let mode_col = app.project_name.len() as u16 + 32; // approximate
        if col >= mode_col && col <= mode_col + 12 {
            app.mode = match app.mode {
                Mode::Plan => Mode::Build,
                Mode::Build => Mode::Plan,
            };
            return;
        }
    }
}

/// Calculate which row the bottom bar is on.
fn app_bottom_bar_row(_app: &App) -> u16 {
    // Terminal height minus bottom bar (1 row)
    // This gets the actual terminal size at render time.
    // For mouse handling we approximate from state.
    if let Ok((_, rows)) = crossterm::terminal::size() {
        rows.saturating_sub(1)
    } else {
        24 // fallback
    }
}

/// Calculate which row the bottom panel tab bar is on.
fn app_bottom_panel_tab_row(_app: &App) -> u16 {
    if let Ok((_, rows)) = crossterm::terminal::size() {
        if _app.bottom_panel_visible {
            rows.saturating_sub(10) // panel is 8 rows tall + 1 bottom bar + 1 input area
        } else {
            0
        }
    } else {
        0
    }
}

/// Handle click on bottom bar status items.
fn handle_bottom_bar_click(app: &mut App, col: u16) {
    // Mode toggle: click within first 12 characters
    if col <= 12 {
        app.mode = match app.mode {
            Mode::Plan => Mode::Build,
            Mode::Build => Mode::Plan,
        };
    }
}

/// Capture tool outputs from the agent's session messages and pipe them to
/// the TUI's bottom panel (terminal_lines for bash output, panel_messages for
/// tool results/errors).
/// Detect the local network IP address (not loopback) for /app.
fn detect_local_ip() -> String {
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && ip.is_ipv4() {
                    return ip.to_string();
                }
            }
        }
    }
    "localhost".to_string()
}

fn capture_tool_outputs(agent: &dtcloud_code_core::agent::Agent, app: &mut App) {
    use dtcloud_code_core::message::Role;
    let msgs = agent.session().messages();
    let tool_msgs: Vec<_> = msgs.iter()
        .filter(|m| m.role == Role::Tool)
        .collect();
    // Capture at most the last 20 tool messages
    for msg in tool_msgs.iter().rev().take(20).rev() {
        let out = if msg.content.len() > 500 {
            format!("{}...", &msg.content[..500])
        } else {
            msg.content.clone()
        };
        let call_id = msg.tool_call_id.as_deref().unwrap_or("?");
        // Pipe to terminal: show bash outputs
        let tool_name = find_tool_name(msgs, call_id);
        if tool_name == "Bash" {
            let mut new_lines: Vec<String> = app.terminal_lines.clone();
            for line in out.lines().take(20) {
                new_lines.push(format!("$ {}", line));
            }
            // Keep last 500 lines max
            if new_lines.len() > 500 {
                new_lines = new_lines[new_lines.len() - 500..].to_vec();
            }
            app.terminal_lines = new_lines;
        }
        // Show all tool results in output panel
        let mut msgs = app.panel_messages.clone();
        let status = if msg.is_error.unwrap_or(false) {
            crate::tui::state::StatusState::Error
        } else {
            crate::tui::state::StatusState::Ready
        };
        msgs.push((format!("[{tool_name}] {out}"), status));
        if msgs.len() > 200 { msgs = msgs[msgs.len() - 200..].to_vec(); }
        app.panel_messages = msgs;
    }
}

/// Find the tool name for a given call_id from messages.
fn find_tool_name(msgs: &[dtcloud_code_core::message::Message], call_id: &str) -> String {
    for msg in msgs {
        for tc in &msg.tool_calls {
            if tc.id == call_id {
                return tc.name.clone();
            }
        }
    }
    "?".to_string()
}
/// user's `[quota.*]` enforcement applies to background tasks too — pre-C3
/// this hard-coded `QuotaConfig::default()` and silently bypassed
/// enforcement for `/bg` and `/distill`.
pub async fn run_tui(cfg: TuiConfig) -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    crossterm::execute!(stdout, EnterAlternateScreen)?;
    crossterm::execute!(stdout, crossterm::event::EnableMouseCapture)?;
    let _guard = TerminalGuard; // 守卫在作用域结束（含 ? 提前返回）时还原终端
    let backend = CrosstermBackend::new(stdout);
    let terminal = Terminal::new(backend)?;
    // Wrap terminal in Arc<Mutex> so the thinking-indicator redraw task can
    // share it. The main loop locks it poison-tolerantly via into_inner().
    let shared_terminal = Arc::new(Mutex::new(terminal));

    let TuiSetup {
        provider,
        registry,
        config,
        yolo,
        quota_log,
        quota_config,
        shared_terminal,
        mut app,
        mut rx,
        pause,
        base_system_prompt,
        plan_registry,
        webui_max_steps,
        webui_max_subagent_depth,
        webui_context_window,
        mut agent,
        project_key,
        mut extra_dirs,
        mut current_sandbox_mode,
    } = build_tui_config(cfg, shared_terminal);

    // Auto-distill trigger (shared with `chat` REPL — see
    // `commands::auto_distill::check_and_record_auto_distill`). The TUI
    // was previously silent here; round-2 carry #7 brought it online so
    // TUI users get the same periodic workflow packaging as REPL users.
    // The trigger stamps `distill_meta.json` BEFORE handing the task
    // off, so a session crash mid-spawn can't double-fire next launch.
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
            let bg_provider = provider.clone();
            let bg_registry = registry.clone();
            let bg_quota_config = Arc::clone(&quota_config);
            let bg_quota_log = Arc::clone(&quota_log);
            app.entries.push(ChatEntry::System(format!(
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
                app.entries.push(ChatEntry::System(format!(
                    "[auto-distill skipped: {reason}]"
                )));
            }
        }
    }

    loop {
        app.animation_frame = app.animation_frame.wrapping_add(1);
        shared_terminal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .draw(|f| ui::render(f, &app))
            .ok();

        if let Some(ev) = rx.recv().await {
            match ev {
                Event::Key(key) => {
                    if key.modifiers.contains(KeyModifiers::CONTROL) {
                        match key.code {
                            KeyCode::Char('d') => {
                                app.should_quit = true;
                            }
                            KeyCode::Char('o') => {
                                let opening = !app.show_changes;
                                app.show_changes = opening;
                                if opening {
                                    // Refresh whichever view is active so the
                                    // panel reflects the current working tree,
                                    // not a stale snapshot.
                                    app.diff_scroll = 0;
                                    refresh_changes_view(&mut app, &agent);
                                }
                            }
                            KeyCode::Char('g') | KeyCode::Char('G') => {
                                // Ctrl+Shift+G — toggle Git changes panel
                                // (only when Shift is also held)
                                if key.modifiers.contains(KeyModifiers::SHIFT) {
                                    let opening = !app.show_changes;
                                    app.show_changes = opening;
                                    if opening {
                                        app.diff_scroll = 0;
                                        refresh_changes_view(&mut app, &agent);
                                    }
                                }
                            }
                            KeyCode::Char('v') => {
                                // 先尝试粘贴图片（截屏等二进制内容）
                                if let Some(image_path) = try_paste_clipboard_image() {
                                    app.entries.push(ChatEntry::System(format!(
                                        "[image pasted: {image_path}]"
                                    )));
                                    app.input =
                                        format!("read_image {{\"path\": \"{image_path}\"}}");
                                    app.cursor_pos = app.input.len();
                                } else {
                                    // 文本粘贴: 从系统剪贴板读入, 保留所有空格/缩进
                                    let text = paste_text_from_clipboard();
                                    if let Some(text) = text {
                                        let trimmed = text.trim_end_matches('\n');
                                        for ch in trimmed.chars() {
                                            app.input.insert(app.cursor_pos, ch);
                                            app.cursor_pos += ch.len_utf8();
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }

                    if app.should_quit {
                        break;
                    }

                    // While the changes panel is open, navigation keys drive
                    // the panel (scroll / switch view / close) and are NOT
                    // forwarded to the chat input or the agent turn.
                    if app.show_changes {
                        let panel_consumed = match key.code {
                            KeyCode::Up => {
                                if app.changes_view == ChangesView::Files {
                                    app.files_selected = app.files_selected.saturating_sub(1);
                                } else {
                                    app.diff_scroll = app.diff_scroll.saturating_sub(1);
                                }
                                true
                            }
                            KeyCode::Down => {
                                if app.changes_view == ChangesView::Files {
                                    let max = app.files_list.len().saturating_sub(1);
                                    if app.files_selected < max {
                                        app.files_selected += 1;
                                    }
                                } else {
                                    app.diff_scroll = app.diff_scroll.saturating_add(1);
                                }
                                true
                            }
                            KeyCode::PageUp => {
                                app.diff_scroll = app.diff_scroll.saturating_sub(10);
                                true
                            }
                            KeyCode::PageDown => {
                                app.diff_scroll = app.diff_scroll.saturating_add(10);
                                true
                            }
                            KeyCode::Home => {
                                if app.changes_view == ChangesView::Files {
                                    app.files_selected = 0;
                                } else {
                                    app.diff_scroll = 0;
                                }
                                true
                            }
                            KeyCode::End => {
                                if app.changes_view == ChangesView::Files {
                                    app.files_selected = app.files_list.len().saturating_sub(1);
                                } else {
                                    app.diff_scroll = app.diff_text.lines().count();
                                }
                                true
                            }
                            KeyCode::Tab => {
                                // Cycle Diff → Files → Log → Diff. Refresh the
                                // incoming view's data so it stays fresh.
                                app.changes_view = match app.changes_view {
                                    ChangesView::Diff => ChangesView::Files,
                                    ChangesView::Files => ChangesView::Log,
                                    ChangesView::Log => ChangesView::Diff,
                                };
                                app.diff_scroll = 0;
                                app.files_selected = 0;
                                refresh_changes_view(&mut app, &agent);
                                true
                            }
                            // `d` discards the highlighted file's changes in the
                            // Files view (Edit History per-file裁决). Tracked files
                            // restore to HEAD; untracked files are deleted. We do
                            // NOT touch the file in Diff/Log views — `d` there is
                            // inert so users don't lose work by mispressing while
                            // scrolling.
                            KeyCode::Char('d') if app.changes_view == ChangesView::Files => {
                                discard_selected_file(&mut app, &agent);
                                true
                            }
                            // `a` accepts the highlighted file (no-op, just clears
                            // the highlight by leaving the list — the file is
                            // kept as-is). Mirrors ZCode's accept/discard pair
                            // so users have a symmetric key binding.
                            KeyCode::Char('a') if app.changes_view == ChangesView::Files => {
                                // No-op: accept means "keep". We just move the
                                // selection down so the user can裁决 the next file.
                                let max = app.files_list.len().saturating_sub(1);
                                if app.files_selected < max {
                                    app.files_selected += 1;
                                }
                                true
                            }
                            KeyCode::Esc => {
                                app.show_changes = false;
                                true
                            }
                            KeyCode::Char('q') | KeyCode::Char('Q') => {
                                app.show_changes = false;
                                true
                            }
                            _ => false,
                        };
                        if panel_consumed {
                            let _ = shared_terminal
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .draw(|f| ui::render(f, &app))?;
                            continue;
                        }
                    }

                    if let Some(user_input) = app.handle_key(key) {
                        // New turn: snap the transcript back to the tail so
                        // fresh output is visible rather than staying parked
                        // at a historical scroll offset.
                        app.chat_scroll = 0;
                        if app.should_quit {
                            break;
                        }

                        // `/new` — abandon the current session and start a
                        // fresh one. Mints a new session id, resets the
                        // agent's in-memory + system prompt, clears the
                        // transcript, and rewrites the project pointer so the
                        // next launch resumes THIS new conversation instead
                        // of the old one.
                        if user_input == "/new" {
                            let new_id = dtcloud_code_core::session_store::new_session_id();
                            agent.set_session_id(new_id.clone());
                            agent.clear_session();
                            app.entries.clear();
                            let _ = dtcloud_code_core::session_store::save_last_session(
                                &project_key,
                                &new_id,
                            );
                            app.entries
                                .push(ChatEntry::System("已开启新会话".to_string()));
                            continue;
                        }

                        // `!cmd` — local shell (对标参仓 `services.rs` `handle_local_shell`).
                        // Execute the command directly, WITHOUT going through the agent.
                        if let Some(cmd) = user_input.strip_prefix('!') {
                            let cmd = cmd.trim();
                            if !cmd.is_empty() {
                                app.entries.push(ChatEntry::System(format!("$ {cmd}")));
                                match tokio::process::Command::new("sh")
                                    .arg("-c")
                                    .arg(cmd)
                                    .output()
                                    .await
                                {
                                    Ok(output) => {
                                        if !output.stdout.is_empty() {
                                            let s = String::from_utf8_lossy(&output.stdout);
                                            app.entries
                                                .push(ChatEntry::System(s.trim_end().to_string()));
                                        }
                                        if !output.stderr.is_empty() {
                                            let s = String::from_utf8_lossy(&output.stderr);
                                            app.entries.push(ChatEntry::System(format!(
                                                "\x1b[31m{}\x1b[0m",
                                                s.trim_end()
                                            )));
                                        }
                                        if !output.status.success() {
                                            app.entries.push(ChatEntry::System(format!(
                                                "\x1b[31mexit code: {}\x1b[0m",
                                                output.status
                                            )));
                                        }
                                    }
                                    Err(e) => {
                                        app.entries.push(ChatEntry::System(format!(
                                            "\x1b[31m命令错误: {e}\x1b[0m"
                                        )));
                                    }
                                }
                            }
                            continue;
                        }

                        // `/mode` — runtime hot-switch of sandbox+approval.
                        // Handled before the generic slash block because (a) it
                        // takes an argument and (b) it rebuilds Gate+Sandbox via
                        // the permission crate directly (the build_* helpers in
                        // commands/mod.rs are private).
                        if user_input == "/mode" || user_input.starts_with("/mode ") {
                            let args = user_input.strip_prefix("/mode").unwrap_or("").trim();
                            match dtcloud_code_permission::parse_mode_command(args) {
                                Ok(Some(preset)) => {
                                    current_sandbox_mode = preset.sandbox;
                                    let gate = build_gate(&config, yolo, preset, pause.clone());
                                    let sb = crate::commands::build_sandbox_with_extras(
                                        &config,
                                        preset.sandbox,
                                        &extra_dirs,
                                    );
                                    let net = build_network_sandbox(&config, preset.sandbox);
                                    agent.set_permission_gate(gate);
                                    agent.set_sandbox(sb);
                                    agent.set_network_sandbox(net);
                                    app.entries.push(ChatEntry::System(format!(
                                        "模式已切换 → {}",
                                        preset.label()
                                    )));
                                }
                                Ok(None) => {
                                    app.entries.push(ChatEntry::System(
                                        dtcloud_code_permission::ModePreset::help_text(),
                                    ));
                                }
                                Err(msg) => {
                                    app.entries.push(ChatEntry::System(msg));
                                }
                            }
                            continue;
                        }

                        // `/add-dir <path>` — runtime add of a writable dir.
                        // Mirrors the chat REPL handler; canonicalise + dedupe
                        // + rebuild sandbox with current preset preserved.
                        if user_input == "/add-dir" || user_input.starts_with("/add-dir ") {
                            let args = user_input.strip_prefix("/add-dir").unwrap_or("").trim();
                            if args.is_empty() {
                                let mut msg = String::from("额外可写目录:");
                                if extra_dirs.is_empty() {
                                    msg.push_str("\n  (无)");
                                } else {
                                    for p in &extra_dirs {
                                        msg.push_str(&format!("\n  - {}", p.display()));
                                    }
                                }
                                msg.push_str("\n用法: /add-dir <path>");
                                app.entries.push(ChatEntry::System(msg));
                            } else {
                                let candidate = std::path::PathBuf::from(args);
                                if !candidate.exists() {
                                    app.entries
                                        .push(ChatEntry::System(format!("路径不存在: {args}")));
                                } else if !candidate.is_dir() {
                                    app.entries
                                        .push(ChatEntry::System(format!("不是目录: {args}")));
                                } else {
                                    match candidate.canonicalize() {
                                        Ok(canonical) => {
                                            if extra_dirs.contains(&canonical) {
                                                app.entries.push(ChatEntry::System(format!(
                                                    "已在额外目录列表中: {}",
                                                    canonical.display()
                                                )));
                                            } else {
                                                extra_dirs.push(canonical.clone());
                                                let sb = crate::commands::build_sandbox_with_extras(
                                                    &config,
                                                    current_sandbox_mode,
                                                    &extra_dirs,
                                                );
                                                agent.set_sandbox(sb);
                                                app.entries.push(ChatEntry::System(format!(
                                                    "已添加额外可写目录 → {} ({} 个额外目录)",
                                                    canonical.display(),
                                                    extra_dirs.len()
                                                )));
                                            }
                                        }
                                        Err(e) => {
                                            app.entries.push(ChatEntry::System(format!(
                                                "canonicalize 失败: {e}"
                                            )));
                                        }
                                    }
                                }
                            }
                            continue;
                        }

                        // Handle `/skill` — list and invoke skills (对标参仓 skill 菜单 UI).
                        if user_input == "/skill" || user_input.starts_with("/skill ") {
                            let args = user_input.strip_prefix("/skill").unwrap_or("").trim();
                            let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
                            registry.load_all();
                            if args.is_empty() {
                                let skills = registry.user_invocable();
                                if skills.is_empty() {
                                    app.entries.push(ChatEntry::System(
                                        "No skills installed.".to_string(),
                                    ));
                                } else {
                                    let mut msg =
                                        String::from("\x1b[1;36mAvailable skills:\x1b[0m");
                                    for s in &skills {
                                        let hint = s.argument_hint.as_deref().unwrap_or("");
                                        let hint_fmt = if hint.is_empty() {
                                            String::new()
                                        } else {
                                            format!(" \x1b[33m[{hint}]\x1b[0m")
                                        };
                                        msg.push_str(&format!(
                                            "\n  \x1b[1;33m/skill {}\x1b[0m{}  —  {}",
                                            s.name, hint_fmt, s.description
                                        ));
                                    }
                                    msg.push_str(
                                        "\n\x1b[90m  Usage: /skill <name> [arguments]\x1b[0m",
                                    );
                                    app.entries.push(ChatEntry::System(msg));
                                }
                                continue;
                            }
                            // Parse name and optional arguments.
                            let (name, skill_args) = match args.find(' ') {
                                Some(pos) => (&args[..pos], args[pos + 1..].trim()),
                                None => (args, ""),
                            };
                            match registry.resolve_async(name, skill_args).await {
                                Some(resolved) => {
                                    let desc = registry
                                        .get(name)
                                        .map(|s| s.description.as_str())
                                        .unwrap_or("");
                                    app.entries.push(ChatEntry::System(format!(
                                        "\x1b[1;36mRunning skill: {}\x1b[0m  {}",
                                        name, desc
                                    )));
                                    // Thinking indicator for skill execution
                                    app.entries.push(ChatEntry::Thinking {
                                        start_time: std::time::Instant::now(),
                                    });
                                    // Run the resolved template through the agent.
                                    match run_agent_turn(&mut agent, &resolved).await {
                                        Ok(turn_result) => {
                                            for entry in turn_result {
                                                app.entries.push(entry);
                                            }
                                        }
                                        Err(e) => {
                                            app.entries
                                                .push(ChatEntry::System(format!("Error: {e}")));
                                        }
                                    }
                                    // End thinking for skill
                                    app.entries
                                        .retain(|e| !matches!(e, ChatEntry::Thinking { .. }));
                                    // Refresh git branch after the turn.
                                    refresh_git_branch(&mut app);
                                }
                                None => {
                                    let available: Vec<String> = registry
                                        .list()
                                        .iter()
                                        .map(|s| format!("  {} — {}", s.name, s.description))
                                        .collect();
                                    if available.is_empty() {
                                        app.entries.push(ChatEntry::System(format!(
                                            "skill '{}' not found. No skills loaded.",
                                            name
                                        )));
                                    } else {
                                        app.entries.push(ChatEntry::System(format!(
                                            "skill '{}' not found. Available:\n{}",
                                            name,
                                            available.join("\n")
                                        )));
                                    }
                                }
                            }
                            continue;
                        }

                        // Handle `/webui` — start/stop the in-process webui
                        // server (对标参仓 AtomCode `/webui`)。Starts a
                        // background axum task sharing the same provider and
                        // registry as the TUI agent, with a one-time auth token.
                        if user_input == "/webui" || user_input.starts_with("/webui ") {
                            let args = user_input.strip_prefix("/webui").unwrap_or("").trim();
                            if args.eq_ignore_ascii_case("stop") || args.eq_ignore_ascii_case("off")
                            {
                                // Stop the running webui server.
                                let mut handle =
                                    WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
                                if let Some(h) = handle.take() {
                                    h.abort();
                                    webui::clear_token();
                                    app.entries.push(ChatEntry::System(
                                        "webui server stopped.".to_string(),
                                    ));
                                } else {
                                    app.entries.push(ChatEntry::System(
                                        "No webui server running.".to_string(),
                                    ));
                                }
                                continue;
                            }

                            // Check if already running.
                            {
                                let handle = WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner());
                                if handle.is_some() {
                                    app.entries.push(ChatEntry::System(
                                        "\x1b[33mwebui server is already running. Use /webui stop to stop it first.\x1b[0m".to_string(),
                                    ));
                                    continue;
                                }
                            }

                            // Start the webui server.
                            let token = webui::generate_token();
                            let state = {
                                // Build a per-session agent factory + pool
                                // (multi-session: each X-Session-Id gets its
                                // own agent). Mirrors `serve()`.
                                // NOTE: web-served turns use a non-interactive gate (ask ⇒ deny),
                                // consistent with `serve()`. Interactive TUI approvals do not apply
                                // to the HTTP surface. The TUI's own chat agent is unaffected.
                                let factory = Arc::new(crate::commands::serve::ServeAgentFactory {
                                    provider: provider.clone(),
                                    registry: registry.clone(),
                                    config: Arc::new(config.clone()),
                                    system_prompt: base_system_prompt.clone(),
                                    yolo,
                                    max_steps: webui_max_steps,
                                    max_subagent_depth: webui_max_subagent_depth,
                                    context_window: webui_context_window,
                                    auto_mode: false,
                                    quota_log: Arc::clone(&quota_log),
                                });
                                let manager = Arc::new(
                                    dtcloud_code_core::session_manager::SessionManager::with_max_sessions(factory, 32),
                                );
                                crate::commands::serve::AppState {
                                    manager,
                                    registry: registry.clone(),
                                    config: Arc::new(config.clone()),
                                }
                            };

                            let router = crate::commands::serve::build_app(state);
                            // Use a default webui port (different from serve's 8787).
                            let bind_addr: std::net::SocketAddr =
                                "127.0.0.1:18787".parse().expect("static addr");
                            let listener = match tokio::net::TcpListener::bind(bind_addr).await {
                                Ok(l) => l,
                                Err(e) => {
                                    webui::clear_token();
                                    app.entries.push(ChatEntry::System(format!(
                                        "\x1b[31mFailed to start webui server: {e}\x1b[0m"
                                    )));
                                    continue;
                                }
                            };
                            let actual_port = match listener.local_addr() {
                                Ok(a) => a.port(),
                                Err(e) => {
                                    webui::clear_token();
                                    app.entries.push(ChatEntry::System(format!(
                                        "\x1b[31mFailed to start webui server: {e}\x1b[0m"
                                    )));
                                    continue;
                                }
                            };
                            let handle = tokio::spawn(async move {
                                if let Err(e) = axum::serve(listener, router).await {
                                    eprintln!("webui server error: {e}");
                                }
                            });
                            *WEBUI_HANDLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
                            let url = format!("http://127.0.0.1:{actual_port}/?token={token}");
                            // Open the browser (best-effort; fails silently in
                            // headless / SSH environments).
                            webui::open_browser(&url);
                            app.entries.push(ChatEntry::System(format!(
                                "\x1b[1;36mwebui server started\x1b[0m  \x1b[33m{url}\x1b[0m"
                            )));
                            app.entries.push(ChatEntry::System(
                                "Use /webui stop to stop the server.".to_string(),
                            ));
                            continue;
                        }

                        if user_input.starts_with('/')
                            && matches!(
                                user_input.as_str(),
                                "/undo" | "/diff" | "/changes" | "/discard"
                            )
                            || user_input.starts_with("/discard ")
                        {
                            let handled = match user_input.as_str() {
                                "/undo" => match agent.git_workflow.clone() {
                                    Some(wf) => tokio::task::spawn_blocking(move || wf.undo())
                                        .await
                                        .ok()
                                        .flatten()
                                        .unwrap_or_else(|| {
                                            "无可回退（已在仓库根节点）".to_string()
                                        }),
                                    None => "无可回退（已在仓库根节点）".to_string(),
                                },
                                "/diff" => {
                                    let d = match agent.git_workflow.clone() {
                                        Some(wf) => tokio::task::spawn_blocking(move || wf.diff())
                                            .await
                                            .unwrap_or_default(),
                                        None => String::new(),
                                    };
                                    if d.trim().is_empty() {
                                        "Working tree clean — no diff vs HEAD.".to_string()
                                    } else {
                                        d
                                    }
                                }
                                "/changes" => {
                                    let log = match agent.git_workflow.clone() {
                                        Some(wf) => tokio::task::spawn_blocking(move || wf.log(20))
                                            .await
                                            .unwrap_or_default(),
                                        None => Vec::new(),
                                    };
                                    if log.is_empty() {
                                        "No auto-commits yet.".to_string()
                                    } else {
                                        log.iter()
                                            .map(|e| format!("{} {}", e.sha, e.subject))
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    }
                                }
                                // `/discard` (no arg): list changed files so the
                                // user can pick one. `/discard <path>`: per-file
                                // revert to HEAD (Edit History 档A).
                                s if s == "/discard" || s.starts_with("/discard ") => {
                                    let arg = s.strip_prefix("/discard").unwrap_or("").trim();
                                    let wf_opt = agent.git_workflow.clone();
                                    if arg.is_empty() {
                                        let list = match wf_opt {
                                            Some(wf) => tokio::task::spawn_blocking(move || {
                                                wf.changed_files()
                                            })
                                            .await
                                            .unwrap_or_default(),
                                            None => Vec::new(),
                                        };
                                        if list.is_empty() {
                                            "工作区与 HEAD 一致（无文件可 discard）。".to_string()
                                        } else {
                                            let mut out =
                                String::from("当前与 HEAD 有差异的文件（/discard <path> 回滚单文件）:");
                                            for p in &list {
                                                out.push_str("\n  ");
                                                out.push_str(p);
                                            }
                                            out
                                        }
                                    } else {
                                        let path = std::path::PathBuf::from(arg);
                                        match wf_opt {
                                            Some(wf) => {
                                                let res = tokio::task::spawn_blocking(move || {
                                                    wf.discard_file(&path)
                                                })
                                                .await
                                                .unwrap_or_else(|e| Err(e.to_string()));
                                                match res {
                                                    Ok(msg) => msg,
                                                    Err(e) => format!("[discard failed: {e}]"),
                                                }
                                            }
                                            None => "git workflow 未配置.".to_string(),
                                        }
                                    }
                                }
                                // All commands entering this block are guarded
                                // by the `if` above — this is a defensive
                                // fallback in case the two lists drift.
                                _ => format!("[未知命令: {user_input}]"),
                            };
                            app.entries.push(ChatEntry::System(handled));
                            continue;
                        }

                        // Generic slash commands not yet handled above.
                        if user_input.starts_with('/')
                            && user_input != "/new"
                            && !user_input.starts_with("/mode ")
                            && user_input != "/mode"
                            && !user_input.starts_with("/add-dir ")
                            && user_input != "/add-dir"
                            && !user_input.starts_with("/skill ")
                            && user_input != "/skill"
                            && !user_input.starts_with("/webui ")
                            && user_input != "/webui"
                            && !user_input.starts_with("/discard ")
                            && user_input != "/discard"
                            && !user_input.starts_with("/resume ")
                            && user_input != "/resume"
                            && user_input != "/sessions"
                            && !user_input.starts_with("/loop")
                            && !user_input.starts_with("/app")
                            && !user_input.starts_with("/usage")
                            && !matches!(user_input.as_str(), "/undo" | "/diff" | "/changes")
                        {
                            let result = match user_input.as_str() {
                                "/help" | "/h" => {
                                    let mut msg = String::from("\x1b[1m斜杠命令:\x1b[0m\n");
                                    msg.push_str("  /help, /h        — 显示帮助\n");
                                    msg.push_str("  /new              — 新会话\n");
                                    msg.push_str("  /clear            — 清空对话历史\n");
                                    msg.push_str("  /undo             — 撤销上一次自动提交\n");
                                    msg.push_str("  /diff             — 查看工作区差异\n");
                                    msg.push_str("  /changes          — 查看自动提交历史\n");
                                    msg.push_str("  /discard [path]   — 逐文件回滚\n");
                                    msg.push_str("  /mode [name]      — 切换执行模式 (plan/build/auto/yolo)\n");
                                    msg.push_str("  /agent [name]     — 切换 agent identity\n");
                                    msg.push_str("  /plan [task]      — Plan/Build 双主代理\n");
                                    msg.push_str("  /model [name]     — 切换模型\n");
                                    msg.push_str("  /effort [level]   — 切换 reasoning 强度\n");
                                    msg.push_str("  /add-dir [path]   — 添加额外可写目录\n");
                                    msg.push_str("  /cost             — 显示 token 统计\n");
                                    msg.push_str("  /usage            — 显示 quota 使用量\n");
                                    msg.push_str("  /compact          — 手动上下文压缩\n");
                                    msg.push_str("  /distill [focus]  — 后台打包 skill\n");
                                    msg.push_str("  /skill [name] [args] — 调用 skill 模板\n");
                                    msg.push_str("  /webui            — 启动 web UI\n");
                                    msg.push_str("  /app              — 显示移动端同步地址\n");
                                    msg.push_str("  /sessions         — 列出已保存的会话\n");
                                    msg.push_str("  /resume <id>      — 恢复指定会话\n");
                                    msg.push_str("  /loop <prompt>    — 循环执行任务\n");
                                    msg.push_str("  /bg <prompt>     — 后台执行任务\n");
                                    msg.push_str("  /plugin <action>  — 管理插件\n");
                                    msg.push_str("  /quit, /q         — 退出");
                                    msg
                                }
                                "/clear" => {
                                    agent.clear_session();
                                    app.entries.clear();
                                    "对话已清除。".to_string()
                                }
                                "/cost" => {
                                    let (p, c) = agent.token_usage();
                                    let total = p + c;
                                    format!(
                                        "Token 使用: {} prompt + {} completion = {} 总计",
                                        p, c, total
                                    )
                                }
                                s if s == "/context" || s == "/compact" => {
                                    if s == "/compact" {
                                        let result = agent.compact_session().await;
                                        match result {
                                            Ok(folded) => {
                                                if folded == 0 {
                                                    "没有可压缩的消息（消息太少或已是摘要）。"
                                                        .to_string()
                                                } else {
                                                    let (msgs, tokens) = agent.context_stats();
                                                    format!(
                                                        "已压缩 {folded} 条消息。当前: {msgs} 消息 / ~{tokens} tokens"
                                                    )
                                                }
                                            }
                                            Err(e) => format!("\x1b[31m压缩失败: {e}\x1b[0m"),
                                        }
                                    } else {
                                        let count = agent.session().messages().len();
                                        format!("当前会话: {} 条消息", count)
                                    }
                                }
                                "/sessions" => {
                                    let sessions = tokio::task::spawn_blocking(
                                        dtcloud_code_core::session_store::list_sessions,
                                    )
                                    .await
                                    .unwrap_or_default();
                                    if sessions.is_empty() {
                                        "没有保存的会话。".to_string()
                                    } else {
                                        let mut msg = format!(
                                            "\x1b[1m已保存的会话 ({}):\x1b[0m",
                                            sessions.len()
                                        );
                                        for s in &sessions {
                                            let title = if s.title.is_empty() {
                                                &s.preview
                                            } else {
                                                &s.title
                                            };
                                            msg.push_str(&format!(
                                                "\n  \x1b[36m{}\x1b[0m  [{} msg]  {}",
                                                s.id.chars().take(16).collect::<String>(),
                                                s.message_count,
                                                title.chars().take(60).collect::<String>(),
                                            ));
                                        }
                                        msg
                                    }
                                }
                                s if s == "/loop" || s.starts_with("/loop ") => {
                                    let args = s.strip_prefix("/loop").unwrap_or("").trim();
                                    if args.is_empty() || args == "help" {
                                        "\x1b[1m/loop — 重复执行任务\x1b[0m\n  /loop <prompt>      启动循环（最大100轮）\n  /loop stop          停止\n  /loop status        查看状态\n  /loop max <N> <p>   指定迭代次数".to_string()
                                    } else if args == "stop" {
                                        "循环已停止。".to_string()
                                    } else if args == "status" || args == "s" {
                                        "循环状态: 空闲（TUI中后台循环需通过REPL触发）".to_string()
                                    } else {
                                        let (max, prompt) = if let Some(rest) = args.strip_prefix("max ") {
                                            let mut parts = rest.splitn(2, ' ');
                                            let max_str = parts.next().unwrap_or("10");
                                            let p = parts.next().unwrap_or("").to_string();
                                            (max_str.parse().unwrap_or(10u32), p)
                                        } else {
                                            (100u32, args.to_string())
                                        };
                                        if prompt.is_empty() {
                                            "/loop 需要提供任务描述。".to_string()
                                        } else {
                                            let provider = provider.clone();
                                            let registry = registry.clone();
                                            let qc = Arc::clone(&quota_config);
                                            let ql = Arc::clone(&quota_log);
                                            let prompt_owned = prompt.clone();
                                            tokio::spawn(async move {
                                                let mut agent = build_background_agent(
                                                    provider, registry, qc, ql,
                                                    prompt_owned.clone(),
                                                );
                                                for i in 0..max {
                                                    if agent.run(&prompt_owned).await.is_err() {
                                                        break;
                                                    }
                                                    if i > 0 && i % 10 == 0 {
                                                        // periodic break for long loops
                                                    }
                                                }
                                            });
                                            format!("\x1b[1;36m♻ 循环启动: \"{prompt}\" (最多{max}轮)\x1b[0m")
                                        }
                                    }
                                }
                                "/app" => {
                                    let port = 18787u16;
                                    let ip = detect_local_ip();
                                    let url = format!("http://{ip}:{port}");
                                    format!(
                                        "\x1b[1;36m♻ 移动端访问\x1b[0m\n  {url}\n  确保手机和电脑在同一局域网，在手机浏览器中打开。\n  如果 serve 未启动，请运行 /webui。"
                                    )
                                }
                                s if s == "/usage" || s.starts_with("/usage ") => {
                                    let entries = quota_log.read_all().unwrap_or_default();
                                    if entries.is_empty() {
                                        "暂无 token 使用记录。".to_string()
                                    } else {
                                        let mut by_model: std::collections::HashMap<String, (u64, u64)> = std::collections::HashMap::new();
                                        for e in &entries {
                                            let key = e.model_alias.clone().unwrap_or_else(|| e.model.clone());
                                            let (p, c) = by_model.entry(key).or_insert((0, 0));
                                            *p += e.prompt as u64;
                                            *c += e.completion as u64;
                                        }
                                        let mut msg = String::from("\x1b[1mToken 使用统计:\x1b[0m");
                                        for (model, (prompt, completion)) in &by_model {
                                            let total = prompt + completion;
                                            msg.push_str(&format!(
                                                "\n  \x1b[36m{model}\x1b[0m  prompt: {prompt}  completion: {completion}  总计: {total}"
                                            ));
                                        }
                                        msg
                                    }
                                }
                                s if s.starts_with("/resume ") => {
                                    let id = s.strip_prefix("/resume").unwrap_or("").trim();
                                    if id.is_empty() {
                                        "用法: /resume <session-id>  (用 /sessions 列出)"
                                            .to_string()
                                    } else {
                                        let id_owned = id.to_string();
                                        let msgs = tokio::task::spawn_blocking(move || {
                                            dtcloud_code_core::session_store::load_session(
                                                &id_owned,
                                            )
                                        })
                                        .await
                                        .unwrap_or_else(|e| {
                                            Err(std::io::Error::other(e.to_string()))
                                        });
                                        match msgs {
                                            Ok(msgs) if msgs.is_empty() => {
                                                format!("会话 {id} 不存在或为空。")
                                            }
                                            Ok(_msgs) => {
                                                let _ = agent.load_session_from(id);
                                                format!(
                                                    "\x1b[1;36m已恢复会话 {}\x1b[0m",
                                                    id.chars().take(16).collect::<String>()
                                                )
                                            }
                                            Err(e) => {
                                                format!("恢复会话失败: {e}")
                                            }
                                        }
                                    }
                                }
                                s if s.starts_with("/distill") => {
                                    let focus = s.strip_prefix("/distill").unwrap_or("").trim();
                                    let task = format!(
                                        "{}\n\n---\n\n{}",
                                        dtcloud_code_core::distill::distill_prompt(),
                                        dtcloud_code_core::distill::distill_task(focus),
                                    );
                                    // Round-2 review fix: share the TUI's
                                    // quota_log with the spawned agent so its
                                    // `Chunk::Usage` events append to the same
                                    // JSONL that `check_quota` reads.
                                    // C3 fix: propagate the parent's
                                    // `QuotaConfig` so background tasks respect
                                    // the user's `[quota.*]` enforcement gate.
                                    let provider = provider.clone();
                                    let registry = registry.clone();
                                    let qc = Arc::clone(&quota_config);
                                    let ql = Arc::clone(&quota_log);
                                    tokio::spawn(async move {
                                        let mut da = build_background_agent(
                                            provider,
                                            registry,
                                            qc,
                                            ql,
                                            task,
                                        );
                                        let _ = da.run("Distill recent workflows and package high-confidence patterns as skills.").await;
                                    });
                                    "已启动 distill (后台运行)".to_string()
                                }
                                s if s.starts_with("/bg ") => {
                                    let prompt = s.strip_prefix("/bg").unwrap_or("").trim();
                                    if prompt.is_empty() {
                                        "用法: /bg <prompt>  在后台执行任务".to_string()
                                    } else {
                                        // Round-2 review fix: share the TUI's
                                        // quota_log with the spawned agent so its
                                        // `Chunk::Usage` events append to the same
                                        // JSONL that `check_quota` reads.
                                        // C3 fix: propagate the parent's
                                        // `QuotaConfig` so background tasks respect
                                        // the user's `[quota.*]` enforcement gate.
                                        let provider = provider.clone();
                                        let registry = registry.clone();
                                        let qc = Arc::clone(&quota_config);
                                        let ql = Arc::clone(&quota_log);
                                        let prompt_owned = prompt.to_string();
                                        let prompt_display = prompt_owned.clone();
                                        tokio::spawn(async move {
                                            let mut ba = build_background_agent(
                                                provider,
                                                registry,
                                                qc,
                                                ql,
                                                String::new(),
                                            );
                                            let _ = ba.run(&prompt_owned).await;
                                        });
                                        format!("已启动后台任务: {prompt_display}")
                                    }
                                }
                                s if s.starts_with("/plugin") => {
                                    let rest = s.strip_prefix("/plugin").unwrap_or("").trim();
                                    let mut parts = rest.split_whitespace();
                                    match parts.next().unwrap_or("") {
                                        "" => "用法: /plugin install <git-url> | /plugin list | /plugin remove <name>".to_string(),
                                        "install" => {
                                            let url = parts.next().unwrap_or("");
                                            if url.is_empty() {
                                                "用法: /plugin install <git-url>".to_string()
                                            } else {
                                                match dtcloud_code_core::plugin_install::install(url) {
                                                    Ok(_) => format!("插件 {url} 安装成功"),
                                                    Err(e) => format!("安装失败: {e}"),
                                                }
                                            }
                                        }
                                        "list" => {
                                            match dtcloud_code_core::plugin_install::list_installed() {
                                                Ok(list) if list.is_empty() =>
                                                    "没有已安装的插件。".to_string(),
                                                Ok(list) =>
                                                    format!("已安装插件:\n{}", list.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>().join("\n")),
                                                Err(e) => format!("列出插件失败: {e}"),
                                            }
                                        }
                                        "remove" => {
                                            let name = parts.next().unwrap_or("");
                                            if name.is_empty() {
                                                "用法: /plugin remove <名称>".to_string()
                                            } else {
                                                match dtcloud_code_core::plugin_install::remove(name) {
                                                    Ok(true) => format!("已移除插件: {name}"),
                                                    Ok(false) => format!("插件 '{name}' 未找到"),
                                                    Err(e) => format!("移除失败: {e}"),
                                                }
                                            }
                                        }
                                        _ => "未知子命令。用法: /plugin install <git-url> | /plugin list | /plugin remove <name>".to_string(),
                                    }
                                }
                                s if s.starts_with("/image") => {
                                    let path = s.strip_prefix("/image").unwrap_or("").trim();
                                    if path.is_empty() {
                                        "用法: /image <路径>  读取图片文件".to_string()
                                    } else {
                                        let p = std::path::Path::new(path);
                                        match std::fs::read(p) {
                                            Ok(data) => {
                                                format!(
                                                    "Image file: {} ({} bytes)",
                                                    p.display(),
                                                    data.len()
                                                )
                                            }
                                            Err(e) => format!("读取图片失败: {e}"),
                                        }
                                    }
                                }
                                "/" => {
                                    let mut msg = String::from("\x1b[1;36m可用斜杠命令:\x1b[0m\n");
                                    msg.push_str("  /help           — 显示完整帮助\n");
                                    msg.push_str("  /new            — 新会话\n");
                                    msg.push_str("  /clear          — 清空对话历史\n");
                                    msg.push_str("  /undo           — 撤销上一次自动提交\n");
                                    msg.push_str("  /diff           — 查看工作区差异\n");
                                    msg.push_str("  /changes        — 查看自动提交历史\n");
                                    msg.push_str("  /discard [path] — 逐文件回滚\n");
                                    msg.push_str("  /mode [name]    — 切换执行模式\n");
                                    msg.push_str("  /agent [name]   — 切换 agent 身份\n");
                                    msg.push_str("  /plan [task]    — Plan/Build 双主代理\n");
                                    msg.push_str("  /model [name]   — 切换模型\n");
                                    msg.push_str("  /effort [level] — 调整 reasoning 强度\n");
                                    msg.push_str("  /add-dir [path] — 添加可写目录\n");
                                    msg.push_str("  /skill [name]   — 列出/调用 skill\n");
                                    msg.push_str("  /sessions       — 列出会话\n");
                                    msg.push_str("  /resume <id>    — 恢复会话\n");
                                    msg.push_str("  /loop <prompt>  — 循环执行任务\n");
                                    msg.push_str("  /distill [focus]— 提炼 skill\n");
                                    msg.push_str("  /compact        — 压缩上下文\n");
                                    msg.push_str("  /cost           — token 统计\n");
                                    msg.push_str("  /usage          — 配额使用量\n");
                                    msg.push_str("  /app            — 移动端访问\n");
                                    msg.push_str("  /bg <prompt>    — 后台执行任务\n");
                                    msg.push_str("  /plugin <action>— 管理插件\n");
                                    msg.push_str("  /image <path>   — 读取图片\n");
                                    msg.push_str(
                                        "  /webui          — 在浏览器中打开 DTCloud 编程智能体\n",
                                    );
                                    msg.push_str("\n  输入 !<cmd> 直接执行 shell 命令");
                                    msg
                                }
                                _ => {
                                    format!(
                                        "\x1b[33m未知命令: {}\x1b[0m\n输入 /help 查看可用命令",
                                        user_input
                                    )
                                }
                            };
                            app.entries.push(ChatEntry::System(result));
                            continue;
                        }

                        let _ = shared_terminal
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .draw(|f| ui::render(f, &app))?;

                        // Apply the current mode to the agent before running the turn:
                        // Plan mode hides write tools from the registry and augments the
                        // system prompt with a read-only constraint; Build mode restores
                        // the full registry and the original system prompt.
                        let plan_mode = app.mode.denies_writes();
                        if plan_mode {
                            agent.set_tool_registry(Arc::clone(&plan_registry));
                            agent.set_system_prompt(format!(
                                "{base_system_prompt}\n\n\
                                 NOTE: You are in PLAN mode — read-only. Write-capable tools \
                                 (write_file, edit_file, move_file, bash) are not available. \
                                 Do not attempt to create, modify, or delete files. Investigate \
                                 using the read-only tools and report findings only."
                            ));
                            app.entries.push(ChatEntry::System(
                                "Plan mode: write tools hidden from the agent.".to_string(),
                            ));
                        } else {
                            agent.set_tool_registry(Arc::clone(&registry));
                            agent.set_system_prompt(base_system_prompt.clone());
                        }

                        // Snapshot stats before the turn so we can compute
                        // per-turn deltas (rounds / tools / tokens / cache).
                        let (r0, t0, p0, c0, cache0) = agent.session_stats();
                        let turn_start = std::time::Instant::now();

                        // ── Thinking indicator ──
                        // Push a Thinking entry so the user sees "🤔 思考中..." with
                        // a live elapsed-time clock. The elapsed time is computed
                        // from start_time at render time, so it updates on every
                        // redraw. After run_agent_turn returns, the event loop
                        // will redraw with the correct elapsed time shown.
                        app.entries.push(ChatEntry::Thinking {
                            start_time: std::time::Instant::now(),
                        });

                        match run_agent_turn(&mut agent, &user_input).await {
                            Ok(turn_result) => {
                                for entry in turn_result {
                                    app.entries.push(entry);
                                }
                                // Pipe tool outputs to bottom panel
                                capture_tool_outputs(&agent, &mut app);
                            }
                            Err(e) => {
                                app.entries.push(ChatEntry::System(format!("Error: {e}")));
                            }
                        }

                        // ── End thinking ──
                        // Remove the now-stale Thinking entry.
                        app.entries
                            .retain(|e| !matches!(e, ChatEntry::Thinking { .. }));

                        // Post-turn summary line: deltas of rounds / tools /
                        // tokens / cache over this turn, plus elapsed time.
                        let (r1, t1, p1, c1, cache1) = agent.session_stats();
                        let prompt = r1.saturating_sub(r0);
                        let cache_hit = cache1.saturating_sub(cache0);
                        // Cache percentage = cached prompt tokens ÷ total prompt
                        // tokens billed this turn. DeepSeek bills the uncached
                        // portion at 0.1× but the hit ratio is what users
                        // recognize; report the raw hit share.
                        let cached_pct = prompt
                            .checked_div(prompt)
                            .map_or(0, |_| (cache_hit * 100 / prompt).min(100) as u8);
                        let turn_tokens = p1.saturating_sub(p0) + c1.saturating_sub(c0);
                        let turn_tools = t1.saturating_sub(t0);
                        app.entries.push(ChatEntry::Summary {
                            rounds: prompt,
                            tools: turn_tools,
                            duration: turn_start.elapsed(),
                            tokens: turn_tokens,
                            cached_pct,
                        });

                        app.recent_changes = agent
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
                        let (p, c) = agent.token_usage();
                        app.tokens_used = p.saturating_add(c);
                        refresh_git_branch(&mut app);
                        // Refresh task chain tree from registry after each turn.
                        app.refresh_task_tree();
                    }
                } // end Event::Key
                Event::Mouse(mouse) => {
                    handle_mouse_event(&mut app, mouse);
                }
            }
        }

        if app.should_quit {
            break;
        }
    }

    // 终端还原由 _guard 的 Drop 保证。
    Ok(())
}


fn build_background_agent(
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    quota_config: Arc<dtcloud_code_config::quota::QuotaConfig>,
    quota_log: Arc<dtcloud_code_core::quota_log::UsageLog>,
    system_prompt: String,
) -> dtcloud_code_core::agent::Agent {
    let cfg = dtcloud_code_core::agent::AgentConfig {
        max_steps: 10,
        system_prompt,
        session_id: String::new(),
        max_subagent_depth: 1,
        context_window: 0,
        auto_mode: false,
        quota: (*quota_config).clone(),
    };
    dtcloud_code_core::agent::Agent::new(provider, registry, cfg)
        .with_quota_log(quota_log)
}

fn build_tui_config(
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
        quota_log,
    } = cfg;

    let mut app = App::new();
    app.load_project_files();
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
    refresh_git_branch(&mut app);

    let (tx, rx) = mpsc::unbounded_channel();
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

    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    let initial_preset = if yolo {
        dtcloud_code_permission::ModePreset::by_name("yolo").expect("yolo preset exists")
    } else {
        dtcloud_code_permission::ModePreset::by_name("build").expect("build preset exists")
    };
    if let Some(gate) = build_gate(&config, yolo, initial_preset, pause.clone()) {
        agent = agent.with_permission_gate_arc(Some(gate));
    }
    agent = agent.with_sandbox(sandbox);
    agent = agent.with_network_sandbox(network_sandbox);
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    agent = agent.with_quota_log(Arc::clone(&quota_log));

    {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(
            dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd),
        ));
    }

    let project_key = std::env::current_dir()
        .ok()
        .and_then(|p| p.canonicalize().ok())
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
        quota_log,
        quota_config,
        shared_terminal,
        app,
        rx,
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

static WEBUI_HANDLE: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// RAII 守卫：在 Drop 时恢复终端（关闭 raw mode + 退出备用屏）。
/// 这样 run_tui 中任一 `?` 提前返回也会还原用户 shell，不会停留在
/// raw 模式 + 备用屏。注意：release 构建为 panic=abort，Drop 无法兜住
/// panic，但能覆盖所有 `?` 提前返回路径。
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), LeaveAlternateScreen);
    }
}

/// Run a single agent turn and capture transcript entries.
async fn run_agent_turn(
    agent: &mut dtcloud_code_core::agent::Agent,
    input: &str,
) -> anyhow::Result<Vec<ChatEntry>> {
    // Mode-specific tool-registry and system-prompt are applied by the caller
    // before invoking this function; here we just drive one agent turn.
    //
    // Attach a SINK chunk sender so the agent treats this as a streaming
    // context (serve/TUI): without one, the agent streams the model's text
    // deltas via `eprint!` straight to stderr. Inside the alternate-screen
    // TUI, stderr writes land on the same terminal surface and overwrite the
    // rendered frame — the AI text then bleeds across both the chat area and
    // the input box. We drain the events here (the TUI renders only the final
    // assistant message after the turn, fetched from the session below);
    // their sole purpose is to suppress the stderr path. Restore the previous
    // sender afterward so we don't disturb any caller-managed state.
    let (sink_tx, mut sink_rx) =
        tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let prev_sender = agent.swap_chunk_sender(Some(sink_tx));
    let result = agent.run(input).await;
    // Drain any queued events so the channel drops cleanly, then restore.
    while sink_rx.try_recv().is_ok() {}
    agent.swap_chunk_sender(prev_sender);
    let mut entries = Vec::new();

    match result {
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
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            entries.push(ChatEntry::System("Cancelled.".to_string()));
        }
        Err(e) => {
            entries.push(ChatEntry::System(format!("Error: {e}")));
        }
    }

    Ok(entries)
}

/// Try to read an image from the system clipboard and save it.
fn try_paste_clipboard_image() -> Option<String> {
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
fn refresh_changes_view(app: &mut App, agent: &dtcloud_code_core::agent::Agent) {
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
fn discard_selected_file(app: &mut App, agent: &dtcloud_code_core::agent::Agent) {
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

/// Refresh `app.git_branch` via `git rev-parse --abbrev-ref HEAD`.
/// Cached shell-out (cheap; called at startup + after each turn). Empty when
/// not in a git repo — mirrors Hermes' "workspace context" status field.
fn refresh_git_branch(app: &mut App) {
    let out = std::process::Command::new("git")
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output();
    if let Ok(out) = out {
        if out.status.success() {
            app.git_branch = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return;
        }
    }
    app.git_branch.clear();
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
fn build_gate(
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
    Some(std::sync::Arc::new(
        dtcloud_code_permission::Gate::with_approver(
            policy,
            Some(std::sync::Arc::new(crate::tui::approver::TuiApprover::new(
                pause,
            ))),
        ),
    ))
}

/// Build a network egress sandbox for the given preset (TUI /mode hot-switch).
fn build_network_sandbox(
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
fn paste_text_from_clipboard() -> Option<String> {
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
            fn name(&self) -> &str { "noop" }
            fn model(&self) -> &str { "noop-model" }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> dtcloud_code_core::error::Result<tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>>
            {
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
            roundtrip.models.get("noop-model").map(|m| m.tokens_per_window),
            Some(9_999),
            "tokens_per_window must propagate"
        );
        assert_eq!(
            roundtrip.models.get("noop-model").and_then(|m| m.weekly_tokens),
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
            fn name(&self) -> &str { "noop" }
            fn model(&self) -> &str { "noop-model" }
            async fn stream(
                &self,
                _request: Request,
                _cancel: tokio_util::sync::CancellationToken,
            ) -> dtcloud_code_core::error::Result<tokio::sync::mpsc::Receiver<dtcloud_code_core::error::Result<Chunk>>>
            {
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
}
