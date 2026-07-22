//! TUI rendering.

use crate::tui::state::{
    file_icon, App, BottomPanelTab, ChangesView, ChatEntry, TaskNode, TaskStatus, Theme,
};
use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap},
    Frame,
};
use unicode_width::UnicodeWidthStr;

// ── 语义配色体系 ──
// 统一全 UI 的颜色语义，避免之前青色(Cyan)被滥用的问题。
// 品牌/标题 = 紫, 用户 = 绿, 助手 = 青, 警告 = 黄, 错误 = 红,
// 系统/边框 = 暗灰, 强调文字 = 黄。
const BRAND: Color = Color::Magenta;
const ROLE_USER: Color = Color::Green;
const ROLE_ASSISTANT: Color = Color::Cyan;
const WARN_FG: Color = Color::Yellow;
const ERR_FG: Color = Color::Red;
const DIM: Color = Color::DarkGray;
const ACCENT: Color = Color::Yellow;
const SIDEBAR_FG: Color = Color::Gray;
const SYS_ACCENT: Color = Color::Blue;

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
/// 左侧边栏在窄终端(<100列)或隐藏时自动隐藏，回退到纯竖向布局。
pub fn render(f: &mut Frame, app: &App) {
    let area = f.area();
    let narrow = area.width < 100 || !app.sidebar_visible;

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

    if narrow {
        // 窄屏: 仅聊天，无侧边栏
        render_chat(f, app, outer[1]);
    } else {
        // 宽屏: 左侧边栏(24列) + 聊天
        let body = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(24), Constraint::Min(3)])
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
        render_file_picker(f, app);
    }
    if app.show_changes {
        render_changes_panel(f, app);
    }
    if app.skill_picker.active {
        render_skill_picker(f, app);
    }
    if app.help_panel.active {
        render_help_panel(f, app);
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
                lines.push(message_header("你", ts, ROLE_USER, inner_width));
                for l in content.lines() {
                    let raw = Line::from(Span::styled(
                        format!("  {l}"),
                        Style::default().fg(ROLE_USER),
                    ));
                    lines.extend(wrap_line(&raw, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::Assistant { content, ts } => {
                lines.push(message_header("助手", ts, ROLE_ASSISTANT, inner_width));
                // Markdown rendering produces logical lines; wrap each to width.
                for l in crate::tui::markdown::render(content) {
                    lines.extend(wrap_line(&l, inner_width));
                }
                lines.push(Line::from(""));
            }
            ChatEntry::System(msg) => {
                let raw = Line::from(vec![
                    Span::styled("▌ ", Style::default().fg(SYS_ACCENT)),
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
        crate::tui::state::Mode::Plan => (" 规划模式 ", WARN_FG),
        crate::tui::state::Mode::Build => (" 执行模式 ", ROLE_USER),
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
    let left_used =
        brand_w + 1 + project_w + 1 + theme_w + 1 + mode_w + if app.yolo { 1 + yolo_w } else { 0 };
    let model_cap = (area.width as usize).saturating_sub(left_used + 3).max(8);
    let model = truncate_suffix(&app.model_name, model_cap);
    let model_w = UnicodeWidthStr::width(model.as_str());

    let mut spans: Vec<Span> = Vec::new();

    // 品牌
    spans.push(Span::styled(
        brand,
        Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
    ));

    // 项目名
    if !project_display.is_empty() {
        spans.push(Span::styled(
            &project_display,
            Style::default().fg(SYS_ACCENT).add_modifier(Modifier::BOLD),
        ));
    }

    // 主题图标 (可点击切换)
    spans.push(Span::styled(
        format!(" {} ", theme_icon),
        Style::default().fg(ACCENT),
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
                .bg(ERR_FG)
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 右侧填充 + 模型名
    let fill = (area.width as usize).saturating_sub(left_used + model_w + 1);
    spans.push(Span::styled(" ".repeat(fill), Style::default()));
    spans.push(Span::styled(model, Style::default().fg(ROLE_ASSISTANT)));
    spans.push(Span::raw(" "));

    let bg = if app.theme == Theme::Light {
        Color::White
    } else {
        Color::Black
    };
    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(bg));
    f.render_widget(bar, area);
}

/// 左侧边栏 (24列): 文件浏览器 + 状态卡片 + 任务链 + 快捷键。
/// 宽屏(≥100列)且sidebar_visible时显示，否则自动隐藏。
fn render_sidebar(f: &mut Frame, app: &App, area: Rect) {
    let label_style = Style::default().fg(DIM);
    let value_style = Style::default().fg(SIDEBAR_FG);
    let mut lines: Vec<Line> = Vec::new();

    // ── 文件浏览器 ──
    lines.push(Line::from(Span::styled(
        " 文件浏览器 ",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    // 搜索框
    let search_query = &app.file_search_query;
    let search_display = if search_query.is_empty() {
        " 搜索文件...".to_string()
    } else {
        format!(" 🔍 {}", search_query)
    };
    let search_style = if app.file_explorer_focused {
        Style::default().fg(Color::White).bg(Color::DarkGray)
    } else {
        Style::default().fg(DIM)
    };
    lines.push(Line::from(Span::styled(
        truncate_suffix(&search_display, area.width as usize - 2),
        search_style,
    )));
    lines.push(Line::from(""));

    // 加载状态
    if app.file_explorer_loading {
        let dots = ".".repeat((app.animation_frame as usize % 4) + 1);
        lines.push(Line::from(Span::styled(
            format!(" 加载中{} ", dots),
            Style::default().fg(ACCENT),
        )));
        lines.push(Line::from(""));
    } else if app.all_files.is_empty() {
        // 空状态引导
        lines.push(Line::from(Span::styled(
            " 📂 项目目录为空",
            Style::default().fg(DIM),
        )));
        lines.push(Line::from(Span::styled(
            " 打开项目以查看文件",
            Style::default().fg(DIM),
        )));
        lines.push(Line::from(""));
        // "打开项目" 按钮样式
        lines.push(Line::from(Span::styled(
            " [ 打开项目 ]  ",
            Style::default()
                .fg(Color::Black)
                .bg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));
    } else {
        // 过滤后的文件列表
        let filtered: Vec<&String> = if search_query.is_empty() {
            app.all_files.iter().collect()
        } else {
            let q = search_query.to_lowercase();
            app.all_files
                .iter()
                .filter(|f| f.to_lowercase().contains(&q))
                .collect()
        };

        let max_files = (area.height as usize).saturating_sub(12).min(20);
        let show_files = filtered.len().min(max_files);

        if filtered.is_empty() {
            lines.push(Line::from(Span::styled(
                " 无匹配文件",
                Style::default().fg(DIM),
            )));
        } else {
            // 显示目录树结构
            for (i, path) in filtered.iter().enumerate().take(show_files) {
                let icon = file_icon(path);
                let is_selected = i == app.file_explorer_selected && app.file_explorer_focused;
                let file_style = if is_selected {
                    Style::default().fg(Color::White).bg(Color::DarkGray)
                } else {
                    Style::default().fg(SIDEBAR_FG)
                };
                let fname = std::path::Path::new(path)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                lines.push(Line::from(vec![
                    Span::styled(icon.to_string(), Style::default()),
                    Span::styled(format!(" {}", fname), file_style),
                ]));
            }
            if filtered.len() > max_files {
                lines.push(Line::from(Span::styled(
                    format!(" ... 还有 {} 个文件", filtered.len() - max_files),
                    Style::default().fg(DIM),
                )));
            }
        }
        lines.push(Line::from(""));
    }

    // ── 会话状态 ──
    lines.push(Line::from(Span::styled(
        " 会话状态 ",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    lines.push(Line::from(""));

    // 模式
    let mode_val = match app.mode {
        crate::tui::state::Mode::Plan => "规划 (只读)",
        crate::tui::state::Mode::Build => "执行 (读写)",
    };
    let mode_color = match app.mode {
        crate::tui::state::Mode::Plan => WARN_FG,
        crate::tui::state::Mode::Build => ROLE_USER,
    };
    lines.push(Line::from(vec![
        Span::styled(" 模式   ", label_style),
        Span::styled(mode_val, Style::default().fg(mode_color)),
    ]));

    // 模型 (换行显示，避免截断)
    lines.push(Line::from(Span::styled(" 模型   ", label_style)));
    let model_display = if app.model_name.is_empty() {
        "(未设置)"
    } else {
        &app.model_name
    };
    for ml in wrap_simple(model_display, (area.width as usize).saturating_sub(2)) {
        lines.push(Line::from(Span::styled(
            format!("   {ml}"),
            Style::default().fg(ROLE_ASSISTANT),
        )));
    }

    // 分支
    let branch_val = if app.git_branch.is_empty() {
        "(无)"
    } else {
        &app.git_branch
    };
    lines.push(Line::from(vec![
        Span::styled(" 分支   ", label_style),
        Span::styled(format!("⎇ {branch_val}"), value_style),
    ]));

    // tokens
    lines.push(Line::from(vec![
        Span::styled(" tokens ", label_style),
        Span::styled(fmt_tokens(app.tokens_used), value_style),
    ]));

    // 耗时
    if let Some(start) = app.session_start {
        lines.push(Line::from(vec![
            Span::styled(" 耗时   ", label_style),
            Span::styled(fmt_duration(start.elapsed()), value_style),
        ]));
    }

    lines.push(Line::from(""));

    // ── 工作目录 ──
    lines.push(Line::from(Span::styled(
        " 工作目录 ",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    let cwd_disp = if app.cwd.is_empty() {
        "(未知)".to_string()
    } else {
        app.cwd.clone()
    };
    for cl in wrap_simple(&cwd_disp, (area.width as usize).saturating_sub(2)) {
        lines.push(Line::from(Span::styled(
            format!(" {cl}"),
            Style::default().fg(DIM),
        )));
    }

    lines.push(Line::from(""));

    // ── 任务链（多级树形）──
    if !app.task_tree.is_empty() {
        lines.push(Line::from(Span::styled(
            " 任务链 ",
            Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
        )));
        lines.push(Line::from(""));

        // 找出所有根任务（没有 parent_id 的）
        let roots: Vec<&String> = app
            .task_tree
            .iter()
            .filter(|(_, node)| node.parent_id.is_none())
            .map(|(id, _)| id)
            .collect();

        if roots.is_empty() {
            // 没有根任务，说明数据不完整，退化为扁平显示
            for (task_id, node) in &app.task_tree {
                render_task_node(&mut lines, node, task_id, "", "├─ ", true, &app.task_tree);
            }
        } else {
            let total_roots = roots.len();
            for (i, root_id) in roots.iter().enumerate() {
                let is_last = i + 1 >= total_roots;
                let connector = if is_last { "└─ " } else { "├─ " };
                if let Some(node) = app.task_tree.get(root_id.as_str()) {
                    render_task_node(
                        &mut lines,
                        node,
                        root_id,
                        "",
                        connector,
                        is_last,
                        &app.task_tree,
                    );
                }
            }
        }
        lines.push(Line::from(""));
    }

    // ── 快捷键速查 ──
    lines.push(Line::from(Span::styled(
        " 快捷键 ",
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )));
    let hints = [
        ("Tab", "切换模式"),
        ("@键", "插入文件"),
        ("^K", "技能选择"),
        ("^H", "帮助面板"),
        ("^O", "变更视图"),
        ("^B", "侧边栏"),
        ("^J", "底部面板"),
        ("^C", "中断执行"),
        ("Esc", "退出"),
    ];
    for (key, desc) in hints {
        lines.push(Line::from(vec![
            Span::styled(format!(" {:<4} ", key), Style::default().fg(WARN_FG)),
            Span::styled(desc, Style::default().fg(DIM)),
        ]));
    }

    let sidebar = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(DIM)),
    );
    f.render_widget(sidebar, area);
}

/// 底部状态条 (1行): 状态指示 · tokens · 耗时 · 分支 · 模式 · 快捷键提示。
///
/// 从左到右: 状态指示灯 + Git分支 + tokens + 耗时 + 模式 + 右对齐快捷键
fn render_bottom_bar(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let sep = Style::default().fg(DIM);
    let pipe = Span::styled(" │ ", sep);

    let mut left: Vec<Span> = Vec::new();
    left.push(Span::raw(" "));

    // 状态指示器 (彩色圆点)
    let (status_color, status_dot) = app.status_state.color();
    left.push(Span::styled(
        format!(" {} ", status_dot),
        Style::default()
            .fg(status_color)
            .add_modifier(Modifier::BOLD),
    ));

    // 模式 (点击可切换)
    let mode_label = match app.mode {
        crate::tui::state::Mode::Plan => "PLAN",
        crate::tui::state::Mode::Build => "BUILD",
    };
    let mode_color = match app.mode {
        crate::tui::state::Mode::Plan => WARN_FG,
        crate::tui::state::Mode::Build => ROLE_USER,
    };
    left.push(Span::styled(
        mode_label,
        Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
    ));

    // Git 分支 (点击可打开 Git 面板)
    if !app.git_branch.is_empty() {
        left.push(pipe.clone());
        left.push(Span::styled(
            format!("⎇ {}", app.git_branch),
            Style::default().fg(SYS_ACCENT),
        ));
    }

    // tokens
    left.push(pipe.clone());
    left.push(Span::styled(
        format!("tokens {}", fmt_tokens(app.tokens_used)),
        Style::default().fg(DIM),
    ));

    // 耗时
    if let Some(start) = app.session_start {
        left.push(pipe.clone());
        left.push(Span::styled(
            fmt_duration(start.elapsed()),
            Style::default().fg(DIM),
        ));
    }

    // 右侧: 模型名 + 快捷键提示
    let model_text = if app.model_name.is_empty() {
        ""
    } else {
        &app.model_name
    };
    let right_text = format!(" {}  ·  Tab 模式  ^B 侧栏  ^J 面板  ^H 帮助", model_text);
    let right_w = UnicodeWidthStr::width(right_text.as_str());
    let left_w: usize = left
        .iter()
        .map(|s| UnicodeWidthStr::width(&*s.content))
        .sum();
    let fill = (area.width as usize).saturating_sub(left_w + right_w + 1);

    left.push(Span::styled(" ".repeat(fill), Style::default().fg(DIM)));
    left.push(Span::styled(right_text, Style::default().fg(DIM)));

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
                    .bg(ROLE_ASSISTANT)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(DIM)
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
        Style::default().fg(ERR_FG).add_modifier(Modifier::BOLD),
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
                    Style::default().fg(DIM),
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
                    Style::default().fg(DIM),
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
                    Style::default().fg(DIM),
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
                    Style::default().fg(SIDEBAR_FG),
                )),
                Line::from(Span::styled(
                    format!(" 模型: {}", app.model_name),
                    Style::default().fg(SIDEBAR_FG),
                )),
                Line::from(Span::styled(
                    format!(" Tokens: {}", app.tokens_used),
                    Style::default().fg(SIDEBAR_FG),
                )),
                Line::from(Span::styled(
                    format!(" 分支: {}", app.git_branch),
                    Style::default().fg(SIDEBAR_FG),
                )),
                Line::from(Span::styled(
                    format!(" 主题: {:?}", app.theme),
                    Style::default().fg(SIDEBAR_FG),
                )),
                Line::from(Span::styled(
                    format!(" 文件数: {}", app.all_files.len()),
                    Style::default().fg(SIDEBAR_FG),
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
    let glyph = if color == ROLE_USER { "▸" } else { "◆" };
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
        Span::styled("─".repeat(fill), Style::default().fg(DIM)),
        Span::styled(format!(" {ts} "), Style::default().fg(DIM)),
    ])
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

/// Precise duration for the summary line: 356s → "5m56s", 90s → "1m30s",
/// 45s → "45s". Always shows seconds, shows minutes only when ≥ 60s.
fn fmt_duration_precise(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 60 {
        format!("{}m{}s", s / 60, s % 60)
    } else {
        format!("{}s", s)
    }
}

/// Token count with 2 decimals for the summary line: 27550 → "27.55K".
fn fmt_tokens_precise(n: u32) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.2}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Thinking indicator: "🤔 思考中... 0:05" with elapsed time.
fn render_thinking_line(start_time: &std::time::Instant, _app: &App) -> Line<'static> {
    let elapsed = start_time.elapsed();
    let time_str = if elapsed.as_secs() < 60 {
        format!("0:{:02}", elapsed.as_secs())
    } else {
        format!("{}:{:02}", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
    };
    Line::from(vec![
        Span::styled("🤔 思考中...", Style::default().fg(Color::Yellow)),
        Span::styled(time_str, Style::default().fg(Color::Yellow)),
    ])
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

/// Recursively render a task node and its children with proper tree connectors.
///
/// `prefix` is the accumulated connector prefix for this node's children (e.g. "│   " or "    ").
/// `connector` is the connector for this node itself (e.g. "├─ " or "└─ ").
/// `is_last` is true if this node is the last child of its parent (affects prefix).
fn render_task_node(
    lines: &mut Vec<Line>,
    node: &TaskNode,
    task_id: &str,
    prefix: &str,
    connector: &str,
    is_last: bool,
    all_tasks: &std::collections::HashMap<String, TaskNode>,
) {
    let elapsed = if let Some(start) = node.start_time {
        let elapsed = start.elapsed();
        if elapsed.as_secs() < 60 {
            format!("({:02}:{:02})", 0, elapsed.as_secs())
        } else {
            format!(
                "({:02}:{:02})",
                elapsed.as_secs() / 60,
                elapsed.as_secs() % 60
            )
        }
    } else {
        "?".to_string()
    };
    let status_color = match node.status {
        TaskStatus::Running => Color::Cyan,
        TaskStatus::Done => Color::Green,
        TaskStatus::Blocked => Color::Yellow,
        TaskStatus::Error => Color::Red,
    };

    // Build the connector prefix for children
    let child_prefix = if is_last {
        format!("{}    ", prefix)
    } else {
        format!("{}│   ", prefix)
    };

    // Render this node
    lines.push(Line::from(vec![
        Span::styled(format!("{}{}", prefix, connector), Style::default().fg(DIM)),
        Span::styled(task_id[..8].to_string(), Style::default().fg(Color::Gray)),
        Span::styled(format!(" {}", elapsed), Style::default().fg(DIM)),
    ]));
    lines.push(Line::from(Span::styled(
        format!("{}  {}", prefix, node.description),
        Style::default().fg(status_color),
    )));

    // Find and render children
    let children: Vec<_> = all_tasks
        .iter()
        .filter(|(_, child)| child.parent_id.as_ref().is_some_and(|p| p == task_id))
        .collect();

    let total_children = children.len();
    for (i, &(child_id, child_node)) in children.iter().enumerate() {
        let is_child_last = i + 1 >= total_children;
        let child_connector = if is_child_last { "└─ " } else { "├─ " };
        render_task_node(
            lines,
            child_node,
            child_id,
            &child_prefix,
            child_connector,
            is_child_last,
            all_tasks,
        );
    }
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
    let rule_style = Style::default().fg(DIM);
    Line::from(vec![
        Span::styled("─".repeat(left), rule_style),
        Span::styled(body, Style::default().fg(ROLE_USER)),
        Span::styled("─".repeat(right), rule_style),
    ])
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
                " 输入搜索文件… (Esc 取消)",
                Style::default().fg(DIM),
            )))]
        } else {
            vec![ListItem::new(Line::from(Span::styled(
                " 无匹配文件",
                Style::default().fg(ERR_FG),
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
                        .bg(ROLE_ASSISTANT)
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
            .border_style(Style::default().fg(BRAND))
            .title(Span::styled(
                format!(" @ 文件查找 · {} ", app.file_picker.query),
                Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
            )),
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
            .border_style(Style::default().fg(BRAND))
            .title(Span::styled(
                title,
                Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
            )),
    );
    f.render_widget(para, panel);
}

/// Build styled lines for the unified-diff view.
fn render_diff_lines(diff: &str) -> Vec<Line<'static>> {
    if diff.trim().is_empty() {
        return vec![Line::from(Span::styled(
            " 工作区干净 — 无与 HEAD 的差异",
            Style::default().fg(DIM),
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
            Style::default().fg(DIM),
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
                Style::default().fg(SIDEBAR_FG)
            };
            let marker_style = Style::default().fg(ROLE_ASSISTANT);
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
        Style::default().fg(BRAND).add_modifier(Modifier::BOLD)
    } else if line.starts_with("+++") || line.starts_with("---") {
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
    } else if line.starts_with("@@") {
        Style::default().fg(ROLE_ASSISTANT)
    } else if line.starts_with('+') {
        Style::default().fg(ROLE_USER)
    } else if line.starts_with('-') {
        Style::default().fg(ERR_FG)
    } else if line.starts_with("Only in ") || line.starts_with("Binary files") {
        Style::default().fg(DIM)
    } else {
        Style::default().fg(SIDEBAR_FG)
    };
    Line::from(Span::styled(line.to_string(), style))
}

/// Build styled lines for the recent-commits log view.
fn render_log_lines(recent: &[String]) -> Vec<Line<'static>> {
    if recent.is_empty() {
        return vec![Line::from(Span::styled(
            " 暂无文件变更 — 编辑文件后在此查看",
            Style::default().fg(DIM),
        ))];
    }
    recent
        .iter()
        .enumerate()
        .map(|(i, change)| {
            let color = if i % 2 == 0 {
                ROLE_ASSISTANT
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

/// 简单的按宽度折行（用于侧边栏的长文本，如模型名/cwd）。
/// 不处理样式，只返回字符串切片。
fn wrap_simple(s: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![s.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    for line in s.lines() {
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for ch in line.chars() {
            let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
            if cur_w + w > max_width && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur_w = 0;
            }
            cur.push(ch);
            cur_w += w;
        }
        if !cur.is_empty() || out.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// Render the skill picker overlay (Ctrl+K).
fn render_skill_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    // Popup: centered, 50% width, max 60% height.
    let popup_w = (area.width as usize).clamp(40, 80) as u16;
    let popup_h = (area.height as usize).clamp(8, 24) as u16;
    let x = (area.width.saturating_sub(popup_w)) / 2;
    let y = (area.height.saturating_sub(popup_h)) / 3; // slightly above center
    let popup = Rect::new(x, y, popup_w, popup_h);

    // Clear the area behind the popup.
    f.render_widget(Clear, popup);

    let skills = &app.skill_picker.skills;
    let selected = app.skill_picker.selected;

    // Build list items.
    let items: Vec<ListItem> = if skills.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (未加载可调用技能)",
            Style::default().fg(DIM),
        )))]
    } else {
        skills
            .iter()
            .enumerate()
            .map(|(i, skill)| {
                let prefix = if i == selected { "▸ " } else { "  " };
                let name = &skill.name;
                let desc = if skill.description.is_empty() {
                    ""
                } else {
                    &skill.description
                };
                let hint = skill.argument_hint.as_deref().unwrap_or("");
                let style = if i == selected {
                    Style::default().fg(Color::Black).bg(ROLE_ASSISTANT)
                } else {
                    Style::default().fg(Color::White)
                };
                let name_style = if i == selected {
                    style
                } else {
                    Style::default().fg(ROLE_ASSISTANT)
                };
                let hint_part = if hint.is_empty() {
                    String::new()
                } else {
                    format!(" [{hint}]")
                };
                let desc_part = if desc.is_empty() {
                    String::new()
                } else {
                    format!("  {}", desc.chars().take(40).collect::<String>())
                };
                ListItem::new(Line::from(vec![
                    Span::styled(prefix, style),
                    Span::styled(name.to_string(), name_style),
                    Span::styled(hint_part, Style::default().fg(ACCENT)),
                    Span::styled(desc_part, Style::default().fg(DIM)),
                ]))
            })
            .collect()
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(Span::styled(
                    " 技能选择 (↑↓ 选择 · Enter 调用 · Esc/q 关闭) ",
                    Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
                ))
                .title_alignment(ratatui::layout::Alignment::Center)
                .border_style(Style::default().fg(BRAND)),
        )
        .highlight_style(
            Style::default()
                .bg(ROLE_ASSISTANT)
                .add_modifier(Modifier::BOLD),
        );

    f.render_widget(list, popup);
}

/// Render the help panel overlay (Ctrl+H).
fn render_help_panel(f: &mut Frame, app: &App) {
    let area = f.area();
    let popup_w = (area.width as usize).clamp(50, 100) as u16;
    let popup_h = (area.height as usize).clamp(12, 30) as u16;
    let x = (area.width.saturating_sub(popup_w)) / 2;
    let y = (area.height.saturating_sub(popup_h)) / 3;
    let popup = Rect::new(x, y, popup_w, popup_h);

    f.render_widget(Clear, popup);

    let help_lines = vec![
        ("/mode [build|plan]", "切换沙箱/审批模式"),
        ("/agent [名称]", "切换内置代理身份"),
        ("/effort [low|med|high]", "设置推理强度"),
        ("/model [名称]", "切换模型"),
        ("/skill [名称] [参数]", "调用技能 (^K: 选择器)"),
        ("/plan [任务] / exit", "进入/退出规划模式"),
        ("/bg [任务] / list / drop N", "后台会话管理"),
        ("/distill [焦点]", "自动提炼工作流为技能"),
        ("/undo", "Git reset — 回滚上一个工具轮次"),
        ("/discard [路径]", "单文件回滚到 HEAD"),
        ("/diff /changes /log", "Git diff / 变更 / 日志"),
        ("/compact", "手动触发上下文压缩"),
        ("/image <路径>", "读取图片 (base64 + 元数据)"),
        ("/plugin install|list|remove", "插件管理"),
        ("/webui / stop", "启动/停止 Web UI"),
        ("/sessions", "列出所有会话"),
        ("/resume <id>", "恢复之前的会话"),
        ("/clear", "清空聊天记录"),
        ("/help", "显示本面板 (^H)"),
        ("!<命令>", "执行本地 shell 命令"),
        ("^K", "打开技能选择器"),
        ("^O", "打开变更面板 (Diff/文件/日志)"),
        ("^C", "中断当前代理执行"),
        ("↑↓ / PgUp/PgDn", "滚动聊天或导航列表"),
    ];

    let scroll = app
        .help_panel
        .scroll
        .min(help_lines.len().saturating_sub(popup_h as usize - 3));

    let items: Vec<ListItem> = help_lines
        .iter()
        .skip(scroll)
        .take(popup_h as usize - 3)
        .map(|(cmd, desc)| {
            ListItem::new(Line::from(vec![
                Span::styled(format!(" {:<26}", cmd), Style::default().fg(ROLE_ASSISTANT)),
                Span::styled(*desc, Style::default().fg(Color::White)),
            ]))
        })
        .collect();

    let list = ratatui::widgets::List::new(items).block(
        ratatui::widgets::Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(
                " 帮助 (^H) — ↑↓ 滚动 · Esc/q 关闭 ",
                Style::default().fg(BRAND).add_modifier(Modifier::BOLD),
            ))
            .title_alignment(Alignment::Center)
            .border_style(Style::default().fg(BRAND)),
    );

    f.render_widget(list, popup);
}
