//! 底部面板渲染：终端输出 / 变更 / diff / 文件 / 日志。

use crate::tui::state::{App, BottomPanelTab, ChangesView};
use crate::tui::theme;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};

pub(super) fn render_bottom_panel(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    // ── 标签栏 ──
    let tabs = [
        BottomPanelTab::Terminal,
        BottomPanelTab::Problems,
        BottomPanelTab::Output,
        BottomPanelTab::Debug,
    ];

    let tab_spans: Vec<Span> = {
        let mut spans = Vec::new();
        for tab in tabs.iter() {
            let is_active = *tab == app.bottom_panel_tab;
            let tab_text = format!(" {} {} ", tab.icon(), tab.label());
            let style = if is_active {
                Style::default()
                    .fg(Color::Black)
                    .bg(theme::role_assistant())
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::dim())
            };
            spans.push(Span::styled(tab_text, style));
            spans.push(Span::raw(" "));
        }
        spans
    };

    // Add close button at the end
    let mut title_spans = tab_spans;
    title_spans.push(Span::styled(
        " ✕ ",
        Style::default()
            .fg(theme::err_fg())
            .add_modifier(Modifier::BOLD),
    ));

    // ── 面板内容 ──
    let content_area = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(area);

    // 标题行
    let title = Paragraph::new(Line::from(title_spans)).style(Style::default().bg(Color::DarkGray));
    f.render_widget(title, content_area[0]);

    // 内容区域
    let content_lines: Vec<Line> = match app.bottom_panel_tab {
        BottomPanelTab::Terminal => {
            if app.terminal_lines.is_empty() {
                vec![Line::from(Span::styled(
                    " 终端已就绪。输入命令或等待代理执行...",
                    Style::default().fg(theme::dim()),
                ))]
            } else {
                app.terminal_lines
                    .iter()
                    .map(|l| {
                        Line::from(Span::styled(
                            format!(" {}", l),
                            Style::default().fg(Color::White),
                        ))
                    })
                    .collect()
            }
        }
        BottomPanelTab::Problems => {
            if app.panel_messages.is_empty() {
                vec![Line::from(Span::styled(
                    " 没有问题。",
                    Style::default().fg(theme::dim()),
                ))]
            } else {
                app.panel_messages
                    .iter()
                    .map(|(msg, state)| {
                        let (color, _) = state.color();
                        Line::from(vec![
                            Span::styled(" ● ", Style::default().fg(color)),
                            Span::styled(msg.as_str(), Style::default().fg(Color::White)),
                        ])
                    })
                    .collect()
            }
        }
        BottomPanelTab::Output => {
            if app.panel_messages.is_empty() {
                vec![Line::from(Span::styled(
                    " 输出面板为空。",
                    Style::default().fg(theme::dim()),
                ))]
            } else {
                app.panel_messages
                    .iter()
                    .map(|(msg, _)| {
                        Line::from(Span::styled(
                            format!(" {}", msg),
                            Style::default().fg(Color::White),
                        ))
                    })
                    .collect()
            }
        }
        BottomPanelTab::Debug => {
            vec![
                Line::from(Span::styled(
                    format!(" 模式: {}", app.mode),
                    Style::default().fg(theme::sidebar_fg()),
                )),
                Line::from(Span::styled(
                    format!(" 模型: {}", app.model_name),
                    Style::default().fg(theme::sidebar_fg()),
                )),
                Line::from(Span::styled(
                    format!(" Tokens: {}", app.tokens_used),
                    Style::default().fg(theme::sidebar_fg()),
                )),
                Line::from(Span::styled(
                    format!(" 分支: {}", app.git_branch),
                    Style::default().fg(theme::sidebar_fg()),
                )),
                Line::from(Span::styled(
                    format!(" 主题: {:?}", app.theme),
                    Style::default().fg(theme::sidebar_fg()),
                )),
                Line::from(Span::styled(
                    format!(" 文件数: {}", app.all_files.len()),
                    Style::default().fg(theme::sidebar_fg()),
                )),
            ]
        }
    };

    let content = Paragraph::new(content_lines).block(Block::default().borders(Borders::NONE));
    f.render_widget(content, content_area[1]);
}

pub(super) fn render_changes_panel(f: &mut Frame, app: &App) {
    let area = f.area();
    let panel_width = (f32::from(area.width) * 0.85) as u16;
    let panel_height = (f32::from(area.height) * 0.80).min(32.0) as u16;
    let panel_x = (area.width.saturating_sub(panel_width)) / 2;
    let panel_y = (area.height.saturating_sub(panel_height)) / 2;
    let panel = Rect::new(panel_x, panel_y, panel_width.max(40), panel_height.max(8));

    f.render_widget(Clear, panel);

    // Inner content height minus top+bottom borders.
    let inner_height = panel.height.saturating_sub(2) as usize;

    let (title, lines): (&'static str, Vec<Line<'static>>) = match app.changes_view {
        ChangesView::Diff => (
            " 变更 Diff vs HEAD (Tab=文件 · ↑↓/PgUp·PgDn/Home·End 滚动 · Esc 关闭) ",
            render_diff_lines(&app.diff_text),
        ),
        ChangesView::Files => (
            " 逐文件裁决 (Tab=Diff · ↑↓ 选中 · d=discard 回滚此文件到 HEAD · a=accept 保留 · Esc 关闭) ",
            render_files_lines(&app.files_list, app.files_selected),
        ),
        ChangesView::Log => (
            " 最近提交日志 (Tab=文件 · ↑↓ 滚动 · Esc 关闭) ",
            render_log_lines(&app.recent_changes),
        ),
    };

    // Clamp the requested scroll to the actually-scrollable range so that
    // `End` and overshoot-from-repeated `Down` land exactly at the bottom.
    let total = lines.len();
    let max_scroll = total.saturating_sub(inner_height);
    let scroll = app.diff_scroll.min(max_scroll) as u16;

    let para = Paragraph::new(lines).scroll((0, scroll)).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::brand()))
            .title(Span::styled(
                title,
                Style::default()
                    .fg(theme::brand())
                    .add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(para, panel);
}

/// Build styled lines for the unified-diff view.
fn render_diff_lines(diff: &str) -> Vec<Line<'static>> {
    if diff.trim().is_empty() {
        return vec![Line::from(Span::styled(
            " 工作区干净 — 无与 HEAD 的差异",
            Style::default().fg(theme::dim()),
        ))];
    }
    diff.lines().map(colorize_diff_line).collect()
}

/// Build styled lines for the per-file Files view (Edit History).
///
/// Each changed file is one row, prefixed with a marker showing its git
/// status (M=modified, A=added, D=deleted, ?=untracked, R=rename). The
/// highlighted row (`files_selected`) is rendered bold white; others gray.
/// Empty list shows a placeholder so the panel never blanks out.
fn render_files_lines(files: &[String], selected: usize) -> Vec<Line<'static>> {
    if files.is_empty() {
        return vec![Line::from(Span::styled(
            " 工作区干净 — 无与 HEAD 的差异（Tab 查看 Diff）",
            Style::default().fg(theme::dim()),
        ))];
    }
    let sel = selected.min(files.len().saturating_sub(1));
    files
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let marker = if path.ends_with('/') { "Δ" } else { "▸" };
            let base = if i == sel {
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme::sidebar_fg())
            };
            let marker_style = Style::default().fg(theme::role_assistant());
            Line::from(vec![
                Span::styled(format!("{marker} "), marker_style),
                Span::styled(path.to_string(), base),
            ])
        })
        .collect()
}

/// Colour a single unified-diff line by its leading marker.
///   `diff --git` / `index ` → magenta bold (file header)
///   `+++ `/`--- `           → yellow bold  (filename)
///   `@@ `                    → cyan         (hunk header)
///   `+`                      → green        (added)
///   `-`                      → red          (removed)
///   `Only in `/`Binary files`→ dark gray    (untracked / binary)
///   else                     → gray         (context / meta)
fn colorize_diff_line(line: &str) -> Line<'static> {
    let style = if line.starts_with("diff --git") || line.starts_with("index ") {
        Style::default()
            .fg(theme::brand())
            .add_modifier(Modifier::BOLD)
    } else if line.starts_with("+++") || line.starts_with("---") {
        Style::default()
            .fg(theme::accent())
            .add_modifier(Modifier::BOLD)
    } else if line.starts_with("@@") {
        Style::default().fg(theme::role_assistant())
    } else if line.starts_with('+') {
        Style::default().fg(theme::role_user())
    } else if line.starts_with('-') {
        Style::default().fg(theme::err_fg())
    } else if line.starts_with("Only in ") || line.starts_with("Binary files") {
        Style::default().fg(theme::dim())
    } else {
        Style::default().fg(theme::sidebar_fg())
    };
    Line::from(Span::styled(line.to_string(), style))
}

/// Build styled lines for the recent-commits log view.
fn render_log_lines(recent: &[String]) -> Vec<Line<'static>> {
    if recent.is_empty() {
        return vec![Line::from(Span::styled(
            " 暂无文件变更 — 编辑文件后在此查看",
            Style::default().fg(theme::dim()),
        ))];
    }
    recent
        .iter()
        .enumerate()
        .map(|(i, change)| {
            let color = if i % 2 == 0 {
                theme::role_assistant()
            } else {
                Color::White
            };
            Line::from(Span::styled(
                format!("  {}. {}", i + 1, change),
                Style::default().fg(color),
            ))
        })
        .collect()
}
