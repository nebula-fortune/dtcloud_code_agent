//! TUI rendering.

use crate::tui::state::{App, ChangesView, ChatEntry};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

/// A single character together with its style, used as the unit for wrapping.
type Cell = (char, Style);
/// A word for wrapping: its cells, display width, and whether it had a
/// leading space before it.
type Word = (Vec<Cell>, usize, bool);

/// Render the full TUI.
pub fn render(f: &mut Frame, app: &App) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),    // chat area
            Constraint::Length(3), // input area
            Constraint::Length(1), // status bar
        ])
        .split(f.area());

    render_chat(f, app, chunks[0]);
    render_input(f, app, chunks[1]);
    render_status(f, app, chunks[2]);

    // File picker popup overlay.
    if app.file_picker.active {
        render_file_picker(f, app);
    }

    // Changes panel overlay (toggle with Ctrl+O).
    if app.show_changes {
        render_changes_panel(f, app);
    }
}

fn render_chat(f: &mut Frame, app: &App, area: Rect) {
    // Build the transcript as styled lines, then pre-wrap each line to the
    // available width. We MUST NOT combine `skip(start)` (tail-anchoring) with
    // `Paragraph::Wrap`: Wrap splits one logical line into many display rows,
    // so a row-count-based skip underestimates visible height and content
    // overflows the area, causing the redraw pile-up seen previously. Instead
    // we wrap manually with Unicode-width awareness so logical == display rows.
    let inner_width = area.width.saturating_sub(1) as usize; // 1-col left pad

    let mut lines: Vec<Line> = Vec::new();

    // Title line.
    lines.push(Line::from(Span::styled(
        " DTCloud Code Agent — 数字孪生 AI 编程助手 ",
        Style::default()
            .fg(Color::Magenta)
            .add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    for entry in &app.entries {
        match entry {
            ChatEntry::User(msg) => {
                lines.push(Line::from(Span::styled(
                    "❯ 你",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                )));
                for l in msg.lines() {
                    let raw = Line::from(Span::styled(
                        format!("  {l}"),
                        Style::default().fg(Color::Green),
                    ));
                    lines.extend(wrap_line(&raw, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::Assistant(msg) => {
                lines.push(Line::from(Span::styled(
                    "◆ 助手",
                    Style::default()
                        .fg(Color::Cyan)
                        .add_modifier(Modifier::BOLD),
                )));
                // Markdown rendering produces logical lines; wrap each to width.
                for l in crate::tui::markdown::render(msg) {
                    lines.extend(wrap_line(&l, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::System(msg) => {
                let raw = Line::from(Span::styled(
                    format!("ℹ {msg}"),
                    Style::default().fg(Color::DarkGray),
                ));
                lines.extend(wrap_line(&raw, inner_width));
            }
        }
    }

    // Tail-anchor: now that logical == display rows, skip is exact.
    let content_height = area.height.saturating_sub(1) as usize;
    let total = lines.len();
    let start = total.saturating_sub(content_height);
    let visible: Vec<Line> = lines.into_iter().skip(start).collect();

    let chat = Paragraph::new(visible.clone());
    f.render_widget(chat, area);
}

/// Wrap a single styled `Line` into multiple lines no wider than `max_width`
/// display cells. Uses `UnicodeWidthChar` so CJK (width 2) and emoji count
/// correctly. Breaks only at span boundaries and on spaces; long unbreakable
/// tokens are hard-split as a last resort.
fn wrap_line(line: &Line, max_width: usize) -> Vec<Line<'static>> {
    use unicode_width::UnicodeWidthChar;

    if max_width == 0 {
        // Rebuild as 'static by cloning span contents into owned strings.
        return vec![cells_to_line(
            line.spans
                .iter()
                .flat_map(|s| s.content.chars().map(|c| (c, s.style)))
                .collect(),
        )];
    }
    // Flatten to (char, style) pairs.
    let mut cells: Vec<Cell> = Vec::new();
    for span in &line.spans {
        for ch in span.content.chars() {
            cells.push((ch, span.style));
        }
    }

    // First pass: split by existing whitespace into words, tracking each
    // word's char+style sequence and its display width.
    let mut words: Vec<Word> = Vec::new(); // (cells, width, starts_with_space)
    let mut cur: Vec<Cell> = Vec::new();
    let mut cur_w = 0usize;
    let mut leading_space = false;
    let mut in_space = false;
    for (ch, st) in cells {
        if ch.is_whitespace() {
            if !cur.is_empty() {
                words.push((std::mem::take(&mut cur), cur_w, leading_space));
                cur_w = 0;
                leading_space = false;
            }
            in_space = true;
        } else {
            if in_space {
                // record that the next word had a preceding space
                if words.is_empty() && cur.is_empty() {
                    leading_space = true;
                }
                in_space = false;
            }
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
            cur.push((ch, st));
            cur_w += w;
        }
    }
    if !cur.is_empty() {
        words.push((cur, cur_w, leading_space));
    }

    // Greedy line fill.
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut row: Vec<Cell> = Vec::new();
    let mut row_w = 0usize;

    for (word_cells, word_w, had_space) in words {
        // Hard-split a word that is itself wider than the line.
        if word_w > max_width {
            // flush current row first
            if !row.is_empty() {
                out.push(cells_to_line(std::mem::take(&mut row)));
                row_w = 0;
            }
            let mut seg: Vec<Cell> = Vec::new();
            let mut seg_w = 0;
            for (ch, st) in word_cells {
                let w = UnicodeWidthChar::width(ch).unwrap_or(0);
                if seg_w + w > max_width && !seg.is_empty() {
                    out.push(cells_to_line(std::mem::take(&mut seg)));
                    seg_w = 0;
                }
                seg.push((ch, st));
                seg_w += w;
            }
            if !seg.is_empty() {
                row = seg;
                row_w = seg_w;
            }
            continue;
        }

        let need = if row.is_empty() {
            0
        } else {
            if had_space {
                1
            } else {
                0
            }
        } + word_w;
        if row_w + need > max_width && !row.is_empty() {
            out.push(cells_to_line(std::mem::take(&mut row)));
            row_w = 0;
            // start fresh with the word (drop its leading space at line start)
        } else {
            if !row.is_empty() && had_space {
                row.push((' ', row.first().map(|(_, s)| *s).unwrap_or_default()));
                row_w += 1;
            }
        }
        // append word
        for (ch, st) in word_cells {
            row.push((ch, st));
        }
        row_w += word_w;
    }
    if !row.is_empty() {
        out.push(cells_to_line(row));
    }
    if out.is_empty() {
        out.push(Line::from(""));
    }
    out
}

fn cells_to_line(cells: Vec<Cell>) -> Line<'static> {
    // Coalesce consecutive cells with equal style into one Span for efficiency.
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut cur_style: Option<Style> = None;
    for (ch, st) in cells {
        if cur_style.is_some() && cur_style != Some(st) {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut buf), cur_style.unwrap()));
            }
            cur_style = Some(st);
        } else if cur_style.is_none() {
            cur_style = Some(st);
        }
        buf.push(ch);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, cur_style.unwrap_or_default()));
    }
    Line::from(spans)
}

fn render_input(f: &mut Frame, app: &App, area: Rect) {
    // Clear the area first to prevent any residue from previous renders.
    f.render_widget(Clear, area);

    let style = if app.input_focused {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(Color::DarkGray)
    };

    let mode_label = match app.mode {
        crate::tui::state::Mode::Plan => " 规划 ",
        crate::tui::state::Mode::Build => " 执行 ",
    };
    let border_color = match app.mode {
        crate::tui::state::Mode::Plan => Color::Yellow,
        crate::tui::state::Mode::Build => Color::Green,
    };
    let input = Paragraph::new(app.input.as_str())
        .style(style)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(border_color))
                .title(format!("{mode_label} (Tab=切换, Enter=发送, Ctrl+D=退出) ")),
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

/// Bottom status bar — Hermes-style.
///
/// Segments in priority order (each separated by ` │ `):
///   ⚕ model │ 🔤 Ntok │ ⏱ duration │ ⎇ branch │ 📁 cwd │ [MODE] │ hints
/// Conditional badge (highest priority, always shown if active): `⚠ YOLO`
///
/// Greedy packing by width: always show model + YOLO; add lower-priority
/// segments left-to-right only while they still fit. This auto-adapts like
/// Hermes' full/compact/minimal tiers without hard width cutoffs.
///
/// Not shown (data unavailable in this codebase): context-window percentage
/// with fill bar (CompactionConfig.context_window is 0/unwired), and session
/// cost (no pricing table). We surface raw token count and duration instead.
fn render_status(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let dim = Style::default().fg(Color::DarkGray);
    let accent = Style::default()
        .fg(Color::Cyan)
        .add_modifier(Modifier::BOLD);
    let mode_style = match app.mode {
        crate::tui::state::Mode::Plan => Style::default().fg(Color::Yellow),
        crate::tui::state::Mode::Build => Style::default().fg(Color::Green),
    };
    let warn = Style::default()
        .fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD);

    // Format dynamic segments.
    let tokens = format!("🔤 {}", fmt_tokens(app.tokens_used));
    let duration = app
        .session_start
        .map(|s| format!("⏱ {}", fmt_duration(s.elapsed())))
        .unwrap_or_default();
    let branch = if app.git_branch.is_empty() {
        String::new()
    } else {
        format!("⎇ {}", app.git_branch)
    };
    let mode_label = match app.mode {
        crate::tui::state::Mode::Plan => "[PLAN]",
        crate::tui::state::Mode::Build => "[BUILD]",
    };
    let hints = "Ctrl+O 变更 · Ctrl+V 贴图 · Tab 切模式 · Ctrl+D 退出";

    // Each candidate: (display-width if placed, span-builder). Width includes
    // the ` │ ` separator that precedes everything after the first segment.
    let sep = " │ ";
    let sep_w = UnicodeWidthStr::width(sep);

    let mut spans: Vec<Span> = Vec::new();
    let mut used = 1usize; // leading pad

    // Helper: push a segment if it fits; returns true if pushed.
    let try_push = |spans: &mut Vec<Span>,
                    used: &mut usize,
                    total_w: usize,
                    sep_first: bool,
                    content: &str,
                    style: Style|
     -> bool {
        let seg_w = UnicodeWidthStr::width(content) + if sep_first { sep_w } else { 0 };
        if *used + seg_w > total_w {
            return false;
        }
        if sep_first {
            spans.push(Span::raw(sep));
        }
        spans.push(Span::styled(content.to_string(), style));
        *used += seg_w;
        true
    };

    // Priority 1 (always): model name. Truncate to keep it on-screen.
    let model_cap = (area.width as usize).saturating_sub(8).max(8);
    let model = truncate_suffix(&app.model_name, model_cap);
    try_push(
        &mut spans,
        &mut used,
        area.width as usize,
        false,
        &model,
        accent,
    );

    // Priority 2 (conditional, very high): YOLO badge.
    if app.yolo {
        try_push(
            &mut spans,
            &mut used,
            area.width as usize,
            true,
            "⚠ YOLO",
            warn,
        );
    }

    // Lower priorities, in display order: tokens, duration, branch, cwd, mode, hints.
    // (cwd truncated last to consume whatever remains.)
    try_push(
        &mut spans,
        &mut used,
        area.width as usize,
        true,
        &tokens,
        dim,
    );
    if !duration.is_empty() {
        try_push(
            &mut spans,
            &mut used,
            area.width as usize,
            true,
            &duration,
            dim,
        );
    }
    if !branch.is_empty() {
        try_push(
            &mut spans,
            &mut used,
            area.width as usize,
            true,
            &branch,
            dim,
        );
    }
    // cwd gets the leftover budget; truncate from the left to keep the tail.
    let cwd_budget = (area.width as usize).saturating_sub(used + sep_w + 1);
    if cwd_budget >= 4 {
        let cwd = truncate_prefix(&app.cwd, cwd_budget);
        if !cwd.is_empty() {
            try_push(&mut spans, &mut used, area.width as usize, true, &cwd, dim);
        }
    }
    try_push(
        &mut spans,
        &mut used,
        area.width as usize,
        true,
        mode_label,
        mode_style,
    );
    try_push(&mut spans, &mut used, area.width as usize, true, hints, dim);

    spans.insert(0, Span::raw(" "));
    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(Color::Black));
    f.render_widget(bar, area);
}

/// Compact token-count formatting: 1234 → "1.2K", 1234567 → "1.2M".
fn fmt_tokens(n: u32) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Compact duration: 90s → "1m", 1h30m → "1h30m", <60s → "Ns".
fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}h{}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}m", s / 60)
    } else {
        format!("{}s", s)
    }
}

/// Truncate `s` to at most `max` display columns; if shorter, return as-is.
/// On overflow, keep the head and add an ellipsis "…" at the end.
fn truncate_suffix(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if max == 0 {
        return String::new();
    }
    let full_w = UnicodeWidthStr::width(s);
    if full_w <= max {
        return s.to_string();
    }
    // Reserve 1 col for the ellipsis.
    let budget = max.saturating_sub(1);
    let mut out = String::new();
    let mut w = 0usize;
    for c in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// Truncate `s` from the LEFT (keep the tail / filename), prefixing "…".
fn truncate_prefix(s: &str, max: usize) -> String {
    use unicode_width::UnicodeWidthStr;
    if max == 0 {
        return String::new();
    }
    let full_w = UnicodeWidthStr::width(s);
    if full_w <= max {
        return s.to_string();
    }
    let budget = max.saturating_sub(1);
    let chars: Vec<char> = s.chars().collect();
    let mut w = 0usize;
    let mut start = chars.len();
    for (i, c) in chars.iter().enumerate().rev() {
        let cw = unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        w += cw;
        start = i;
    }
    let mut out = String::from("…");
    out.extend(chars[start..].iter());
    out
}

/// Render a popup overlay with file picker results.
fn render_file_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    // Popup size: 60% width, 40% height, centered.
    let popup_width = (f32::from(area.width) * 0.6) as u16;
    let popup_height = (f32::from(area.height) * 0.4).min(15.0) as u16;
    let popup_x = (area.width.saturating_sub(popup_width)) / 2;
    let popup_y = (area.height.saturating_sub(popup_height)) / 2;
    let popup = Rect::new(popup_x, popup_y, popup_width.max(30), popup_height.max(5));

    f.render_widget(Clear, popup);

    let items: Vec<ListItem> = if app.file_picker.matches.is_empty() {
        if app.file_picker.query.is_empty() {
            vec![ListItem::new(Line::from(Span::styled(
                "输入搜索文件… (Esc 取消)",
                Style::default().fg(Color::DarkGray),
            )))]
        } else {
            vec![ListItem::new(Line::from(Span::styled(
                "无匹配文件",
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
                ListItem::new(Line::from(Span::styled(format!(" {path}"), style)))
            })
            .collect()
    };

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::Cyan))
            .title(format!(" @ 查找文件 (查询: {}) ", app.file_picker.query)),
    );
    f.render_widget(list, popup);
}

/// Render a popup overlay with recent file changes.
fn render_changes_panel(f: &mut Frame, app: &App) {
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
            " 变更 Diff vs HEAD (Tab=日志 · ↑↓/PgUp·PgDn/Home·End 滚动 · Esc 关闭) ",
            render_diff_lines(&app.diff_text),
        ),
        ChangesView::Log => (
            " 最近提交日志 (Tab=Diff · ↑↓ 滚动 · Esc 关闭) ",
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
            .border_style(Style::default().fg(Color::Cyan))
            .title(title),
    );
    f.render_widget(para, panel);
}

/// Build styled lines for the unified-diff view.
fn render_diff_lines(diff: &str) -> Vec<Line<'static>> {
    if diff.trim().is_empty() {
        return vec![Line::from(Span::styled(
            "工作区干净 — 无与 HEAD 的差异",
            Style::default().fg(Color::DarkGray),
        ))];
    }
    diff.lines().map(colorize_diff_line).collect()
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
            .fg(Color::Magenta)
            .add_modifier(Modifier::BOLD)
    } else if line.starts_with("+++") || line.starts_with("---") {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else if line.starts_with("@@") {
        Style::default().fg(Color::Cyan)
    } else if line.starts_with('+') {
        Style::default().fg(Color::Green)
    } else if line.starts_with('-') {
        Style::default().fg(Color::Red)
    } else if line.starts_with("Only in ") || line.starts_with("Binary files") {
        Style::default().fg(Color::DarkGray)
    } else {
        Style::default().fg(Color::Gray)
    };
    Line::from(Span::styled(line.to_string(), style))
}

/// Build styled lines for the recent-commits log view.
fn render_log_lines(recent: &[String]) -> Vec<Line<'static>> {
    if recent.is_empty() {
        return vec![Line::from(Span::styled(
            "暂无文件变更 — 编辑文件后在此查看",
            Style::default().fg(Color::DarkGray),
        ))];
    }
    recent
        .iter()
        .enumerate()
        .map(|(i, change)| {
            let color = if i % 2 == 0 {
                Color::Cyan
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
