//! `web_fetch`: fetch a web page and convert to clean text/markdown.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct WebFetch;

#[derive(Deserialize)]
struct Args {
    url: String,
    #[serde(default = "default_format")]
    format: String,
    #[serde(default)]
    max_chars: Option<usize>,
}

fn default_format() -> String {
    "text".to_string()
}

#[async_trait]
impl Tool for WebFetch {
    fn name(&self) -> &'static str {
        "web_fetch"
    }
    fn description(&self) -> &'static str {
        "Fetch a web page over http(s) and return its content. HTML is converted to clean text or Markdown. Use after web_search to read a specific page."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "url": { "type": "string", "description": "The http(s) URL to fetch" },
                "format": { "type": "string", "description": "HTML rendering: 'text' (default, plain) or 'markdown' (keeps headings/links/lists/code)" },
                "max_chars": { "type": "integer", "description": "Optional max characters to return" }
            },
            "required": ["url"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Validate URL.
        if !args.url.starts_with("http://") && !args.url.starts_with("https://") {
            return Err(dtcloud_code_core::error::CoreError::ToolError(
                "Only http/https URLs are allowed".to_string(),
            ));
        }

        let client = reqwest::Client::new();
        let resp = client
            .get(&args.url)
            .header(
                "User-Agent",
                "Mozilla/5.0 (compatible; DTCloud Code Agent/0.1)",
            )
            .send()
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("request failed: {e}"))
            })?;

        if !resp.status().is_success() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "HTTP error {}",
                resp.status()
            )));
        }

        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let body = resp.text().await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("read body failed: {e}"))
        })?;

        // Convert based on content type and format.
        let result = if content_type.contains("text/html") {
            if args.format == "markdown" {
                html_to_markdown(&body)
            } else {
                html_to_text(&body)
            }
        } else {
            // Plain text, JSON, etc — return as-is.
            body
        };

        // Apply max_chars limit.
        match args.max_chars {
            Some(max) if result.chars().count() > max => {
                let head: String = result.chars().take(max).collect();
                Ok(format!(
                    "{}…\n(truncated, {} chars total)",
                    head,
                    result.chars().count()
                ))
            }
            _ => Ok(result),
        }
    }
}

fn html_to_text(html: &str) -> String {
    html2text::from_read(html.as_bytes(), 120)
}

fn html_to_markdown(html: &str) -> String {
    // Use html2text with wider width for markdown-like output.
    html2text::from_read(html.as_bytes(), 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn web_fetch_rejects_ftp_scheme() {
        let err = WebFetch
            .execute(serde_json::json!({ "url": "ftp://example.com/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Only http/https"), "got: {err}");
    }

    #[tokio::test]
    async fn web_fetch_rejects_file_scheme() {
        let err = WebFetch
            .execute(serde_json::json!({ "url": "file:///etc/passwd" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("Only http/https"), "got: {err}");
    }

    #[tokio::test]
    async fn web_fetch_accepts_http_and_https_schemes() {
        // Validation happens BEFORE the network call. Use an unreachable TLD
        // that will fail at the network layer with a different error, not the
        // URL validator. If the validator rejects, we'd get "Only http/https".
        if let Err(e) = WebFetch
            .execute(serde_json::json!({
                "url": "http://this-host-should-not-exist-zzz.invalid/"
            }))
            .await
        {
            assert!(
                !e.to_string().contains("Only http/https"),
                "http rejected: {e}"
            );
        }
    }

    #[tokio::test]
    async fn web_fetch_invalid_args_errors() {
        let err = WebFetch
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn html_to_text_removes_tags() {
        let out = html_to_text("<p>Hello</p><b>World</b>");
        assert!(out.contains("Hello"));
        assert!(out.contains("World"));
        assert!(!out.contains("<p>"));
        assert!(!out.contains("<b>"));
    }

    #[test]
    fn html_to_markdown_removes_tags() {
        let out = html_to_markdown("<h1>Title</h1><p>Body</p>");
        assert!(out.contains("Title"));
        assert!(out.contains("Body"));
        assert!(!out.contains("<h1>"));
        assert!(!out.contains("<p>"));
    }
}
