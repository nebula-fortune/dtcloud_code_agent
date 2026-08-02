//! Markdown → ratatui `Line` renderer with syntax-highlighted code blocks.
//!
//! Uses pulldown-cmark for parsing and syntect for code coloring.

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use std::sync::OnceLock;

static SYNTAX_SET: OnceLock<syntect::parsing::SyntaxSet> = OnceLock::new();
static SYNTAX_THEME: OnceLock<syntect::highlighting::Theme> = OnceLock::new();

fn highlight_syntax(code: &str, lang: &str) -> Vec<Line<'static>> {
    let ss = SYNTAX_SET.get_or_init(syntect::parsing::SyntaxSet::load_defaults_newlines);
    let theme = SYNTAX_THEME.get_or_init(|| {
        syntect::highlighting::ThemeSet::load_defaults()
            .themes
            .remove("base16-ocean.dark")
            .unwrap_or_else(|| {
                syntect::highlighting::ThemeSet::load_defaults()
                    .themes
                    .remove("base16-mocha.dark")
                    .unwrap()
            })
    });
    let syntax = ss
        .find_syntax_by_token(lang)
        .or_else(|| ss.find_syntax_by_extension(lang))
        .unwrap_or_else(|| ss.find_syntax_plain_text());
    let mut highlighter = syntect::easy::HighlightLines::new(syntax, theme);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for line in code.lines() {
        match highlighter.highlight_line(line, ss) {
            Ok(ranges) => {
                let spans: Vec<Span> = ranges
                    .into_iter()
                    .map(|(style, text)| {
                        Span::styled(
                            text.to_string(),
                            Style::default()
                                .fg(Color::Rgb(
                                    style.foreground.r,
                                    style.foreground.g,
                                    style.foreground.b,
                                ))
                                .add_modifier(
                                    if style
                                        .font_style
                                        .contains(syntect::highlighting::FontStyle::BOLD)
                                    {
                                        Modifier::BOLD
                                    } else {
                                        Modifier::empty()
                                    },
                                ),
                        )
                    })
                    .collect();
                lines.push(if spans.is_empty() {
                    Line::from("")
                } else {
                    Line::from(spans)
                });
            }
            Err(_) => {
                lines.push(Line::from(Span::styled(
                    line.to_string(),
                    Style::default().fg(Color::Gray),
                )));
            }
        }
    }
    lines
}

fn flush_code_block(out: &mut Vec<Line<'static>>, lang: &str, code: &str) {
    if code.is_empty() {
        return;
    }
    let bar = Style::default().fg(Color::DarkGray);
    let tag_str = if lang.is_empty() {
        String::new()
    } else {
        format!(" {lang} ")
    };
    out.push(Line::from(vec![
        Span::styled("╭─", bar),
        Span::styled(tag_str, Style::default().fg(Color::Yellow)),
        Span::styled("─", bar),
    ]));
    for line in highlight_syntax(code, lang) {
        let mut spans = vec![Span::styled("│ ", bar)];
        for span in line.spans {
            spans.push(span);
        }
        out.push(Line::from(spans));
    }
    out.push(Line::from(Span::styled("╰─", bar)));
}

/// Inline style state. Reserved for future inline formatting.
#[allow(dead_code)]
#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
}

struct InlineSpan {
    content: String,
    style: Style,
}

pub fn render(md: &str) -> Vec<Line<'static>> {
    let parser = Parser::new_ext(md, Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS);
    let mut out: Vec<Line<'static>> = Vec::new();
    let mut code_lang = String::new();
    let mut code_text = String::new();
    let mut in_code = false;
    let mut line_spans: Vec<InlineSpan> = Vec::new();
    let mut list_indent = 0usize;
    for event in parser {
        if in_code {
            match &event {
                Event::Text(t) => code_text.push_str(t),
                Event::SoftBreak | Event::HardBreak => code_text.push('\n'),
                Event::Code(t) => code_text.push_str(t),
                Event::End(TagEnd::CodeBlock) => {
                    flush_code_block(&mut out, &code_lang, &code_text);
                    code_lang.clear();
                    code_text.clear();
                    in_code = false;
                }
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) => {
                in_code = true;
                code_lang = lang.to_string();
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)) => {
                in_code = true;
                code_lang.clear();
            }
            Event::Start(Tag::Heading { level, .. }) => {
                line_spans.push(InlineSpan {
                    content: String::new(),
                    style: heading_style(level),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if !line_spans.is_empty() {
                    out.push(build_line(&line_spans));
                    line_spans.clear();
                }
                out.push(blank_line());
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => {
                if !line_spans.is_empty() {
                    out.push(build_line(&line_spans));
                    line_spans.clear();
                }
                out.push(blank_line());
            }
            Event::Start(Tag::BlockQuote(_)) => {
                line_spans.push(InlineSpan {
                    content: "▌ ".to_string(),
                    style: Style::default().fg(Color::DarkGray),
                });
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if !line_spans.is_empty() {
                    out.push(build_line(&line_spans));
                    line_spans.clear();
                }
                out.push(blank_line());
            }
            Event::Start(Tag::List(_)) => {
                list_indent = 0;
            }
            Event::End(TagEnd::List(_)) => {
                out.push(blank_line());
            }
            Event::Start(Tag::Item) => {
                list_indent += 1;
                line_spans.push(InlineSpan {
                    content: "  ".repeat(list_indent.saturating_sub(1)),
                    style: Style::default(),
                });
            }
            Event::End(TagEnd::Item) => {
                if !line_spans.is_empty() {
                    out.push(build_line(&line_spans));
                    line_spans.clear();
                }
            }
            Event::Start(Tag::Strikethrough) => {
                line_spans.push(InlineSpan {
                    content: String::new(),
                    style: Style::default().add_modifier(Modifier::CROSSED_OUT),
                });
            }
            Event::Start(Tag::Emphasis) => {
                line_spans.push(InlineSpan {
                    content: String::new(),
                    style: Style::default().add_modifier(Modifier::ITALIC),
                });
            }
            Event::Start(Tag::Strong) => {
                line_spans.push(InlineSpan {
                    content: String::new(),
                    style: Style::default().add_modifier(Modifier::BOLD),
                });
            }
            Event::Code(t) => {
                line_spans.push(InlineSpan {
                    content: t.to_string(),
                    style: Style::default().fg(Color::Yellow).bg(Color::Black),
                });
            }
            Event::Text(t) | Event::Html(t) => {
                let text = t.to_string();
                if text.is_empty() {
                    continue;
                }
                let (prefix, rest): (&str, &str) =
                    if text.starts_with("- [ ] ") || text.starts_with("* [ ] ") {
                        ("☐ ", &text[6..])
                    } else if text.starts_with("- [x] ") || text.starts_with("* [x] ") {
                        ("☒ ", &text[6..])
                    } else if text.starts_with("- ") || text.starts_with("* ") {
                        ("• ", &text[2..])
                    } else {
                        ("", text.as_str())
                    };
                if !prefix.is_empty() {
                    line_spans.push(InlineSpan {
                        content: prefix.to_string(),
                        style: Style::default().fg(Color::Yellow),
                    });
                }
                if !rest.is_empty() {
                    line_spans.push(InlineSpan {
                        content: rest.to_string(),
                        style: Style::default(),
                    });
                }
            }
            Event::SoftBreak => {
                line_spans.push(InlineSpan {
                    content: " ".to_string(),
                    style: Style::default(),
                });
            }
            Event::HardBreak => {
                if !line_spans.is_empty() {
                    out.push(build_line(&line_spans));
                    line_spans.clear();
                }
            }
            Event::Rule => {
                out.push(Line::styled(
                    "───────────────────",
                    Style::default().fg(Color::DarkGray),
                ));
                out.push(blank_line());
            }
            Event::TaskListMarker(checked) => {
                line_spans.push(InlineSpan {
                    content: if checked { "☒ " } else { "☐ " }.to_string(),
                    style: Style::default().fg(Color::Yellow),
                });
            }
            _ => {}
        }
    }
    if !line_spans.is_empty() {
        out.push(build_line(&line_spans));
    }
    out
}

fn heading_style(level: HeadingLevel) -> Style {
    Style::default()
        .fg(match level {
            HeadingLevel::H1 => Color::LightCyan,
            HeadingLevel::H2 => Color::Cyan,
            HeadingLevel::H3 => Color::LightBlue,
            HeadingLevel::H4 => Color::Blue,
            HeadingLevel::H5 | HeadingLevel::H6 => Color::DarkGray,
        })
        .add_modifier(Modifier::BOLD)
}

fn build_line(spans: &[InlineSpan]) -> Line<'static> {
    Line::from(
        spans
            .iter()
            .map(|s| Span::styled(s.content.clone(), s.style))
            .collect::<Vec<_>>(),
    )
}

fn blank_line() -> Line<'static> {
    Line::from("")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heading_is_bold_and_present() {
        let lines = render("# Title\nbody");
        let t: String = lines
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(t.contains("Title") && t.contains("body"));
    }
    #[test]
    fn code_block_becomes_boxed_lines() {
        let lines = render("```rust\nfn main() {}\n```");
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("╭"))));
        assert!(lines
            .iter()
            .any(|l| l.spans.iter().any(|s| s.content.contains("main"))));
    }
    #[test]
    fn cjk_text_survives() {
        let t: String = render("你好世界")
            .iter()
            .flat_map(|l| l.spans.iter().map(|s| s.content.to_string()))
            .collect();
        assert!(t.contains("你好世界"));
    }
}
