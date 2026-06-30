//! TUI rendering.

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
};
use crate::tui::app::{App, ChatEntry};

/// Render the full TUI.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),   // chat area
            Constraint::Length(3), // input area
        ])
        .split(f.area());

    render_chat(f, app, chunks[0]);
    render_input(f, app, chunks[1]);

    // File picker popup overlay.
    if app.file_picker.active {
        render_file_picker(f, app);
    }
}

fn render_chat(f: &mut Frame, app: &App, area: Rect) {
    let items: Vec<ListItem> = app
        .entries
        .iter()
        .map(|entry| match entry {
            ChatEntry::User(msg) => {
                let lines: Vec<Line> = msg.lines().map(|l| Line::from(Span::styled(
                    format!("  {}", l),
                    Style::default().fg(Color::Green),
                ))).collect();
                let mut all = vec![Line::from(Span::styled(
                    "❯ You",
                    Style::default().fg(Color::Green).add_modifier(Modifier::BOLD),
                ))];
                all.extend(lines);
                ListItem::new(all)
            }
            ChatEntry::Assistant(msg) => {
                let lines: Vec<Line> = msg.lines().map(|l| Line::from(Span::styled(
                    format!("  {}", l),
                    Style::default().fg(Color::Cyan),
                ))).collect();
                let mut all = vec![Line::from(Span::styled(
                    "◆ Assistant",
                    Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ))];
                all.extend(lines);
                ListItem::new(all)
            }
            ChatEntry::Tool { name, result, success } => {
                let icon = if *success { "✓" } else { "✗" };
                let color = if *success { Color::Yellow } else { Color::Red };
                let display = if result.len() > 200 {
                    format!("{}…", &result[..200])
                } else {
                    result.clone()
                };
                let lines: Vec<Line> = display.lines().map(|l| Line::from(Span::styled(
                    format!("    {}", l),
                    Style::default().fg(color),
                ))).collect();
                let mut all = vec![Line::from(vec![
                    Span::styled(format!("▶ {}", name), Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD)),
                    Span::styled(format!(" {}", icon), Style::default().fg(color)),
                ])];
                all.extend(lines);
                ListItem::new(all)
            }
            ChatEntry::System(msg) => {
                ListItem::new(Line::from(Span::styled(
                    format!("ℹ {}", msg),
                    Style::default().fg(Color::DarkGray),
                )))
            }
        })
        .collect();

    let chat = List::new(items)
        .block(Block::default()
            .borders(Borders::NONE)
            .title(Span::styled(
                " DtcloudCode ",
                Style::default().fg(Color::Magenta).add_modifier(Modifier::BOLD),
            )));
    f.render_widget(chat, area);
}

fn render_input(f: &mut Frame, app: &App, area: Rect) {
    let style = if app.input_focused {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    let mode_label = match app.mode {
        crate::tui::app::Mode::Plan => " PLAN ",
        crate::tui::app::Mode::Build => " BUILD ",
    };
    let border_color = match app.mode {
        crate::tui::app::Mode::Plan => Color::Yellow,
        crate::tui::app::Mode::Build => Color::Green,
    };
    let input = Paragraph::new(app.input.as_str())
        .style(style)
        .block(Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color))
            .title(format!("{} (Tab=toggle, Enter=send, Esc=quit) ", mode_label)))
        .wrap(Wrap { trim: true });
    f.render_widget(input, area);

    // Place cursor.
    f.set_cursor_position((
        area.x + 1 + app.cursor_pos as u16,
        area.y + 1,
    ));
}

/// Render a popup overlay with file picker results.
fn render_file_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    // Popup size: 60% width, 40% height, centered.
    let popup_width = (area.width as f32 * 0.6) as u16;
    let popup_height = (area.height as f32 * 0.4).min(15.0) as u16;
    let popup_x = (area.width.saturating_sub(popup_width)) / 2;
    let popup_y = (area.height.saturating_sub(popup_height)) / 2;
    let popup = Rect::new(popup_x, popup_y, popup_width.max(30), popup_height.max(5));

    f.render_widget(Clear, popup);

    let items: Vec<ListItem> = if app.file_picker.matches.is_empty() {
        if app.file_picker.query.is_empty() {
            vec![ListItem::new(Line::from(Span::styled(
                "Type to search files… (Esc to cancel)",
                Style::default().fg(Color::DarkGray),
            )))]
        } else {
            vec![ListItem::new(Line::from(Span::styled(
                "No matching files",
                Style::default().fg(Color::Red),
            )))]
        }
    } else {
        app.file_picker
            .matches
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let style = if i == app.file_picker.selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(Span::styled(format!(" {}", path), style)))
            })
            .collect()
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(format!(" @ find files (query: {}) ", app.file_picker.query)),
        );
    f.render_widget(list, popup);
}
