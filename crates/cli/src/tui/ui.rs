//! TUI rendering.

use crate::tui::format::{
    fmt_duration, fmt_duration_precise, fmt_tokens, fmt_tokens_precise, truncate_suffix,
};
use crate::tui::state::{
    file_icon, file_name, visible_file_entries, App, BottomPanelTab, ChangesView, ChatEntry, Mode,
    SidebarMode, TaskStatus, Theme,
};
use crate::tui::theme;
use crate::tui::widgets;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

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
pub fn render(f: &mut Frame, app: &App) {
    let area = f.area();

    let sidebar_w = if app.sidebar_mode.renders_sidebar() {
        30
    } else {
        0
    };

    // ── 主纵向分割: 标题(1) + 主体(min) + 输入(4) + 底部面板(可选) + 状态(1) ──
    let mut constraints = vec![
        Constraint::Length(1), // title bar
        Constraint::Min(3),    // body (chat ± sidebar)
        Constraint::Length(4), // input area (taller for multi-line)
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

fn render_chat(f: &mut Frame, app: &App, area: Rect) {
    // Build the transcript as styled lines, then pre-wrap each line to the
    // available width. We MUST NOT combine `skip(start)` (tail-anchoring) with
    // `Paragraph::Wrap`: Wrap splits one logical line into many display rows,
    // so a row-count-based skip underestimates visible height and content
    // overflows the area, causing the redraw pile-up seen previously. Instead
    // we wrap manually with Unicode-width awareness so logical == display rows.
    let inner_width = area.width.saturating_sub(1) as usize; // 1-col left pad

    let mut lines: Vec<Line> = Vec::new();

    for entry in &app.entries {
        match entry {
            ChatEntry::User { content, ts } => {
                lines.push(message_header("你", ts, theme::role_user(), inner_width));
                for l in content.lines() {
                    let raw = Line::from(Span::styled(
                        format!("  {l}"),
                        Style::default().fg(theme::role_user()),
                    ));
                    lines.extend(wrap_line(&raw, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::Assistant { content, ts } => {
                lines.push(message_header(
                    "DTCloud 编程智能体小助手",
                    ts,
                    theme::role_assistant(),
                    inner_width,
                ));
                // Markdown rendering produces logical lines; wrap each to width.
                for l in crate::tui::markdown::render(content) {
                    lines.extend(wrap_line(&l, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::System(msg) => {
                let raw = Line::from(vec![
                    Span::styled("▌ ", Style::default().fg(theme::sys_accent())),
                    Span::styled(msg, Style::default().fg(Color::DarkGray)),
                ]);
                lines.extend(wrap_line(&raw, inner_width));
                lines.push(Line::from(""));
            }
            ChatEntry::TaskEvent {
                task_id,
                status,
                message,
                ts,
            } => {
                lines.push(render_task_event(
                    task_id,
                    *status,
                    message,
                    ts,
                    inner_width,
                ));
                lines.push(Line::from(""));
            }
            ChatEntry::Thinking { start_time } => {
                lines.push(render_thinking_line(start_time, app));
                lines.push(Line::from(""));
            }
            ChatEntry::Summary {
                rounds,
                tools,
                duration,
                tokens,
                cached_pct,
            } => {
                lines.push(render_summary_line(
                    *rounds,
                    *tools,
                    *duration,
                    *tokens,
                    *cached_pct,
                    inner_width,
                ));
                lines.push(Line::from(""));
            }
        }
    }

    // Tail-anchor with a user-controlled scroll offset: `chat_scroll = 0`
    // shows the most recent lines (the tail); increasing it pulls older
    // content into view. Clamped to the scrollable range so overshoot lands
    // exactly at the top.
    let content_height = area.height as usize;
    let total = lines.len();
    let max_scroll = total.saturating_sub(content_height);
    let effective = app.chat_scroll.min(max_scroll);
    let start = max_scroll.saturating_sub(effective);
    let visible: Vec<Line> = lines.into_iter().skip(start).collect();

    let chat = Paragraph::new(visible);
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
                spans.push(Span::styled(
                    std::mem::take(&mut buf),
                    cur_style.unwrap_or_default(),
                ));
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

/// Bottom status bar — Hermes-style.
///
/// Segments in priority order (each separated by ` │ `):
///   ⚕ model │ 🔤 Ntok │ ⏱ duration │ ⎇ branch │ 📁 cwd │ `[MODE]` │ hints
/// Conditional badge (highest priority, always shown if active): `⚠ YOLO`
///
/// Greedy packing by width: always show model + YOLO; add lower-priority
/// segments left-to-right only while they still fit. This auto-adapts like
/// Hermes' full/compact/minimal tiers without hard width cutoffs.
///
/// Not shown (data unavailable in this codebase): context-window percentage
/// with fill bar (CompactionConfig.context_window is 0/unwired), and session
/// cost (no pricing table). We surface raw token count and duration instead.
/// 顶部标题栏 (1行): 品牌 · 项目名 · 主题图标 · 模式徽章 · YOLO警告 · 右对齐模型名。
fn render_title_bar(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let brand = " DTCloud ";
    let brand_w = UnicodeWidthStr::width(brand);

    // 项目名
    let project = if app.project_name.is_empty() {
        ""
    } else {
        &app.project_name
    };
    let project_display = if project.is_empty() {
        String::new()
    } else {
        format!("[{}] ", project)
    };
    let project_w = UnicodeWidthStr::width(project_display.as_str());

    // 主题图标
    let theme_icon = app.theme.icon();
    let theme_w = UnicodeWidthStr::width(theme_icon);

    // 模式徽章 (带背景色块，视觉醒目)
    let (mode_text, mode_bg, mode_fg) = match app.mode {
        crate::tui::state::Mode::Plan => (" PLAN ", Color::Yellow, Color::Black),
        crate::tui::state::Mode::Build => (" BUILD ", Color::Green, Color::Black),
    };
    let mode_w = UnicodeWidthStr::width(mode_text);

    // YOLO 警告徽章 (仅 yolo 模式显示)
    let yolo_text = " ⚠YOLO ";
    let yolo_w = if app.yolo {
        UnicodeWidthStr::width(yolo_text)
    } else {
        0
    };

    // 右侧模型名 (截断保留尾部)
    let left_used = 4
        + brand_w
        + 1
        + project_w
        + 1
        + theme_w
        + 1
        + mode_w
        + if app.yolo { 1 + yolo_w } else { 0 };
    let model_cap = (area.width as usize).saturating_sub(left_used + 3).max(8);
    let model = truncate_suffix(&app.model_name, model_cap);
    let model_w = UnicodeWidthStr::width(model.as_str());

    let mut spans: Vec<Span> = Vec::new();

    // ── 侧边栏切换指示符 (列 0-3,鼠标点击触发 Ctrl+B 同效) ──
    // 视觉反馈当前模式:Full=亮品牌色 + [≡],收起/隐藏使用弱化符号。
    let (sidebar_glyph, sidebar_color) = match app.sidebar_mode {
        SidebarMode::Full => ("[≡] ", theme::brand()),
        SidebarMode::Compact => ("[-] ", theme::dim()),
        SidebarMode::Hidden => ("[ ] ", theme::dim()),
    };
    spans.push(Span::styled(
        sidebar_glyph,
        Style::default()
            .fg(sidebar_color)
            .add_modifier(Modifier::BOLD),
    ));

    // 品牌
    spans.push(Span::styled(
        brand,
        Style::default()
            .fg(theme::brand())
            .add_modifier(Modifier::BOLD),
    ));

    // 项目名
    if !project_display.is_empty() {
        spans.push(Span::styled(
            &project_display,
            Style::default()
                .fg(theme::sys_accent())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 主题图标 (可点击切换)
    spans.push(Span::styled(
        format!(" {} ", theme_icon),
        Style::default().fg(theme::accent()),
    ));

    // 模式徽章
    spans.push(Span::styled(
        mode_text,
        Style::default()
            .fg(mode_fg)
            .bg(mode_bg)
            .add_modifier(Modifier::BOLD),
    ));

    // YOLO 警告
    if app.yolo {
        spans.push(Span::styled(
            yolo_text,
            Style::default()
                .fg(Color::Black)
                .bg(theme::err_fg())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 右侧填充 + 模型名
    let fill = (area.width as usize).saturating_sub(left_used + model_w + 1);
    spans.push(Span::styled(" ".repeat(fill), Style::default()));
    spans.push(Span::styled(
        model,
        Style::default().fg(theme::role_assistant()),
    ));
    spans.push(Span::raw(" "));

    let bg = if app.theme == Theme::Light {
        Color::White
    } else {
        Color::Black
    };
    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(bg));
    f.render_widget(bar, area);
}

/// 左侧资源管理器。状态信息统一放在标题栏和底部状态栏，左侧只负责文件导航。
fn render_sidebar(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();
    let content_width = (area.width as usize).saturating_sub(2);

    let search_query = &app.file_search_query;
    let search_display = if search_query.is_empty() {
        " / 搜索文件".to_string()
    } else {
        format!(" / {search_query}")
    };
    let search_style = if app.file_explorer_focused {
        Style::default()
            .fg(Color::White)
            .bg(theme::surface2())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::dim())
    };
    lines.push(Line::from(Span::styled(
        truncate_suffix(&search_display, content_width),
        search_style,
    )));
    lines.push(Line::from(Span::styled(
        "─".repeat(content_width),
        Style::default().fg(theme::dim()),
    )));

    let entries = visible_file_entries(&app.all_files, &app.expanded_dirs, search_query);
    let footer_rows = if app.task_tree.is_empty() { 2 } else { 3 };
    // Block 标题会占用首个内容行，因此除搜索和分隔线外还需额外预留一行。
    let file_rows = (area.height as usize).saturating_sub(3 + footer_rows);

    if app.file_explorer_loading {
        let dots = ".".repeat((app.animation_frame as usize % 4) + 1);
        lines.push(Line::from(Span::styled(
            format!(" 加载中{dots}"),
            Style::default().fg(theme::accent()),
        )));
    } else if app.all_files.is_empty() {
        lines.push(Line::from(Span::styled(
            " 项目目录为空",
            Style::default().fg(theme::dim()),
        )));
    } else if entries.is_empty() {
        lines.push(Line::from(Span::styled(
            " 没有匹配的文件",
            Style::default().fg(theme::dim()),
        )));
    } else {
        let selected = app
            .file_explorer_selected
            .min(entries.len().saturating_sub(1));
        let start = selected.saturating_add(1).saturating_sub(file_rows);
        let end = (start + file_rows).min(entries.len());

        for (index, (depth, _, path, is_dir, is_expanded)) in
            entries.iter().enumerate().take(end).skip(start)
        {
            let selected_row = index == selected && app.file_explorer_focused;
            let indent = "  ".repeat(*depth);
            let marker = if *is_dir {
                if *is_expanded {
                    "▾"
                } else {
                    "▸"
                }
            } else {
                " "
            };
            let icon = if *is_dir { "□" } else { file_icon(path) };
            let row = format!(" {indent}{marker} {icon} {}", file_name(path));
            let style = if selected_row {
                Style::default()
                    .fg(Color::White)
                    .bg(theme::surface2())
                    .add_modifier(Modifier::BOLD)
            } else if *is_dir {
                Style::default().fg(theme::accent())
            } else {
                Style::default().fg(theme::sidebar_fg())
            };
            lines.push(Line::from(Span::styled(
                truncate_suffix(&row, content_width),
                style,
            )));
        }
    }

    while lines.len() < (area.height as usize).saturating_sub(1 + footer_rows) {
        lines.push(Line::from(""));
    }

    if !app.task_tree.is_empty() {
        let running = app
            .task_tree
            .values()
            .filter(|task| task.status == TaskStatus::Running)
            .count();
        lines.push(Line::from(Span::styled(
            format!(" 任务  {} 进行中 · {} 总计", running, app.task_tree.len()),
            Style::default().fg(theme::role_assistant()),
        )));
    }

    let footer_style = Style::default().fg(theme::dim());
    let footer = if app.file_explorer_focused {
        [" ↑↓ 选择 · Enter 添加", " Esc 返回"]
    } else {
        [" ⇧^E 聚焦 · 点击文件", " ^B 隐藏"]
    };
    lines.extend(
        footer
            .into_iter()
            .map(|text| Line::from(Span::styled(text, footer_style))),
    );

    let title = format!(" 资源管理器  {} ", entries.len());
    let sidebar = Paragraph::new(lines).block(
        Block::default()
            .title(Span::styled(
                title,
                Style::default()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(theme::dim())),
    );
    f.render_widget(sidebar, area);
}

/// 底部状态条 (1行): 状态指示 · tokens · 耗时 · 分支 · 模式 · 快捷键提示。
///
/// 从左到右: 状态指示灯 + Git分支 + tokens + 耗时 + 模式 + 右对齐快捷键
fn render_bottom_bar(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let sep = Style::default().fg(theme::dim());
    let pipe = Span::styled(" │ ", sep);

    let mut left: Vec<Span> = Vec::new();
    left.push(Span::raw(" "));

    // 状态指示器
    let (status_color, status_dot) = app.status_state.color();
    left.push(Span::styled(
        format!(" {} ", status_dot),
        Style::default()
            .fg(status_color)
            .add_modifier(Modifier::BOLD),
    ));

    // 模式
    let (mode_label, mode_color) = match app.mode {
        Mode::Plan => ("PLAN", theme::warn_fg()),
        Mode::Build => ("BUILD", theme::role_user()),
    };
    left.push(Span::styled(
        mode_label,
        Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
    ));

    // Git 分支
    if !app.git_branch.is_empty() {
        left.push(pipe.clone());
        left.push(Span::styled(
            format!("⎇ {}", app.git_branch),
            Style::default().fg(theme::sys_accent()),
        ));
    }

    // ── 快捷键栏 (VS Code 风格) ──
    let shortcuts = [
        ("Tab", "Mode"),
        ("^B", "Explorer"),
        ("^J", "Panel"),
        ("^O", "Changes"),
        ("^H", "Help"),
        ("^T", "Theme"),
        ("^V", "Paste"),
    ];
    let dim_hint = Style::default().fg(theme::dim());
    let key_style = Style::default()
        .fg(theme::dim())
        .add_modifier(Modifier::BOLD);

    left.push(pipe.clone());
    for (i, (key, label)) in shortcuts.iter().enumerate() {
        if i > 0 {
            left.push(Span::styled(" ", dim_hint));
        }
        left.push(Span::styled(*key, key_style));
        left.push(Span::styled(format!(" {label}"), dim_hint));
    }

    // 右侧: tokens + 耗时
    let mut right_parts: Vec<String> = Vec::new();
    right_parts.push(format!("tokens {}", fmt_tokens(app.tokens_used)));
    if let Some(start) = app.session_start {
        right_parts.push(fmt_duration(start.elapsed()));
    }
    let right_text = right_parts.join(" · ");
    let right_w = UnicodeWidthStr::width(right_text.as_str()) + 2;
    let left_w: usize = left
        .iter()
        .map(|s| UnicodeWidthStr::width(&*s.content))
        .sum();
    let fill = (area.width as usize).saturating_sub(left_w + right_w);

    left.push(Span::styled(" ".repeat(fill), dim_hint));
    left.push(Span::styled(format!(" {right_text} "), dim_hint));

    let bg = if app.theme == Theme::Light {
        Color::White
    } else {
        Color::Black
    };
    let bar = Paragraph::new(Line::from(left)).style(Style::default().bg(bg));
    f.render_widget(bar, area);
}

/// 底部面板 (8行): 多标签面板，支持 Terminal / Problems / Output / Debug 标签。
fn render_bottom_panel(f: &mut Frame, app: &App, area: Rect) {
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

/// Message header: bold role glyph + name, a dim timestamp, then a thin
/// fill-rule of `─` extending to the right margin. Example at width 60:
///   ❯ 你  22:39 ───────────────────────────────────────────
/// The glyph color tracks the role (green=user, cyan=assistant).
fn message_header(name: &str, ts: &str, color: Color, width: usize) -> Line<'static> {
    let glyph = if color == theme::role_user() {
        "▸"
    } else {
        "◆"
    };
    let label = format!(" {glyph} {name} ");
    let label_w = UnicodeWidthStr::width(label.as_str());
    let ts_w = UnicodeWidthStr::width(ts);
    // 右对齐时间戳: 标签 ──── 时间戳
    let fill = width.saturating_sub(label_w + ts_w + 2);
    Line::from(vec![
        Span::styled(
            label,
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled("─".repeat(fill), Style::default().fg(theme::dim())),
        Span::styled(format!(" {ts} "), Style::default().fg(theme::dim())),
    ])
}

/// Thinking indicator: 活动 tool 名 + elapsed,用户实时知道 agent 当前阶段。
/// - 有 active_tool:"🔧 {name} 0:05"(青色,聚焦当前任务)
/// - 无 active_tool:"🤔 思考中... 0:05"(黄色,纯推理阶段)
fn render_thinking_line(start_time: &std::time::Instant, app: &App) -> Line<'static> {
    let elapsed = start_time.elapsed();
    let time_str = if elapsed.as_secs() < 60 {
        format!("0:{:02}", elapsed.as_secs())
    } else {
        format!("{}:{:02}", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
    };
    let (label, label_color) = match &app.active_tool {
        Some((name, tool_started)) => {
            let t = tool_started.elapsed();
            let tool_str = if t.as_secs() < 60 {
                format!("0:{:02}", t.as_secs())
            } else {
                format!("{}:{:02}", t.as_secs() / 60, t.as_secs() % 60)
            };
            (format!("🔧 {name} {tool_str}"), Color::Cyan)
        }
        None => (format!("🤔 思考中... {time_str}"), Color::Yellow),
    };

    Line::from(Span::styled(label, Style::default().fg(label_color)))
}

/// Task chain event line: `[task abc-123] ⏳ running — install postgresql`
/// Color-coded by status: running=Cyan, done=Green, blocked=Yellow, error=Red.
fn render_task_event(
    task_id: &str,
    status: TaskStatus,
    message: &str,
    _ts: &str,
    _width: usize,
) -> Line<'static> {
    let status_color = match status {
        TaskStatus::Running => Color::Cyan,
        TaskStatus::Done => Color::Green,
        TaskStatus::Blocked => Color::Yellow,
        TaskStatus::Error => Color::Red,
    };
    Line::from(vec![
        Span::styled("▌ [task ", Style::default().fg(Color::DarkGray)),
        Span::styled(task_id.to_string(), Style::default().fg(Color::Gray)),
        Span::styled("] ", Style::default().fg(Color::DarkGray)),
        Span::styled(message.to_string(), Style::default().fg(status_color)),
    ])
}

/// Centered dashed rule with the summary text in the middle:
///   ─── ✓ Done · 9 轮 · 22 工具 · 5m56s · 27.55K tokens · 86% cached ───
fn render_summary_line(
    rounds: u32,
    tools: u32,
    duration: std::time::Duration,
    tokens: u32,
    cached_pct: u8,
    width: usize,
) -> Line<'static> {
    let body = format!(
        " ✓ 完成 · {} 轮 · {} 工具 · {} · {} tokens · {}% cached ",
        rounds,
        tools,
        fmt_duration_precise(duration),
        fmt_tokens_precise(tokens),
        cached_pct,
    );
    let body_w = UnicodeWidthStr::width(body.as_str());
    let avail = width.saturating_sub(body_w);
    let left = avail / 2;
    let right = avail.saturating_sub(left);
    let rule_style = Style::default().fg(theme::dim());
    Line::from(vec![
        Span::styled("─".repeat(left), rule_style),
        Span::styled(body, Style::default().fg(theme::role_user())),
        Span::styled("─".repeat(right), rule_style),
    ])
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

#[cfg(test)]
mod sidebar_render_tests {
    use super::{render, App, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn sidebar_uses_resource_focused_layout_without_duplicate_status_blocks() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = vec!["src/main.rs".to_string(), "README.md".to_string()];

        let screen = render_text(120, 32, &app);
        let compact = screen.replace(' ', "");

        assert!(compact.contains("资源管理器"), "{screen}");
        assert!(screen.contains("README.md"), "{screen}");
        assert!(!compact.contains("会话状态"), "{screen}");
        assert!(!compact.contains("工作目录"), "{screen}");
        assert!(!compact.contains("快捷键"), "{screen}");
    }

    #[test]
    fn sidebar_footer_remains_visible_at_minimum_wide_terminal_size() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = (0..40).map(|i| format!("file-{i:02}.rs")).collect();

        let screen = render_text(100, 24, &app);

        assert!(screen.contains("⇧^E 聚"), "{screen}");
        assert!(screen.contains("^B 隐"), "{screen}");
    }
}
