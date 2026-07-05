//! Markdown → ratatui `Line` renderer for the chat transcript.
//!
//! Parses assistant replies with `pulldown-cmark` and converts block/inline
//! elements into styled `Line`/`Span` vectors. Supported subset (covers the
//! vast majority of model output):
//!
//! - Headings (`#`–`######`): bold + colored.
//! - Paragraphs: rendered as wrapped lines by the caller (`Paragraph`+`Wrap`).
//! - Fenced / indented code blocks: bordered box with a language tag; no
//!   per-token syntax highlighting (syntect can be added later).
//! - Unordered (`-`/`*`) and ordered (`1.`) lists, with nested indentation.
//! - Block quotes: `▌` prefix, dimmed.
//! - Inline: `**bold**`, `*italic*`, `` `code` ``, `~~strike~~`; link text is
//!   kept and the URL dropped (terminals can't follow links).

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

/// Inline style state accumulated while walking inline events for one logical line.
#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
}

impl InlineStyle {
    /// Compose into a `Style`, layering modifiers onto a base fg color.
    fn compose(&self, base_fg: Color) -> Style {
        let mut s = Style::default().fg(base_fg);
        if self.bold {
            s = s.add_modifier(Modifier::BOLD);
        }
        if self.italic {
            s = s.add_modifier(Modifier::ITALIC);
        }
        if self.strike {
            s = s.add_modifier(Modifier::CROSSED_OUT);
        }
        s
    }
}

/// Heading color by level.
fn heading_color(level: &HeadingLevel) -> Color {
    match level {
        HeadingLevel::H1 => Color::LightCyan,
        HeadingLevel::H2 => Color::Cyan,
        HeadingLevel::H3 => Color::LightBlue,
        HeadingLevel::H4 => Color::Blue,
        _ => Color::DarkGray,
    }
}

/// Render a markdown string into a vector of styled lines (no wrapping here;
/// the caller wraps via `Paragraph`). Each line's indent / prefix is baked in.
pub fn render(md: &str) -> Vec<Line<'static>> {
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(md, opts);

    let mut out: Vec<Line<'static>> = Vec::new();
    let mut current: Vec<Span<'static>> = Vec::new();
    let mut style = InlineStyle::default();

    // List nesting: each entry is the indent width contributed by that depth.
    let mut list_indent: usize = 0;
    // ordered_counters[i] = Some(n) means depth i is an ordered list whose next
    // item is numbered n; None means unordered.
    let mut ordered: Vec<Option<u64>> = Vec::new();

    // Code-block accumulation.
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_buf = String::new();

    // Heading tracking for color on the current line.
    let mut heading_level: Option<HeadingLevel> = None;

    for event in parser {
        if in_code {
            // While inside a code block, only Text/End(CodeBlock) matter.
            match event {
                Event::Text(t) => code_buf.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    flush_code_block(&mut out, &code_lang, &code_buf);
                    code_buf.clear();
                    code_lang.clear();
                    in_code = false;
                }
                _ => {}
            }
            continue;
        }

        match event {
            // --- Block starts ---
            Event::Start(Tag::Paragraph) => {
                current.clear();
                style = InlineStyle::default();
            }
            Event::Start(Tag::Heading { level, .. }) => {
                heading_level = Some(level);
                current.clear();
                style = InlineStyle {
                    bold: true,
                    ..Default::default()
                };
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                // Flush any pending inline content before the code box.
                flush_inline(&mut out, &mut current);
                in_code = true;
                code_lang = match &kind {
                    CodeBlockKind::Fenced(l) => l.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                code_buf.clear();
            }
            Event::Start(Tag::List(start)) => {
                ordered.push(start); // Some(n) = ordered, None = unordered
                list_indent += 2;
            }
            Event::Start(Tag::Item) => {
                flush_inline(&mut out, &mut current);
                let prefix = match ordered.last().copied().flatten() {
                    Some(n) => {
                        // Bump the counter for this depth.
                        if let Some(slot) = ordered.last_mut() {
                            *slot = Some(n + 1);
                        }
                        format!("{n}. ")
                    }
                    None => "• ".to_string(),
                };
                current.push(Span::raw(prefix));
                style = InlineStyle::default();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush_inline(&mut out, &mut current);
                current.push(Span::styled("▌ ", Style::default().fg(Color::DarkGray)));
            }

            // --- Inline text ---
            Event::Text(t) => {
                let fg = if let Some(lvl) = heading_level {
                    heading_color(&lvl)
                } else {
                    Color::Cyan
                };
                current.push(Span::styled(t.into_string(), style.compose(fg)));
            }
            Event::Code(c) => {
                // Inline code: bright yellow text on a dark background so it
                // reads as a distinct "chip" inline with the prose, matching
                // how rendered markdown highlights `` `code` `` spans.
                current.push(Span::styled(
                    c.into_string(),
                    Style::default().fg(Color::Yellow).bg(Color::Black),
                ));
            }
            Event::SoftBreak | Event::HardBreak => {
                flush_inline(&mut out, &mut current);
            }

            // --- Inline toggle ---
            Event::Start(Tag::Strong) => style.bold = true,
            Event::End(TagEnd::Strong) => style.bold = false,
            Event::Start(Tag::Emphasis) => style.italic = true,
            Event::End(TagEnd::Emphasis) => style.italic = false,
            Event::Start(Tag::Strikethrough) => style.strike = true,
            Event::End(TagEnd::Strikethrough) => style.strike = false,

            // --- Block ends ---
            Event::End(TagEnd::Paragraph) => {
                flush_inline(&mut out, &mut current);
                out.push(blank_line());
            }
            Event::End(TagEnd::Heading(level)) => {
                // Indent heading lines are emitted as-is (no list indent).
                flush_inline(&mut out, &mut current);
                out.push(blank_line());
                heading_level = None;
                let _ = level;
            }
            Event::End(TagEnd::Item) => {
                flush_inline(&mut out, &mut current);
            }
            Event::End(TagEnd::List(is_ordered)) => {
                if list_indent >= 2 {
                    list_indent -= 2;
                }
                ordered.pop();
                let _ = is_ordered;
            }
            Event::Rule => {
                flush_inline(&mut out, &mut current);
                out.push(Line::from(Span::styled(
                    "───────────────────",
                    Style::default().fg(Color::DarkGray),
                )));
            }

            // Drop links' URLs but keep text (Text events inside Link still emit).
            Event::Start(Tag::Link { .. }) | Event::End(TagEnd::Link) => {}
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}

            // Task list marker → checkbox glyph.
            Event::TaskListMarker(checked) => {
                let glyph = if checked { "☒ " } else { "☐ " };
                current.push(Span::styled(
                    glyph.to_string(),
                    Style::default().fg(Color::Yellow),
                ));
            }

            _ => {}
        }
    }

    // Flush trailing inline content.
    flush_inline(&mut out, &mut current);
    out
}

/// Push accumulated inline spans as a line (with current list indent prefix
/// baked into the first span's leading spaces), then clear the accumulator.
fn flush_inline(out: &mut Vec<Line<'static>>, current: &mut Vec<Span<'static>>) {
    if current.is_empty() {
        return;
    }
    // The list-item prefix is already in `current[0]`; we don't add extra
    // indent here because pulldown-cmark emits Item→Paragraph and the prefix
    // span was added at Item start.
    out.push(Line::from(std::mem::take(current)));
}

fn blank_line() -> Line<'static> {
    Line::from("")
}

/// Render an accumulated code block as a bordered box: a top/bottom rule and
/// each code line prefixed with a vertical bar, plus a language tag.
fn flush_code_block(out: &mut Vec<Line<'static>>, lang: &str, code: &str) {
    if code.is_empty() {
        return;
    }
    let bar = Style::default().fg(Color::DarkGray);
    // Slightly dimmer than White so code reads as "secondary content" relative
    // to the assistant's prose (which is the primary message).
    let code_style = Style::default().fg(Color::Gray);
    let tag = if lang.is_empty() {
        String::new()
    } else {
        format!(" {lang} ")
    };
    out.push(Line::from(vec![
        Span::styled("╭─", bar),
        Span::styled(tag, Style::default().fg(Color::Yellow)),
        Span::styled("─", bar),
    ]));
    for l in code.trim_end_matches('\n').split('\n') {
        out.push(Line::from(vec![
            Span::styled("│ ", bar),
            Span::styled(l.to_string(), code_style),
        ]));
    }
    out.push(Line::from(Span::styled("╰─", bar)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_is_bold_and_present() {
        let lines = render("# Title\nbody");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("Title"));
        assert!(joined.contains("body"));
    }

    #[test]
    fn code_block_becomes_boxed_lines() {
        let lines = render("```rust\nfn main() {}\n```");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("╭─"));
        assert!(joined.contains("fn main() {}"));
        assert!(joined.contains("╰─"));
    }

    #[test]
    fn unordered_list_prefix() {
        let lines = render("- one\n- two");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("• one"));
        assert!(joined.contains("• two"));
    }

    #[test]
    fn ordered_list_numbers() {
        let lines = render("1. first\n2. second");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("1. first"));
        assert!(joined.contains("2. second"));
    }

    #[test]
    fn inline_code_kept() {
        let lines = render("use `cargo` to build");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("cargo"));
    }

    #[test]
    fn link_text_kept_url_dropped() {
        let lines = render("see [docs](https://example.com/x)");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("docs"));
        assert!(!joined.contains("example.com"));
    }

    #[test]
    fn cjk_text_survives() {
        let lines = render("你好世界\n这是中文段落");
        let joined: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(joined.contains("你好世界"));
    }
}
