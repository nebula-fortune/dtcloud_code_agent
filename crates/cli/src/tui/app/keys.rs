//! `impl App`：键盘事件处理（主输入 / picker / skill / help 面板）。

use crate::tui::state::{App, BottomPanelTab, ChatEntry, Mode};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// PgUp/PgDn 在聊天记录中的滚动步长（与 changes 面板的 10 行对齐）。
const CHAT_SCROLL_PAGE_LINES: usize = 10;

/// Esc 双击退出的时间窗，与 runtime 空闲 Ctrl+C 的 2 秒判定保持一致。
const ESC_QUIT_WINDOW: std::time::Duration = std::time::Duration::from_secs(2);

/// Ctrl+/——主/旁路视图切换键（MiniMax side conversations 的 /side 键位）。
///
/// 用户按的是同一个键，到达 TUI 时却有三种形态：它们在终端里都是同一个
/// 控制码 0x1F，由各平台的 crossterm 后端各自反推出来。
/// - Windows 传统控制台窗口：`Char('/')` + CONTROL（按键记录里带着真实的
///   虚拟键）；
/// - Windows 伪终端（Windows Terminal、VS Code 集成终端等 ConPTY 宿主）：
///   conhost 把 0x1F 合成为 `Shift+Ctrl+-`，解出来是 `Char('-')` +
///   SHIFT | CONTROL（2026-11-28 在 ConPTY 下实测；只认第一种形态时，这些
///   终端里 Ctrl+/ 完全不触发，旁路视图也就切不回来）；
/// - Unix：crossterm 把 0x1C..=0x1F 映射成 `Char('4'..='7')` + CONTROL。
///   这一条只在 Unix 认——Windows 上 Ctrl+7 是字面的 `Char('7')`，不是
///   控制码。
pub(crate) fn is_side_view_toggle(key: &KeyEvent) -> bool {
    if !key.modifiers.contains(KeyModifiers::CONTROL) {
        return false;
    }
    match key.code {
        KeyCode::Char('/') => true,
        KeyCode::Char('-') => key.modifiers.contains(KeyModifiers::SHIFT),
        #[cfg(unix)]
        KeyCode::Char('7') => true,
        _ => false,
    }
}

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
        if self.file_explorer_focused
            && self.sidebar_mode.renders_sidebar()
            && !self.all_files.is_empty()
        {
            match key.code {
                KeyCode::Up => {
                    self.file_explorer_selected = self.file_explorer_selected.saturating_sub(1);
                    return None;
                }
                KeyCode::Down => {
                    let entries = self.file_tree_entries();
                    if self.file_explorer_selected + 1 < entries.len() {
                        self.file_explorer_selected += 1;
                    }
                    return None;
                }
                KeyCode::Enter => {
                    self.activate_selected_file_entry();
                    return None;
                }
                KeyCode::Esc => {
                    self.file_explorer_focused = false;
                    self.mutate_file_search(|q| q.clear());
                    return None;
                }
                KeyCode::Char(c)
                    if matches!(
                        key.modifiers,
                        crossterm::event::KeyModifiers::NONE
                            | crossterm::event::KeyModifiers::SHIFT
                    ) =>
                {
                    self.mutate_file_search(|q| q.push(c));
                    self.file_explorer_selected = 0;
                    return None;
                }
                KeyCode::Backspace => {
                    self.mutate_file_search(|q| {
                        q.pop();
                    });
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

        // Ctrl+B — direct show/hide toggle. Compact remains available via /sidebar.
        if key.modifiers == crossterm::event::KeyModifiers::CONTROL
            && matches!(key.code, KeyCode::Char('b') | KeyCode::Char('B'))
        {
            let new_mode = self.sidebar_mode.toggle();
            self.set_sidebar_mode(new_mode);
            if !self.sidebar_mode.renders_sidebar() {
                self.file_explorer_focused = false;
                self.mutate_file_search(|q| q.clear());
            }
            self.entries.push(ChatEntry::System(format!(
                "侧边栏:{}",
                self.sidebar_mode.label()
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
                self.set_sidebar_mode(crate::tui::state::SidebarMode::Full);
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
            self.set_sidebar_mode(crate::tui::state::SidebarMode::Full);
            self.mutate_file_search(|q| q.clear());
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
                // Shift+Enter / Ctrl+Enter — 换行继续输入（多行草稿；终端需
                // 支持修饰 Enter 的上报，如 Windows Terminal / kitty 协议）。
                // 多行对齐 Aider / Codex CLI 的 composer 行为。
                if key.modifiers.intersects(
                    crossterm::event::KeyModifiers::SHIFT | crossterm::event::KeyModifiers::CONTROL,
                ) {
                    self.exit_history_browsing();
                    self.invalidate_suggestion();
                    self.input.insert(self.cursor_pos, '\n');
                    self.cursor_pos += 1;
                    return None;
                }
                let input = self.input.trim().to_string();
                if !input.is_empty() {
                    self.record_history(&input);
                    self.entries.push(ChatEntry::user(input.clone()));
                    self.input.clear();
                    self.cursor_pos = 0;
                    // 提交即开启新 turn：旧建议作废（execute_turn 入口还会
                    // 再清一次，覆盖 /skill 等不经过此处的提交路径）。
                    self.invalidate_suggestion();
                    return Some(input);
                }
                None
            }
            KeyCode::Char(c) => {
                // 打字即失效「下一步建议」——建议只在空输入时展示，但用户
                // 删回空格后不应看到被自己无视过的旧建议（对齐上游语义）。
                self.invalidate_suggestion();
                // 编辑输入即退出历史浏览态（当前文本转为草稿）。
                self.exit_history_browsing();
                if matches!(c, '@' | '#') {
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
                self.invalidate_suggestion();
                self.exit_history_browsing();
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
                self.invalidate_suggestion();
                self.exit_history_browsing();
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
            // ↑/↓ — 输入历史浏览（readline 惯例：Up 从最近一条往回翻，进入
            // 浏览态时保存草稿；Down 回到底恢复草稿）。文件浏览器聚焦时该键
            // 在更早的分支已被消费，不会到这里。
            KeyCode::Up => {
                self.history_prev();
                None
            }
            KeyCode::Down => {
                self.history_next();
                None
            }
            // PgUp/PgDn 回看聊天记录；↑/↓ 仍归文件浏览器或输入光标。
            KeyCode::PageUp => {
                self.scroll_chat_up(CHAT_SCROLL_PAGE_LINES);
                None
            }
            KeyCode::PageDown => {
                self.scroll_chat_down(CHAT_SCROLL_PAGE_LINES);
                None
            }
            KeyCode::Tab => {
                // 上下文 Tab：建议可见（空输入 + 有建议）时 Tab = 整句填入
                // （对标 MiniMax Code；机制同 @/# 选择器的 Tab 接受）；
                // 否则保持原语义——切换 Plan/Build 模式。旁路视图不吃主线
                // 建议：建议属于主线状态，旁路会话里 Tab 保持模式切换。
                if self.input.is_empty() && !self.side_view {
                    if let Some(suggestion) = self.suggestion.take() {
                        self.input = suggestion;
                        self.cursor_pos = self.input.len();
                        return None;
                    }
                }
                self.mode = match self.mode {
                    Mode::Plan => Mode::Build,
                    Mode::Build => Mode::Plan,
                };
                self.entries
                    .push(ChatEntry::System(format!("已切换到 {} 模式", self.mode)));
                None
            }
            KeyCode::Esc => {
                // 双击退出：Esc 常被输入法取消或顺手按下，单次直接退出会
                // 误伤进行中的会话；2 秒内第二次才退出（与空闲 Ctrl+C 一致）。
                let now = std::time::Instant::now();
                let repeated = self
                    .last_esc_at
                    .is_some_and(|at| now.duration_since(at) < ESC_QUIT_WINDOW);
                if repeated {
                    self.should_quit = true;
                } else {
                    self.last_esc_at = Some(now);
                    self.entries.push(ChatEntry::System(
                        "再按一次 Esc 退出（Ctrl-D 直接退出）。".to_string(),
                    ));
                }
                None
            }
            _ => None,
        }
    }

    /// 展开选中目录，或把选中文件作为上下文插入输入框。
    pub(super) fn activate_selected_file_entry(&mut self) {
        let entries = self.file_tree_entries();
        let Some((_, _, path, is_dir, is_expanded)) = entries.get(self.file_explorer_selected)
        else {
            return;
        };
        if *is_dir {
            self.set_dir_expanded(path, !*is_expanded);
            return;
        }

        let context = if path.contains(' ') {
            format!("@{{{path}}} ")
        } else {
            format!("@{path} ")
        };
        self.input.insert_str(self.cursor_pos, &context);
        self.cursor_pos += context.len();
        self.file_picker.remember(path);
        self.input_focused = true;
        self.file_explorer_focused = false;
        self.mutate_file_search(|q| q.clear());
    }

    /// Handle keys while the @/# file picker is active.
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
                    let marker = self
                        .picker_anchor
                        .and_then(|anchor| self.input[anchor..].chars().next())
                        .filter(|c| matches!(c, '@' | '#'))
                        .unwrap_or('@');
                    let ref_text = if path.contains(' ') {
                        format!("{marker}{{{path}}} ")
                    } else {
                        format!("{marker}{path} ")
                    };
                    self.file_picker.remember(&path);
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
        // 输入被编辑：未填入的建议作废。
        self.invalidate_suggestion();
        self.file_picker.active = false;
        self.file_picker.query.clear();
        self.file_picker.matches.clear();
        self.file_picker.selected = 0;
    }
}
