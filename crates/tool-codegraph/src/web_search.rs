//! `web_search`: search the web for information.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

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
    fn parallel_safe(&self) -> bool {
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

        // 复用共享客户端（带超时、禁用自动重定向）+ SSRF 校验 + 重定向跟随。
        let resp = crate::web_http::fetch_following_redirects(&url).await?;

        if !resp.status().is_success() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "search returned status {}",
                resp.status()
            )));
        }

        // 流式读取响应体，最多 MAX_BODY_BYTES 字节，避免超大响应导致 OOM。
        let body_resp =
            crate::web_http::read_body_capped(resp, crate::web_http::MAX_BODY_BYTES).await?;
        let html = String::from_utf8_lossy(&body_resp.bytes).into_owned();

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
            // Skip DDG internal URLs — 只比较 host，避免误杀路径/参数里含
            // "ddg" 子串的合法结果（如 example.com/ddg-guide）。
            let host = reqwest::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_ascii_lowercase));
            if host
                .as_deref()
                .is_some_and(|h| h.ends_with("duckduckgo.com") || h.contains("ddg"))
            {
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

static RESULT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<a[^>]*class="result__a"[^>]*href="([^"]*)"[^>]*>(.*?)</a>"#)
        .expect("valid static regex literal")
});
static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"href="(https?://[^"]*)""#).expect("valid static regex literal"));

mod urlencoding {
    pub fn encode(s: &str) -> String {
        // Percent-encode per RFC 3986 unreserved rules, operating on UTF-8
        // bytes so multi-byte chars are encoded correctly. Previously this
        // iterated by `char` and used `c as u8`, which truncated multi-byte
        // chars to their low byte (e.g. "中" U+4E2D became "%2D").
        let mut out = String::with_capacity(s.len() * 3);
        for &b in s.as_bytes() {
            let is_unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
            if is_unreserved {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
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
        // Multi-byte UTF-8 chars must encode as their full UTF-8 byte sequence.
        // Previously this was broken: iterating by `char` + `c as u8` truncated
        // to the low byte (e.g. "中" U+4E2D → "%2D").
        let out = urlencoding::encode("中");
        // "中" is 3 UTF-8 bytes: E4 B8 AD.
        assert_eq!(out, "%E4%B8%AD");
    }

    #[test]
    fn urlencoding_mixed_ascii_and_unicode() {
        // Mixed ASCII + CJK + spaces — every non-unreserved byte percent-encoded.
        assert_eq!(
            urlencoding::encode("hello 世界"),
            "hello%20%E4%B8%96%E7%95%8C"
        );
    }

    #[test]
    fn urlencoding_empty_string() {
        assert_eq!(urlencoding::encode(""), "");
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
    fn parse_ddg_results_keeps_legit_url_with_ddg_in_path() {
        // host 不含 ddg、只有路径含 "ddg" 子串的合法结果不应被过滤。
        let html = r#"
            <a href="https://duckduckgo.com/l/?uddg=abc">Internal</a>
            <a href="https://example.com/ddg-guide">DDG Guide</a>
        "#;
        let results = parse_ddg_results(html, 10);
        assert_eq!(results.len(), 1, "got: {results:?}");
        assert!(results[0].contains("example.com/ddg-guide"));
    }

    #[test]
    fn parse_ddg_results_empty_html_returns_empty() {
        let results = parse_ddg_results("", 8);
        assert!(results.is_empty());
        let results = parse_ddg_results("<html></html>", 8);
        assert!(results.is_empty());
    }
}
