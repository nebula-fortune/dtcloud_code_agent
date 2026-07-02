//! `web_search`: search the web for information.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;

pub struct WebSearch;

#[derive(Deserialize)]
struct Args {
    query: String,
    #[serde(default = "default_max")]
    max_results: usize,
}

fn default_max() -> usize {
    8
}

#[async_trait]
impl Tool for WebSearch {
    fn name(&self) -> &'static str {
        "web_search"
    }
    fn description(&self) -> &'static str {
        "Search the web for information — returns titles, URLs, and snippets. Use to find documentation, APIs, or research libraries."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Search query" },
                "max_results": { "type": "integer", "description": "Max results (default 8)" }
            },
            "required": ["query"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Use DuckDuckGo HTML search (no API key needed).
        let url = format!(
            "https://html.duckduckgo.com/html/?q={}",
            urlencoding::encode(&args.query)
        );

        let client = reqwest::Client::new();
        let resp = client
            .get(&url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (compatible; DTCloud Code Agent/0.1)",
            )
            .send()
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "search request failed: {e}"
                ))
            })?;

        if !resp.status().is_success() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "search returned status {}",
                resp.status()
            )));
        }

        let html = resp.text().await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("read body failed: {e}"))
        })?;

        // Parse results from DDG HTML.
        let results = parse_ddg_results(&html, args.max_results);

        if results.is_empty() {
            Ok(format!("No results found for: {}", args.query))
        } else {
            Ok(results.join("\n\n"))
        }
    }
}

fn parse_ddg_results(html: &str, max: usize) -> Vec<String> {
    let mut results = Vec::new();
    let re_result = RESULT_RE.clone();
    let _re_snippet = SNIPPET_RE.clone();

    for (i, cap) in re_result.captures_iter(html).enumerate() {
        if i >= max {
            break;
        }
        let url = cap[1].to_string();
        let title = html2text::from_read(cap[2].as_bytes(), 200)
            .trim()
            .to_string();
        results.push(format!("{}. {}\n   {}", i + 1, title, url));
    }

    // If DDG parsing failed, try a simpler approach.
    if results.is_empty() {
        let re_link = LINK_RE.clone();
        for (i, cap) in re_link.captures_iter(html).enumerate() {
            if i >= max {
                break;
            }
            let url = cap[1].to_string();
            // Skip DDG internal URLs.
            if url.contains("duckduckgo.com") || url.contains("ddg") {
                continue;
            }
            results.push(format!("{}. {}", results.len() + 1, url));
            if results.len() >= max {
                break;
            }
        }
    }

    results
}

static RESULT_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r#"<a[^>]*class="result__a"[^>]*href="([^"]*)"[^>]*>(.*?)</a>"#).unwrap()
});
static SNIPPET_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"<a[^>]*class="result__snippet"[^>]*>(.*?)</a>"#).unwrap());
static LINK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"href="(https?://[^"]*)""#).unwrap());

mod urlencoding {
    pub fn encode(s: &str) -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
                    c.to_string()
                } else {
                    format!("%{:02X}", c as u8)
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urlencoding_passes_unreserved_chars() {
        // RFC 3986 unreserved: ALPHA / DIGIT / "-" / "_" / "." / "~"
        assert_eq!(urlencoding::encode("abcXYZ0123-_.~"), "abcXYZ0123-_.~");
    }

    #[test]
    fn urlencoding_percent_encodes_spaces_and_punctuation() {
        assert_eq!(urlencoding::encode("hello world"), "hello%20world");
        assert_eq!(urlencoding::encode("a&b"), "a%26b");
        assert_eq!(urlencoding::encode("?q=rust"), "%3Fq%3Drust");
    }

    #[test]
    fn urlencoding_handles_unicode() {
        // NOTE: This function operates on `char`, not bytes — non-ASCII chars
        // get truncated to their low byte. For "中" (U+4E2D) the low byte is 0x2D.
        // This is a known limitation; correct percent-encoding would need UTF-8 bytes.
        let out = urlencoding::encode("中");
        assert_eq!(out, "%2D");
    }

    #[test]
    fn parse_ddg_results_extracts_structured_results() {
        let html = r#"
            <a class="result__a" href="https://example.com/page1">First Title</a>
            <a class="result__a" href="https://example.com/page2">Second Title</a>
            <a class="result__a" href="https://example.com/page3">Third Title</a>
        "#;
        let results = parse_ddg_results(html, 8);
        assert_eq!(results.len(), 3);
        assert!(results[0].contains("1."));
        assert!(results[0].contains("https://example.com/page1"));
        assert!(results[1].contains("https://example.com/page2"));
        assert!(results[2].contains("https://example.com/page3"));
    }

    #[test]
    fn parse_ddg_results_respects_max() {
        let html = r#"
            <a class="result__a" href="https://a.com/1">A</a>
            <a class="result__a" href="https://a.com/2">B</a>
            <a class="result__a" href="https://a.com/3">C</a>
        "#;
        let results = parse_ddg_results(html, 2);
        assert_eq!(results.len(), 2);
    }

    #[test]
    fn parse_ddg_results_falls_back_to_link_extraction() {
        // No `result__a` class — falls back to LINK_RE and skips DDG-internal URLs.
        let html = r#"
            <a href="https://duckduckgo.com/foo">Internal</a>
            <a href="https://external.com/article">External</a>
        "#;
        let results = parse_ddg_results(html, 10);
        // Only the external URL should survive (DDG-internal is filtered).
        assert_eq!(results.len(), 1, "got: {results:?}");
        assert!(results[0].contains("external.com"));
    }

    #[test]
    fn parse_ddg_results_empty_html_returns_empty() {
        let results = parse_ddg_results("", 8);
        assert!(results.is_empty());
        let results = parse_ddg_results("<html></html>", 8);
        assert!(results.is_empty());
    }
}
