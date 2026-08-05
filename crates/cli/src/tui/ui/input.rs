//! 输入区渲染。

use crate::tui::state::App;
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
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
    let (mode_tag, border_color) = match app.mode {
        crate::tui::state::Mode::Plan => (" 规划模式 ", theme::warn_fg()),
        crate::tui::state::Mode::Build => (" 执行模式 ", theme::role_user()),
    };
    let input = Paragraph::new(app.input.as_str())
        .style(text_style)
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
    // COLUMNS. For multibyte chars (中文/emoji) byte count > column count, so
    // we must convert via the Unicode display width of the text before the
    // cursor — otherwise the cursor drifts ahead of the typed text.
    let cursor_pos = app.cursor_pos.min(app.input.len());
    let prefix = &app.input[..cursor_pos];
    let cursor_col = UnicodeWidthStr::width(prefix);
    f.set_cursor_position((area.x + 1 + cursor_col as u16, area.y + 1));
}
