//! 鼠标事件处理：点击映射到底栏 Tab / 侧栏 / 模式切换。

use crate::tui::state::{App, BottomPanelTab, ChatEntry, Mode};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

/// 滚轮一格对应的聊天记录行数。
const CHAT_SCROLL_WHEEL_LINES: usize = 3;

pub(crate) fn handle_mouse_event(app: &mut App, mouse: MouseEvent) {
    let MouseEvent {
        kind, column, row, ..
    } = mouse;

    // Wheel events first: the alternate screen has no terminal scrollback of
    // its own, so the app owns transcript scrolling.
    match kind {
        MouseEventKind::ScrollUp => {
            app.scroll_chat_up(CHAT_SCROLL_WHEEL_LINES);
            return;
        }
        MouseEventKind::ScrollDown => {
            app.scroll_chat_down(CHAT_SCROLL_WHEEL_LINES);
            return;
        }
        MouseEventKind::Down(MouseButton::Left) => {}
        _ => return,
    }
    let col = column;
    // row is already u16 from destructuring
    let terminal_size = crossterm::terminal::size().unwrap_or((100, 24));

    // ── Bottom panel tab bar (row = terminal_height - 1) ──
    // Click on a tab name to switch tabs; click on "✕" to close panel.
    if app.bottom_panel_visible && row == app_bottom_bar_row(app) {
        handle_bottom_bar_click(app, col);
        return;
    }

    // ── Bottom panel close button (top row of bottom panel) ──
    if app.bottom_panel_visible && row == app_bottom_panel_tab_row(app) {
        // Tab bar is at the top of the bottom panel area
        let tabs = [
            (">_\x20终端", "Terminal"),
            ("✕\x20问题", "Problems"),
            ("≡\x20输出", "Output"),
            ("◆\x20调试", "Debug"),
        ];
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
    if row == 0 {
        // 列 0-3:侧边栏 [≡] 指示符,等价于 Ctrl+B。
        if col <= 3 {
            app.set_sidebar_mode(app.sidebar_mode.toggle());
            if !app.sidebar_mode.renders_sidebar() {
                app.file_explorer_focused = false;
                app.mutate_file_search(|q| q.clear());
            }
            app.entries.push(ChatEntry::System(format!(
                "侧边栏:{}",
                app.sidebar_mode.label()
            )));
            return;
        }
        // 中段:模式徽章 (BUILD/PLAN)。
        if col > 20 && col < 50 {
            let mode_col = app.project_name.len() as u16 + 32;
            if col >= mode_col && col <= mode_col + 12 {
                app.mode = match app.mode {
                    Mode::Plan => Mode::Build,
                    Mode::Build => Mode::Plan,
                };
            }
        }
    }

    handle_sidebar_click(app, col, row, terminal_size.0, terminal_size.1);
}

/// 将侧栏点击坐标映射到搜索框或当前滚动窗口内的文件项。
pub(super) fn handle_sidebar_click(app: &mut App, col: u16, row: u16, width: u16, height: u16) {
    if width < 100 || col >= 30 || !app.sidebar_mode.renders_sidebar() {
        return;
    }
    let panel_rows = if app.bottom_panel_visible { 8 } else { 0 };
    let body_height = height.saturating_sub(1 + 4 + panel_rows + 1);
    if row == 1 {
        app.file_explorer_focused = true;
        app.input_focused = false;
        return;
    }
    if row < 3 || row > body_height {
        return;
    }

    let entries = app.file_tree_entries();
    let footer_rows = if app.task_tree.is_empty() { 2 } else { 3 };
    let file_rows = (body_height as usize).saturating_sub(2 + footer_rows);
    let selected = app
        .file_explorer_selected
        .min(entries.len().saturating_sub(1));
    let start = selected.saturating_add(1).saturating_sub(file_rows);
    let visible_index = row.saturating_sub(3) as usize;
    let index = start + visible_index;
    if visible_index >= file_rows || index >= entries.len() {
        return;
    }

    app.file_explorer_selected = index;
    app.file_explorer_focused = true;
    app.input_focused = false;
    app.activate_selected_file_entry();
}

/// Calculate which row the bottom bar is on.
pub(super) fn app_bottom_bar_row(_app: &App) -> u16 {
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
pub(super) fn app_bottom_panel_tab_row(_app: &App) -> u16 {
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
pub(super) fn handle_bottom_bar_click(app: &mut App, col: u16) {
    // Mode toggle: click within first 12 characters
    if col <= 12 {
        app.mode = match app.mode {
            Mode::Plan => Mode::Build,
            Mode::Build => Mode::Plan,
        };
    }
}
