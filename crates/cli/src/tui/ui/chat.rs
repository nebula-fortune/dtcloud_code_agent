//! 聊天区渲染：对话历史、换行、消息头与思考/任务/摘要行。

use super::{Cell, Word};
use crate::tui::format::{fmt_duration_precise, fmt_tokens_precise};
use crate::tui::state::{App, ChatEntry, TaskStatus};
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
    Frame,
};
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use unicode_width::UnicodeWidthStr;

/// 缓存的单条 entry 渲染结果：只有内容（fingerprint）、宽度或主题
/// 变化时才重渲，避免流式期间每帧对全量历史重跑 Markdown 解析 +
/// syntect 高亮。
#[derive(Clone)]
struct CachedEntryLines {
    width: usize,
    dark: bool,
    fingerprint: u64,
    lines: Vec<Line<'static>>,
}

thread_local! {
    /// 与 `app.entries` 平行的按索引缓存。流式期间唯一变化的 entry 是
    /// Thinking（永不缓存），其余历史 entry 每帧命中缓存。
    static CHAT_RENDER_CACHE: RefCell<Vec<Option<CachedEntryLines>>> = const { RefCell::new(Vec::new()) };
}

/// 决定渲染输出的 entry 字段的廉价指纹（内容哈希），用于缓存命中判断。
fn entry_fingerprint(entry: &ChatEntry) -> u64 {
    let mut h = DefaultHasher::new();
    std::mem::discriminant(entry).hash(&mut h);
    match entry {
        ChatEntry::User { content, ts } | ChatEntry::Assistant { content, ts } => {
            content.hash(&mut h);
            ts.hash(&mut h);
        }
        ChatEntry::System(msg) => msg.hash(&mut h),
        ChatEntry::TaskEvent {
            task_id,
            status,
            message,
            ts,
        } => {
            task_id.hash(&mut h);
            (*status as u8).hash(&mut h);
            message.hash(&mut h);
            ts.hash(&mut h);
        }
        ChatEntry::Thinking { .. } => {}
        ChatEntry::Summary {
            rounds,
            tools,
            duration,
            tokens,
            cached_pct,
            files_changed,
            commands,
        } => {
            rounds.hash(&mut h);
            tools.hash(&mut h);
            duration.hash(&mut h);
            tokens.hash(&mut h);
            cached_pct.hash(&mut h);
            files_changed.hash(&mut h);
            for command in commands {
                command.command.hash(&mut h);
                command.success.hash(&mut h);
                command.is_test.hash(&mut h);
            }
        }
    }
    h.finish()
}

pub(super) fn render_chat(f: &mut Frame, app: &App, area: Rect) {
    // Build the transcript as styled lines, then pre-wrap each line to the
    // available width. We MUST NOT combine `skip(start)` (tail-anchoring) with
    // `Paragraph::Wrap`: Wrap splits one logical line into many display rows,
    // so a row-count-based skip underestimates visible height and content
    // overflows the area, causing the redraw pile-up seen previously. Instead
    // we wrap manually with Unicode-width awareness so logical == display rows.
    let inner_width = area.width.saturating_sub(1) as usize; // 1-col left pad

    let mut lines: Vec<Line> = Vec::new();

    let dark = theme::is_dark();
    CHAT_RENDER_CACHE.with(|cache| {
        // entries 被 clear()/retain() 收缩时同步截断缓存。
        cache.borrow_mut().truncate(app.entries.len());
    });
    for (i, entry) in app.entries.iter().enumerate() {
        lines.extend(cached_entry_lines(
            i,
            entry,
            app.active_tool.as_ref(),
            inner_width,
            dark,
        ));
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

/// 取第 `i` 条 entry 的渲染结果：命中缓存（宽度/主题/内容指纹一致）直接
/// 克隆，未命中走 `render_entry` 全量渲染并写回缓存。`Thinking` 含实时
/// 时钟，永不缓存，每帧重渲。
fn cached_entry_lines(
    index: usize,
    entry: &ChatEntry,
    active_tool: Option<&(String, std::time::Instant)>,
    width: usize,
    dark: bool,
) -> Vec<Line<'static>> {
    if matches!(entry, ChatEntry::Thinking { .. }) {
        return render_entry(entry, active_tool, width);
    }
    let fingerprint = entry_fingerprint(entry);
    CHAT_RENDER_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() <= index {
            cache.resize_with(index + 1, || None);
        }
        if let Some(c) = &cache[index] {
            if c.width == width && c.dark == dark && c.fingerprint == fingerprint {
                return c.lines.clone();
            }
        }
        let lines = render_entry(entry, active_tool, width);
        cache[index] = Some(CachedEntryLines {
            width,
            dark,
            fingerprint,
            lines: lines.clone(),
        });
        lines
    })
}

/// Render one chat entry to wrapped display lines (message header, content,
/// trailing blank separator). Pure w.r.t. the entry, theme, and width —
/// except `Thinking`, which embeds a live elapsed clock.
fn render_entry(
    entry: &ChatEntry,
    active_tool: Option<&(String, std::time::Instant)>,
    inner_width: usize,
) -> Vec<Line<'static>> {
    let mut lines: Vec<Line> = Vec::new();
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
            lines.push(render_thinking_line(start_time, active_tool));
            lines.push(Line::from(""));
        }
        ChatEntry::Summary {
            rounds,
            tools,
            duration,
            tokens,
            cached_pct,
            files_changed,
            commands,
        } => {
            lines.push(render_summary_line(
                *rounds,
                *tools,
                *duration,
                *tokens,
                *cached_pct,
                inner_width,
            ));
            if !files_changed.is_empty() {
                let file_line = Line::from(vec![
                    Span::styled("  文件  ", Style::default().fg(theme::dim())),
                    Span::styled(files_changed.join(", "), Style::default().fg(Color::Gray)),
                ]);
                lines.extend(wrap_line(&file_line, inner_width));
            }
            for command in commands.iter().take(6) {
                let marker = if command.success { "✓" } else { "✗" };
                let kind = if command.is_test { "TEST" } else { "$" };
                let color = if command.success {
                    Color::Green
                } else {
                    Color::Red
                };
                let command_line = Line::from(vec![
                    Span::styled(format!("  {marker} {kind} "), Style::default().fg(color)),
                    Span::styled(command.command.clone(), Style::default().fg(Color::Gray)),
                ]);
                lines.extend(wrap_line(&command_line, inner_width));
            }
            lines.push(Line::from(""));
        }
    }
    lines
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
fn render_thinking_line(
    start_time: &std::time::Instant,
    active_tool: Option<&(String, std::time::Instant)>,
) -> Line<'static> {
    let elapsed = start_time.elapsed();
    let time_str = if elapsed.as_secs() < 60 {
        format!("0:{:02}", elapsed.as_secs())
    } else {
        format!("{}:{:02}", elapsed.as_secs() / 60, elapsed.as_secs() % 60)
    };
    let (label, label_color) = match active_tool {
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
