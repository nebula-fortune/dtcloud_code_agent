//! 输入区渲染。

use crate::tui::state::App;
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

pub(super) fn render_input(f: &mut Frame, app: &App, area: Rect) {
    // Clear the area first to prevent any residue from previous renders.
    f.render_widget(Clear, area);

    let text_style = if app.input_focused {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    // 模式决定边框色 + 标签。标题只保留模式名，快捷键提示移到底部状态条。
    // 旁路视图优先：标题与边框标明「旁路问答」，提示当前输入走向。
    let (mode_tag, border_color) = if app.side_view {
        (" 旁路问答 ", theme::sys_accent())
    } else {
        match app.mode {
            crate::tui::state::Mode::Plan => (" 规划模式 ", theme::warn_fg()),
            crate::tui::state::Mode::Build => (" 执行模式 ", theme::role_user()),
        }
    };
    // 「下一步建议」：仅当输入为空时整行替换为灰色建议 + Tab 提示（对标
    // MiniMax Code 的 placeholder 形态）。硬件光标仍画在输入区行首——
    // 与占位文本并存是刻意的：暗示「这里可以打字，也可以 Tab 采纳」。
    let paragraph = if app.input.is_empty() {
        // 主线建议不进旁路视图：占位只在主会话输入框显示。
        match app
            .suggestion
            .as_deref()
            .filter(|_| app.input_focused && !app.side_view)
        {
            Some(suggestion) => Paragraph::new(vec![Line::from(vec![
                Span::styled(suggestion, Style::default().fg(theme::dim())),
                Span::styled("  ⇥Tab 填入", Style::default().fg(Color::DarkGray)),
            ])])
            .style(text_style),
            None => Paragraph::new(app.input.as_str()).style(text_style),
        }
    } else {
        Paragraph::new(app.input.as_str()).style(text_style)
    };
    let input = paragraph
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(border_color))
                .title(Span::styled(
                    mode_tag,
                    Style::default()
                        .fg(border_color)
                        .add_modifier(Modifier::BOLD),
                )),
        )
        .wrap(Wrap { trim: true });
    f.render_widget(input, area);

    // Place cursor. `cursor_pos` is a BYTE offset (String's native unit, used
    // for insert/remove in app.rs), but the terminal cursor moves by DISPLAY
    // ROW+COLUMN. Multi-line drafts (Shift/Ctrl+Enter / multi-line paste):
    // row = newlines before the cursor; col = display width of the current
    // line's prefix (multibyte 中文/emoji handled via width). NOTE: a single
    // line wider than the box still wraps and drifts the hardware cursor
    // (pre-existing limitation).
    let cursor_pos = app.cursor_pos.min(app.input.len());
    let prefix = &app.input[..cursor_pos];
    let cursor_row = prefix.matches('\n').count() as u16;
    let line_start = prefix.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let cursor_col = UnicodeWidthStr::width(&prefix[line_start..]);
    f.set_cursor_position((area.x + 1 + cursor_col as u16, area.y + 1 + cursor_row));
}
