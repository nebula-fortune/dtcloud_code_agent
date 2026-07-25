//! TUI formatting helpers.
//!
//! Pure functions with no rendering / state dependencies, extracted from the
//! monolithic `ui.rs` so they're easy to unit-test and reuse across the main
//! render path and the overlay panels. All formatting is column-aware via
//! `unicode_width` so CJK glyphs and emoji count correctly.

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
        format!("{}s", s)
    }
}

/// Precise duration for the summary line: 356s → "5m56s", 90s → "1m30s",
/// 45s → "45s". Always shows seconds, shows minutes only when ≥ 60s.
pub fn fmt_duration_precise(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 60 {
        format!("{}m{}s", s / 60, s % 60)
    } else {
        format!("{}s", s)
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

/// Simple column-aware word wrap for plain strings (no styling). Used by the
/// sidebar for long model names / cwd paths. Returns a list of lines that
/// each fit within `max_width` display columns.
pub fn wrap_simple(s: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![s.to_string()];
    }
    let mut out: Vec<String> = Vec::new();
    for line in s.lines() {
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for ch in line.chars() {
            let w = UnicodeWidthChar::width(ch).unwrap_or(0);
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

    #[test]
    fn wrap_simple_breaks_at_width_boundary() {
        // ASCII: breaks when the next char would overflow. The original
        // algorithm keeps the leading space on the next line (it only
        // breaks at a position that's about to overflow), so the wrapped
        // output is `["hello", " worl", "d"]` — three lines, not two.
        assert_eq!(wrap_simple("hello world", 5), vec!["hello", " worl", "d"]);
        // CJK: each char is 2 cols. "中文" = 4 cols fits max=4, then
        // "字符" = 4 cols fits, then "串" = 2 cols (under max=4).
        assert_eq!(wrap_simple("中文字符串", 4), vec!["中文", "字符", "串"]);
        // Multi-line input preserved (each \n is a hard break).
        assert_eq!(wrap_simple("ab\ncd", 5), vec!["ab", "cd"]);
    }

    #[test]
    fn wrap_simple_zero_width_returns_input() {
        // max_width=0 is a degenerate "no wrap" sentinel — return as-is.
        assert_eq!(wrap_simple("hello", 0), vec!["hello"]);
    }
}
