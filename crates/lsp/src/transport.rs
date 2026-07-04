//! LSP stdio transport: `Content-Length`-prefixed framing per [LSP base protocol](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#baseProtocol).
//!
//! Each message is encoded as:
//!
//! ```text
//! Content-Length: <n>\r\n
//! \r\n
//! <n bytes of UTF-8 JSON>
//! ```
//!
//! The old `lsp_query` tool read the body with a `BufReader::lines()` loop,
//! which is wrong on two counts: (1) the body can legitimately span multiple
//! lines or be a single empty line for some notifications; (2) it ignores the
//! `Content-Length` header entirely and assumes the JSON is exactly one line.
//! rust-analyzer happily emits multi-line, pretty-printed JSON in some
//! responses, which the old parser silently dropped. This module fixes that by
//! parsing the header block, reading exactly `Content-Length` bytes, and
//! returning the parsed [`Message`].

use crate::protocol::Message;
use dtcloud_code_core::error::{CoreError, Result};
use std::str::FromStr;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Encode a JSON value as an LSP wire message (header + body) and write it.
pub async fn write_message<W>(writer: &mut W, value: &serde_json::Value) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    let body = serde_json::to_string(value)
        .map_err(|e| CoreError::ToolError(format!("LSP serialize: {e}")))?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer
        .write_all(header.as_bytes())
        .await
        .map_err(|e| CoreError::ToolError(format!("LSP write header: {e}")))?;
    writer
        .write_all(body.as_bytes())
        .await
        .map_err(|e| CoreError::ToolError(format!("LSP write body: {e}")))?;
    writer
        .flush()
        .await
        .map_err(|e| CoreError::ToolError(format!("LSP flush: {e}")))?;
    Ok(())
}

/// Read one complete LSP message (header block + body) and parse it.
///
/// Returns `Ok(None)` on clean EOF (server closed the stream).
pub async fn read_message<R>(reader: &mut R) -> Result<Option<Message>>
where
    R: AsyncRead + Unpin,
{
    // --- Header block: CRLF-terminated lines until an empty line. ---
    let mut content_length: Option<usize> = None;
    loop {
        let line = read_line_crlf(reader).await?;
        match line {
            None => return Ok(None), // EOF before any data
            Some(raw) if raw.is_empty() => break, // blank line ends headers
            Some(raw) => {
                let text = String::from_utf8_lossy(&raw);
                if let Some((k, v)) = text.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("Content-Length") {
                        let v = v.trim();
                        content_length = usize::from_str(v).ok().filter(|_| {
                            // sanity: reject absurd lengths to avoid huge allocs
                            v.len() <= 16
                        });
                    }
                }
                // Unknown headers (Content-Type, etc.) are ignored.
            }
        }
    }

    let n = content_length.ok_or_else(|| {
        CoreError::ToolError(
            "LSP header block ended without a Content-Length field".to_string(),
        )
    })?;

    if n > MAX_BODY_BYTES {
        return Err(CoreError::ToolError(format!(
            "LSP body too large ({n} bytes); limit is {MAX_BODY_BYTES}"
        )));
    }

    // --- Body: exactly `n` bytes. ---
    let mut buf = vec![0u8; n];
    reader
        .read_exact(&mut buf)
        .await
        .map_err(|e| CoreError::ToolError(format!("LSP read body ({n} bytes): {e}")))?;

    let msg: Message = serde_json::from_slice(&buf)
        .map_err(|e| CoreError::ToolError(format!("LSP parse body: {e}")))?;
    Ok(Some(msg))
}

/// Read one CRLF-terminated line, returning the bytes without the trailing
/// CRLF. Returns `None` on EOF before any byte was read, `Some([])` for an
/// empty line (i.e. immediately CRLF).
async fn read_line_crlf<R>(reader: &mut R) -> Result<Option<Vec<u8>>>
where
    R: AsyncRead + Unpin,
{
    let mut out = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        let read = reader
            .read(&mut byte)
            .await
            .map_err(|e| CoreError::ToolError(format!("LSP read header byte: {e}")))?;
        if read == 0 {
            return if out.is_empty() {
                Ok(None)
            } else {
                // EOF mid-line: surface what we have so the parser can fail loudly.
                Ok(Some(out))
            };
        }
        if byte[0] == b'\r' {
            // Expect '\n' next.
            let mut crlf = [0u8; 1];
            let n = reader
                .read(&mut crlf)
                .await
                .map_err(|e| CoreError::ToolError(format!("LSP read header LF: {e}")))?;
            if n == 0 || crlf[0] != b'\n' {
                return Err(CoreError::ToolError(
                    "LSP header line ended with CR but no LF".to_string(),
                ));
            }
            return Ok(Some(out));
        }
        out.push(byte[0]);
    }
}

/// Cap a single message body at 64 MiB. rust-analyzer's biggest responses
/// (workspace/symbol over a huge monorepo) are well under this; anything
/// larger almost certainly indicates a corrupted header.
const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn make_cursor(data: &[u8]) -> tokio::io::BufReader<Cursor<&[u8]>> {
        tokio::io::BufReader::new(Cursor::new(data))
    }

    #[tokio::test]
    async fn write_then_read_roundtrip() {
        // Build a message by hand, then re-parse it.
        let value = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 42,
            "result": { "hello": "world" }
        });
        let mut buf = Vec::new();
        write_message(&mut buf, &value).await.unwrap();
        let mut r = make_cursor(&buf);
        let msg = read_message(&mut r).await.unwrap().expect("got message");
        match msg {
            Message::Response { id, result, error } => {
                assert_eq!(id, 42);
                assert_eq!(result["hello"], "world");
                assert!(error.is_none());
            }
            _ => panic!("expected Response"),
        }
    }

    #[tokio::test]
    async fn read_multiline_body() {
        // Pretty-printed JSON body spanning several lines — the old
        // lines()-based parser would have truncated this after the first line.
        let body = "{\n  \"id\": 1,\n  \"result\": {\n    \"x\": 1\n  }\n}";
        let raw = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
        let mut r = make_cursor(raw.as_bytes());
        let msg = read_message(&mut r).await.unwrap().expect("got message");
        match msg {
            Message::Response { id, .. } => assert_eq!(id, 1),
            _ => panic!("expected Response"),
        }
    }

    #[tokio::test]
    async fn read_with_extra_headers() {
        let body = r#"{"id":3,"result":null}"#;
        // Content-Type is permitted by the spec and must be ignored.
        let raw = format!(
            "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let mut r = make_cursor(raw.as_bytes());
        let msg = read_message(&mut r).await.unwrap().expect("got message");
        match msg {
            Message::Response { id, result, error } => {
                assert_eq!(id, 3);
                assert!(result.is_null());
                assert!(error.is_none());
            }
            _ => panic!("expected Response"),
        }
    }

    #[tokio::test]
    async fn read_two_messages_back_to_back() {
        let body1 = r#"{"id":1,"result":{"a":1}}"#;
        let body2 = r#"{"id":2,"result":{"b":2}}"#;
        let raw = format!(
            "Content-Length: {}\r\n\r\n{}Content-Length: {}\r\n\r\n{}",
            body1.len(),
            body1,
            body2.len(),
            body2
        );
        let mut r = make_cursor(raw.as_bytes());
        let m1 = read_message(&mut r).await.unwrap().expect("m1");
        let m2 = read_message(&mut r).await.unwrap().expect("m2");
        let (i1, i2) = match (m1, m2) {
            (Message::Response { id: i1, .. }, Message::Response { id: i2, .. }) => (i1, i2),
            _ => panic!("expected two responses"),
        };
        assert_eq!((i1, i2), (1, 2));
    }

    #[tokio::test]
    async fn read_eof_returns_none() {
        let mut r = make_cursor(b"");
        assert!(read_message(&mut r).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn read_missing_content_length_errors() {
        let raw = b"Content-Type: x\r\n\r\n{}";
        let mut r = make_cursor(raw);
        let err = read_message(&mut r).await.unwrap_err();
        assert!(
            err.to_string().contains("Content-Length"),
            "expected Content-Length complaint, got: {err}"
        );
    }

    #[tokio::test]
    async fn read_body_too_large_errors() {
        // Lie about a 200 MiB body.
        let raw = b"Content-Length: 209715200\r\n\r\n";
        let mut r = make_cursor(raw);
        let err = read_message(&mut r).await.unwrap_err();
        assert!(err.to_string().contains("too large"), "got: {err}");
    }

    #[tokio::test]
    async fn notification_with_empty_result_field_parses() {
        // Some servers send "result": null on responses; ensure that roundtrips.
        let value = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 9,
            "result": null
        });
        let mut buf = Vec::new();
        write_message(&mut buf, &value).await.unwrap();
        let mut r = make_cursor(&buf);
        match read_message(&mut r).await.unwrap().unwrap() {
            Message::Response { id, result, error } => {
                assert_eq!(id, 9);
                assert!(result.is_null());
                assert!(error.is_none());
            }
            _ => panic!("expected Response"),
        }
    }
}
