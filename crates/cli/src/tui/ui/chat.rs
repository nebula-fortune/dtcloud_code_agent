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
    /// 与转录平行的按索引缓存，按视图分槽（0 = 主 / 1 = 旁路）：流式期间
    /// 唯一变化的 entry 是 Thinking（永不缓存），其余历史 entry 每帧命中
    /// 缓存。双槽避免主/旁路视图交替时缓存互相踩踏（指纹不同会导致整段
    /// 重渲，正确性不受影响，只是浪费）。
    static CHAT_RENDER_CACHE: RefCell<[Vec<Option<CachedEntryLines>>; 2]> =
        const { RefCell::new([const { Vec::new() }, const { Vec::new() }]) };
}

/// 视图 → 缓存槽下标。
fn cache_slot(app: &App) -> usize {
    usize::from(app.side_view)
}

/// 按当前视图借缓存槽。
fn view_cache<R>(app: &App, f: impl FnOnce(&mut Vec<Option<CachedEntryLines>>) -> R) -> R {
    let slot = cache_slot(app);
    CHAT_RENDER_CACHE.with(|cache| f(&mut cache.borrow_mut()[slot]))
}

/// 缓存指纹专用哈希器：fxhash 风格的字块乘异或，比标准库 SipHash 快数倍。
/// 只服务于渲染缓存的命中判断——碰撞（概率约 2^-64）最坏结果是少刷新一次
/// 画面，不承担哈希表抗攻击职责，因此不需要 SipHash 的密码学强度。
struct FingerprintHasher(u64);

impl FingerprintHasher {
    const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

    fn new() -> Self {
        Self(Self::SEED)
    }
}

impl Hasher for FingerprintHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in chunks.by_ref() {
            let mut word = [0u8; 8];
            word.copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word)).wrapping_mul(Self::SEED);
        }
        for &byte in chunks.remainder() {
            self.0 = (self.0.rotate_left(5) ^ u64::from(byte)).wrapping_mul(Self::SEED);
        }
    }
}

/// 决定渲染输出的 entry 字段的廉价指纹（内容哈希），用于缓存命中判断。
fn entry_fingerprint(entry: &ChatEntry) -> u64 {
    let mut h = FingerprintHasher::new();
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

pub(super) fn render_chat(f: &mut Frame, app: &mut App, area: Rect) {
    // Build the transcript as styled lines, then pre-wrap each line to the
    // available width. We MUST NOT combine `skip(start)` (tail-anchoring) with
    // `Paragraph::Wrap`: Wrap splits one logical line into many display rows,
    // so a row-count-based skip underestimates visible height and content
    // overflows the area, causing the redraw pile-up seen previously. Instead
    // we wrap manually with Unicode-width awareness so logical == display rows.
    let inner_width = area.width.saturating_sub(1) as usize; // 1-col left pad

    let dark = theme::is_dark();
    let entries_len = app.visible_entries().len();
    view_cache(app, |cache| {
        // entries 被 clear()/retain() 收缩时同步截断缓存。
        cache.truncate(entries_len);
    });

    // Pass 1: 只取每条 entry 的行数（命中缓存时零克隆），据此算出 tail-anchored
    // 可见窗口。历史上限不再取决于会话长度。顺带缓存非 Thinking 条目的指纹，
    // 供 pass 2 复用，避免可见条目（往往是最长的那条）每帧被完整哈希两次。
    // 借用收在块内：pass 1 与 pass 2 之间要写 chat_scroll。
    let (fingerprints, heights) = {
        let entries = app.visible_entries();
        let mut fingerprints: Vec<u64> = Vec::with_capacity(entries.len());
        let mut heights: Vec<usize> = Vec::with_capacity(entries.len());
        for (i, entry) in entries.iter().enumerate() {
            let fingerprint = if matches!(entry, ChatEntry::Thinking { .. }) {
                0
            } else {
                entry_fingerprint(entry)
            };
            fingerprints.push(fingerprint);
            heights.push(view_cache(app, |cache| {
                let ctx = RenderCtx {
                    active_tool: app.active_tool.as_ref(),
                    width: inner_width,
                    dark,
                };
                with_cached_entry(cache, i, entry, fingerprint, &ctx, |lines| lines.len())
            }));
        }
        (fingerprints, heights)
    };
    let total: usize = heights.iter().sum();

    let content_height = area.height as usize;
    let max_scroll = total.saturating_sub(content_height);
    // 用户上翻后，流式新增行不能让视口继续向下漂移：新行数与最大偏移
    // 同步增长，`max_scroll - chat_scroll`（窗口起点）保持不变。
    if app.chat_scroll > 0 && max_scroll > app.chat_scroll_limit {
        app.chat_scroll = app
            .chat_scroll
            .saturating_add(max_scroll - app.chat_scroll_limit);
    }
    app.chat_scroll = app.chat_scroll.min(max_scroll);
    app.chat_scroll_limit = max_scroll;
    let (start, end) = visible_window(total, content_height, app.chat_scroll);

    // Pass 2: 只物化与窗口相交的 entry 片段。此前每帧克隆整段历史的所有行，
    // 长会话下即使渲染缓存命中也要付出 O(总行数) 的深拷贝。
    let entries = app.visible_entries();
    let mut visible: Vec<Line> = Vec::with_capacity(end.saturating_sub(start));
    let mut entry_start = 0usize;
    view_cache(app, |cache| {
        for (i, entry) in entries.iter().enumerate() {
            let entry_end = entry_start + heights[i];
            if entry_end > start && entry_start < end {
                let ctx = RenderCtx {
                    active_tool: app.active_tool.as_ref(),
                    width: inner_width,
                    dark,
                };
                visible.extend(with_cached_entry(
                    cache,
                    i,
                    entry,
                    fingerprints[i],
                    &ctx,
                    |lines| {
                        // Thinking 含活动时钟，两次调用之间文本长度可能变化，
                        // 因此切片上界按实际行数收缩，避免越界。
                        let lo = start.saturating_sub(entry_start).min(lines.len());
                        let hi = end.saturating_sub(entry_start).min(lines.len());
                        if lo < hi {
                            lines[lo..hi].to_vec()
                        } else {
                            Vec::new()
                        }
                    },
                ));
            }
            entry_start = entry_end;
            if entry_start >= end {
                break;
            }
        }
    });

    let chat = Paragraph::new(visible);
    f.render_widget(chat, area);
}

/// Tail-anchored 可见窗口 `[start, end)`：`scroll = 0` 锚定最新行，增大后向
/// 上翻；越界钳制到顶端。抽成纯函数以便锁定边界语义。
fn visible_window(total: usize, content_height: usize, scroll: usize) -> (usize, usize) {
    let max_scroll = total.saturating_sub(content_height);
    let effective = scroll.min(max_scroll);
    let start = max_scroll.saturating_sub(effective);
    (start, (start + content_height).min(total))
}

/// 取第 `i` 条 entry 的渲染结果：命中缓存（宽度/主题/内容指纹一致）直接交给
/// `f` 使用，未命中走 `render_entry` 全量渲染并写回缓存。`Thinking` 含实时
/// 时钟，永不缓存，每帧重渲。`fingerprint` 由调用方（pass 1）预先算好传入。
/// 渲染环境快照：with_cached_entry 的共享参数打包（参数个数压回限内）。
struct RenderCtx<'a> {
    active_tool: Option<&'a (String, std::time::Instant)>,
    width: usize,
    dark: bool,
}

fn with_cached_entry<T>(
    cache: &mut Vec<Option<CachedEntryLines>>,
    index: usize,
    entry: &ChatEntry,
    fingerprint: u64,
    ctx: &RenderCtx<'_>,
    f: impl FnOnce(&[Line<'static>]) -> T,
) -> T {
    if matches!(entry, ChatEntry::Thinking { .. }) {
        let lines = render_entry(entry, ctx.active_tool, ctx.width);
        return f(&lines);
    }
    if cache.len() <= index {
        cache.resize_with(index + 1, || None);
    }
    let needs_render = match &cache[index] {
        Some(c) => c.width != ctx.width || c.dark != ctx.dark || c.fingerprint != fingerprint,
        None => true,
    };
    if needs_render {
        let lines = render_entry(entry, ctx.active_tool, ctx.width);
        cache[index] = Some(CachedEntryLines {
            width: ctx.width,
            dark: ctx.dark,
            fingerprint,
            lines,
        });
    }
    match cache[index].as_ref() {
        Some(c) => f(&c.lines),
        // 刚写入，不可达；退化渲染空切片而不是 panic。
        None => f(&[]),
    }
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
                "DTCode 小助手",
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
            // 系统消息沿用 REPL 直印的约定：用 SGR 转义做强调、用 '\n' 分行。
            // 转义码必须先解析成样式——它们在终端里不占宽度，当普通字符逐格
            // 排版会让其后的文字凭空多出空隙（2026-11-28 伪终端实测）。
            for (i, text) in msg.split('\n').enumerate() {
                // 首行带 ▌ 标记；续行缩进两格，挂在同一条消息下。
                let prefix = if i == 0 { "▌ " } else { "  " };
                let mut spans = vec![Span::styled(
                    prefix,
                    Style::default().fg(theme::sys_accent()),
                )];
                spans.extend(crate::tui::format::ansi_to_spans(
                    text,
                    Style::default().fg(Color::DarkGray),
                ));
                lines.extend(wrap_line(&Line::from(spans), inner_width));
            }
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
    let mut words: Vec<Word> = Vec::new(); // (cells, width, preceded_by_space)
    let mut cur: Vec<Cell> = Vec::new();
    let mut cur_w = 0usize;
    let mut had_space = false;
    let mut in_space = false;
    let mut at_text_start = true;
    for (ch, st) in cells {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if ch.is_whitespace() {
            if at_text_start {
                // 文本开头的缩进属于第一个词，原样保留：用户消息的两格缩进、
                // 系统消息续行的缩进、Markdown 的行首缩进都靠它。折行产生的
                // 下一行不在此列——那里丢掉的是被挤下去的词间空格。
                cur.push((ch, st));
                cur_w += w;
                continue;
            }
            if !cur.is_empty() {
                words.push((std::mem::take(&mut cur), cur_w, had_space));
                cur_w = 0;
            }
            in_space = true;
        } else {
            at_text_start = false;
            if in_space {
                // 词与词之间必须保留一个空格。只要前面已经有词，这里就是
                // 词间分隔。此前这个标记只在第一个词上才会置位，后续词与词
                // 之间的空格全被吞掉（"hello world" 渲染成 "helloworld"）。
                had_space = !words.is_empty();
                in_space = false;
            }
            cur.push((ch, st));
            cur_w += w;
        }
    }
    if !cur.is_empty() {
        words.push((cur, cur_w, had_space));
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
        } else if had_space {
            1
        } else {
            0
        } + word_w;
        if row_w + need > max_width && !row.is_empty() {
            out.push(cells_to_line(std::mem::take(&mut row)));
            row_w = 0;
            // start fresh with the word (drop its leading space at line start)
        } else if !row.is_empty() && had_space {
            row.push((' ', row.first().map(|(_, s)| *s).unwrap_or_default()));
            row_w += 1;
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

#[cfg(test)]
mod tests {
    use super::{entry_fingerprint, visible_window, wrap_line};
    use crate::tui::state::ChatEntry;
    use ratatui::text::Line;

    #[test]
    fn fingerprint_is_stable_and_tracks_content_fields() {
        let base = ChatEntry::User {
            content: "alpha".to_string(),
            ts: "1".to_string(),
        };
        let same = ChatEntry::User {
            content: "alpha".to_string(),
            ts: "1".to_string(),
        };
        let other_content = ChatEntry::User {
            content: "beta".to_string(),
            ts: "1".to_string(),
        };
        let other_ts = ChatEntry::User {
            content: "alpha".to_string(),
            ts: "2".to_string(),
        };
        assert_eq!(entry_fingerprint(&base), entry_fingerprint(&same));
        assert_ne!(entry_fingerprint(&base), entry_fingerprint(&other_content));
        assert_ne!(entry_fingerprint(&base), entry_fingerprint(&other_ts));
    }

    #[test]
    fn fingerprint_distinguishes_long_tail_edits() {
        // 4KB 内容仅在末尾不同：字块哈希必须覆盖全书，不能只看前缀。
        let prefix = "x".repeat(4096);
        let a = ChatEntry::Assistant {
            content: format!("{prefix}-a"),
            ts: String::new(),
        };
        let b = ChatEntry::Assistant {
            content: format!("{prefix}-b"),
            ts: String::new(),
        };
        assert_ne!(entry_fingerprint(&a), entry_fingerprint(&b));
    }

    #[test]
    fn window_anchors_to_tail_and_clamps_to_top() {
        // 内容超过一屏：scroll=0 取最后 height 行。
        assert_eq!(visible_window(100, 40, 0), (60, 100));
        // 上翻 10 行。
        assert_eq!(visible_window(100, 40, 10), (50, 90));
        // 越界钳制到顶端。
        assert_eq!(visible_window(100, 40, 999), (0, 40));
    }

    #[test]
    fn window_returns_whole_content_when_shorter_than_viewport() {
        assert_eq!(visible_window(10, 40, 0), (0, 10));
        assert_eq!(visible_window(10, 40, 5), (0, 10));
        assert_eq!(visible_window(0, 40, 0), (0, 0));
    }

    fn texts_of(lines: &[Line<'static>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect()
    }

    /// 词间必须保留一个空格。此前「前面有空格」的标记只在第一个词上置位，
    /// 后续词与词之间的空格全被吞掉（"hello world" → "helloworld"），
    /// 2026-11-28 在伪终端里跑真实 TUI 才暴露。
    #[test]
    fn wrap_line_keeps_one_space_between_words() {
        let line = Line::from("/autopilot status  with   mixed   spacing");
        assert_eq!(
            texts_of(&wrap_line(&line, 80)),
            vec!["/autopilot status with mixed spacing".to_string()]
        );
    }

    #[test]
    fn wrap_line_keeps_leading_indent_of_the_text() {
        // 文本开头的缩进原样保留（用户消息的两格缩进、系统消息续行）。
        let line = Line::from("   indented text");
        assert_eq!(
            texts_of(&wrap_line(&line, 80)),
            vec!["   indented text".to_string()]
        );
        // 折行产生的下一行不带缩进：被挤下去的是词间空格，不是行首缩进。
        let line = Line::from("  one two three");
        assert_eq!(
            texts_of(&wrap_line(&line, 9)),
            vec!["  one two".to_string(), "three".to_string()]
        );
    }

    #[test]
    fn wrap_line_breaks_between_words_and_counts_cjk_as_two_cells() {
        // 「自动驾驶:」= 9 格，「关闭（本轮链」= 10 格；限宽 12 放不下「 关闭」。
        // 折行后的下一行不带回被挤掉的那个空格。
        let line = Line::from("自动驾驶: 关闭（本轮链 0/10 轮）");
        assert_eq!(
            texts_of(&wrap_line(&line, 12)),
            ["自动驾驶:", "关闭（本轮链", "0/10 轮）"]
                .map(|s| s.to_string())
                .to_vec()
        );
    }
}
