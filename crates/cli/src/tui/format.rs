//! TUI formatting helpers.
//!
//! Pure functions with no rendering / state dependencies, extracted from the
//! monolithic `ui.rs` so they're easy to unit-test and reuse across the main
//! render path and the overlay panels. All formatting is column-aware via
//! `unicode_width` so CJK glyphs and emoji count correctly.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Span;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Compact token-count formatting: 1234 → "1.2K", 1234567 → "1.2M".
/// Used in the bottom status bar where horizontal space is at a premium.
pub fn fmt_tokens(n: u32) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Compact duration: 90s → "1m", 1h30m → "1h30m", <60s → "Ns".
pub fn fmt_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}h{}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}m", s / 60)
    } else {
        format!("{s}s")
    }
}

/// Precise duration for the summary line: 356s → "5m56s", 90s → "1m30s",
/// 45s → "45s". Always shows seconds, shows minutes only when ≥ 60s.
pub fn fmt_duration_precise(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 60 {
        format!("{}m{}s", s / 60, s % 60)
    } else {
        format!("{s}s")
    }
}

/// Token count with 2 decimals for the summary line: 27550 → "27.55K".
pub fn fmt_tokens_precise(n: u32) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.2}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Truncate `s` to at most `max` display columns; if shorter, return as-is.
/// On overflow, keep the head and add an ellipsis "…" at the end. CJK-safe
/// via `unicode_width` so a half-width budget doesn't cut a wide character.
pub fn truncate_suffix(s: &str, max: usize) -> String {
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
        let cw = UnicodeWidthChar::width(c).unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(c);
        w += cw;
    }
    out.push('…');
    out
}

/// 聊天消息实际用到的 SGR 前景色：30–37 为标准色，90–97 为亮色。
const SGR_STANDARD: [Color; 8] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::White,
];
const SGR_BRIGHT: [Color; 8] = [
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

fn sgr_style(base: Style, bold: bool, dim: bool, fg: Option<Color>) -> Style {
    let mut style = base;
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    if dim {
        style = style.add_modifier(Modifier::DIM);
    }
    if let Some(fg) = fg {
        style = style.fg(fg);
    }
    style
}

fn apply_sgr(params: &str, bold: &mut bool, dim: &mut bool, fg: &mut Option<Color>) {
    for param in params.split(';') {
        // 空参数等价于 0（`\x1b[m` = 重置）。
        let code: u8 = match param.trim() {
            "" => 0,
            p if p.bytes().all(|b| b.is_ascii_digit()) => match p.parse() {
                Ok(v) => v,
                // 超出 u8 的参数（如真彩色的 38;5;N）不认识，跳过。
                Err(_) => continue,
            },
            _ => continue,
        };
        match code {
            0 => {
                *bold = false;
                *dim = false;
                *fg = None;
            }
            1 => *bold = true,
            2 => *dim = true,
            22 => {
                *bold = false;
                *dim = false;
            }
            30..=37 => *fg = Some(SGR_STANDARD[usize::from(code - 30)]),
            39 => *fg = None,
            90..=97 => *fg = Some(SGR_BRIGHT[usize::from(code - 90)]),
            _ => {}
        }
    }
}

/// 把带 SGR 转义的文本解析成带样式的片段。
///
/// TUI 的系统消息沿用 REPL 直印的约定，用 `\x1b[1m`、`\x1b[31m` 这类序列
/// 做强调。聊天区不能把它们当普通字符排版：转义码在终端里不占宽度，逐格
/// 排版会让其后的文字凭空多出空隙。只认 SGR 里实际用到的子集——重置、
/// 加粗、变暗、前景色（标准色与亮色）；其它 CSI / OSC 序列整体丢弃。样式
/// 以 `base` 为基准：`\x1b[0m` 回到 `base`，而不是终端默认。
pub fn ansi_to_spans(text: &str, base: Style) -> Vec<Span<'static>> {
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut bold = false;
    let mut dim = false;
    let mut fg: Option<Color> = None;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\x1b' {
            buf.push(ch);
            continue;
        }
        // 先结算转义序列之前积累的文本。
        if !buf.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut buf),
                sgr_style(base, bold, dim, fg),
            ));
        }
        match chars.next() {
            Some('[') => {
                // CSI：参数字节之后是一个终结字节（0x40–0x7E）。
                let mut params = String::new();
                let terminator = loop {
                    match chars.next() {
                        Some(c) if !('\u{40}'..='\u{7e}').contains(&c) => params.push(c),
                        other => break other,
                    }
                };
                if terminator == Some('m') {
                    apply_sgr(&params, &mut bold, &mut dim, &mut fg);
                }
                // 其它 CSI（光标移动、清屏等）不属于聊天文本，整体丢弃。
            }
            Some(']') => {
                // OSC：丢弃到 BEL 或 ESC \。
                while let Some(c) = chars.next() {
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\x1b' {
                        if chars.peek() == Some(&'\\') {
                            chars.next();
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, sgr_style(base, bold, dim, fg)));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn fmt_tokens_picks_unit() {
        assert_eq!(fmt_tokens(0), "0");
        assert_eq!(fmt_tokens(999), "999");
        assert_eq!(fmt_tokens(1_234), "1.2K");
        assert_eq!(fmt_tokens(12_345), "12.3K");
        assert_eq!(fmt_tokens(1_234_567), "1.2M");
    }

    #[test]
    fn fmt_tokens_precise_uses_two_decimals() {
        assert_eq!(fmt_tokens_precise(0), "0");
        assert_eq!(fmt_tokens_precise(27_550), "27.55K");
        assert_eq!(fmt_tokens_precise(1_234_567), "1.23M");
    }

    #[test]
    fn fmt_duration_branches_by_seconds() {
        assert_eq!(fmt_duration(Duration::from_secs(0)), "0s");
        assert_eq!(fmt_duration(Duration::from_secs(45)), "45s");
        assert_eq!(fmt_duration(Duration::from_secs(90)), "1m");
        assert_eq!(fmt_duration(Duration::from_secs(3_600)), "1h0m");
        assert_eq!(fmt_duration(Duration::from_secs(5_400)), "1h30m");
    }

    #[test]
    fn fmt_duration_precise_always_shows_seconds() {
        assert_eq!(fmt_duration_precise(Duration::from_secs(45)), "45s");
        assert_eq!(fmt_duration_precise(Duration::from_secs(90)), "1m30s");
        assert_eq!(fmt_duration_precise(Duration::from_secs(356)), "5m56s");
    }

    #[test]
    fn truncate_suffix_keeps_head_and_ellipsis() {
        assert_eq!(truncate_suffix("short", 10), "short");
        // 'a' is 1 col, '中' is 2 cols, '文' is 2 cols.
        let s = "a中文bcd";
        // budget 3 → "a中" (1+2=3) + "…" = 4 cols. We ask for max=4 to
        // get exactly the budget without truncation.
        assert_eq!(truncate_suffix(s, 4), "a中…");
        assert_eq!(truncate_suffix("hello world", 5), "hell…");
    }

    #[test]
    fn truncate_suffix_zero_max_returns_empty() {
        assert_eq!(truncate_suffix("anything", 0), "");
    }

    fn texts(spans: &[Span<'static>]) -> Vec<String> {
        spans.iter().map(|s| s.content.to_string()).collect()
    }

    #[test]
    fn ansi_plain_text_is_one_base_span() {
        let base = Style::default().fg(Color::DarkGray);
        let spans = ansi_to_spans("hello world", base);
        assert_eq!(texts(&spans), vec!["hello world".to_string()]);
        assert_eq!(spans[0].style, base);
    }

    #[test]
    fn ansi_sgr_becomes_style_and_reset_returns_to_base() {
        let base = Style::default().fg(Color::DarkGray);
        // `!cmd` 失败时的实际消息形态。
        let spans = ansi_to_spans("\x1b[31m命令错误\x1b[0m: program not found", base);
        assert_eq!(
            texts(&spans),
            vec!["命令错误".to_string(), ": program not found".to_string()]
        );
        assert_eq!(spans[0].style.fg, Some(Color::Red));
        assert_eq!(spans[1].style, base, "重置回到 base，而不是终端默认");
    }

    #[test]
    fn ansi_combined_params_stack_and_partial_changes_keep_the_rest() {
        let base = Style::default();
        let spans = ansi_to_spans("\x1b[1;36mA\x1b[33mB\x1b[0mC\x1b[2mD", base);
        assert_eq!(
            texts(&spans),
            ["A", "B", "C", "D"].map(|s| s.to_string()).to_vec()
        );
        assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[0].style.fg, Some(Color::Cyan));
        // 只换前景色，加粗保持。
        assert!(spans[1].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[1].style.fg, Some(Color::Yellow));
        assert_eq!(spans[2].style, base);
        assert!(spans[3].style.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn ansi_bright_colors_map_and_empty_param_resets() {
        let base = Style::default().fg(Color::Green);
        let spans = ansi_to_spans("\x1b[90mx\x1b[my", base);
        assert_eq!(spans[0].style.fg, Some(Color::DarkGray));
        assert_eq!(spans[1].style, base, "`ESC[m` 等价于重置");
    }

    #[test]
    fn ansi_non_sgr_sequences_are_dropped() {
        // 光标移动、清屏、OSC 标题、文本末尾孤立的 ESC 都不进文本。
        // （`ESC d` 这类「ESC + 单字符」本身就是一个转义序列，两个字符一起丢弃。）
        let spans = ansi_to_spans("a\x1b[2Kb\x1b]0;title\x07c\x1bd\x1b", Style::default());
        assert_eq!(
            spans
                .iter()
                .map(|s| s.content.to_string())
                .collect::<String>(),
            "abc"
        );
    }
}
