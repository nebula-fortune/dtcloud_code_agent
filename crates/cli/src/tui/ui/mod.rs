//! TUI rendering.

mod chat;
mod chrome;
mod input;
mod panel;

#[cfg(test)]
mod tests;

use crate::tui::state::App;
use crate::tui::widgets;
use ratatui::{
    layout::{Constraint, Direction, Layout},
    style::Style,
    Frame,
};

use chat::render_chat;
use chrome::{render_bottom_bar, render_sidebar, render_title_bar};
use input::render_input;
use panel::{render_bottom_panel, render_changes_panel};

/// A single character together with its style, used as the unit for wrapping.
type Cell = (char, Style);
/// A word for wrapping: its cells, display width, and whether it had a
/// leading space before it.
type Word = (Vec<Cell>, usize, bool);

/// Render the full TUI.
///
/// Layout (top → bottom):
/// ```text
/// ┌───────────────────────────────────────────────┐
/// │ 顶部标题栏 (1行): DTCloud · 项目名 · 主题 · 模式  │
/// ├───────────┬───────────────────────────────────┤
/// │           │                                   │
/// │ 左侧边栏  │         聊天区                    │
/// │ (文件树)  │     (对话历史 + 滚动)             │
/// │           │                                   │
/// ├───────────┴───────────────────────────────────┤
/// │ 输入区 (4行): 模式色边框                      │
/// ├───────────────────────────────────────────────┤
/// │ 底部面板 (可选, 高度可变)                     │
/// ├───────────────────────────────────────────────┤
/// │ 底部状态条 (1行): 状态·tokens·耗时·分支·模式  │
/// └───────────────────────────────────────────────┘
/// ```
/// 左侧边栏在窄终端(<100列)或非 Full 模式时自动隐藏，回退到纯竖向布局。
pub fn render(f: &mut Frame, app: &mut App) {
    let area = f.area();

    let sidebar_w = if app.sidebar_mode.renders_sidebar() {
        30
    } else {
        0
    };

    // ── 主纵向分割: 标题(1) + 主体(min) + 输入(随草稿增高) + 底部面板(可选) + 状态(1) ──
    let mut constraints = vec![
        Constraint::Length(1),                     // title bar
        Constraint::Min(3),                        // body (chat ± sidebar)
        Constraint::Length(app.input_row_count()), // input area (grows with multi-line drafts)
    ];

    // Bottom panel (when visible)
    if app.bottom_panel_visible {
        constraints.push(Constraint::Length(8)); // bottom panel height
    }

    constraints.push(Constraint::Length(1)); // bottom status bar

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    render_title_bar(f, app, outer[0]);

    if area.width < 100 || sidebar_w == 0 {
        // 窄屏或侧栏完全收起: 仅聊天
        render_chat(f, app, outer[1]);
    } else {
        // 宽屏 + 侧栏可见(或动画展开中): 侧栏(sidebar_w 列) + 聊天
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(sidebar_w), Constraint::Min(3)])
            .split(outer[1]);
        render_sidebar(f, app, body[0]);
        render_chat(f, app, body[1]);
    }

    render_input(f, app, outer[2]);

    // Bottom panel rendering
    let mut panel_idx = 3;
    if app.bottom_panel_visible {
        render_bottom_panel(f, app, outer[panel_idx]);
        panel_idx += 1;
    }

    render_bottom_bar(f, app, outer[panel_idx]);

    // ── 弹窗覆盖层 ──
    if app.file_picker.active {
        widgets::render_file_picker(f, app);
    }
    if app.show_changes {
        render_changes_panel(f, app);
    }
    if app.skill_picker.active {
        widgets::render_skill_picker(f, app);
    }
    if app.help_panel.active {
        widgets::render_help_panel(f, app);
    }
}
