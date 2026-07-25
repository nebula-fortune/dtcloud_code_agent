//! Shared low-level SSE line buffering for provider streaming parsers.
//!
//! Both LLM providers (OpenAI-compatible and Anthropic) receive an SSE
//! response from `reqwest` as a raw byte stream and must reassemble it into
//! complete, UTF-8-valid text lines before doing any `data:`/event parsing.
//! That byte buffering + `\n` splitting + CR stripping + UTF-8 fallback logic
//! is identical across providers and lives here; the per-provider event
//! interpretation (`data:` prefix, `[DONE]`, typed events, tool-call
//! accumulation, …) stays in each provider's streaming module.

use crate::error::{CoreError, Result};
use futures::stream::{self, Stream, StreamExt};
use std::pin::Pin;

/// Reassemble a raw HTTP byte stream into complete SSE text lines.
///
/// Reads chunks from `body`, accumulates them in a buffer, and emits one
/// [`String`] per complete line (delimited by `\n`). A trailing `\r` (CRLF)
/// is stripped and the line is [`trim`]med before emission, so a multi-byte
/// UTF-8 character split across two network chunks is never lossy-decoded:
/// decoding happens only on a full line. A line that is still not valid UTF-8
/// is warned about and skipped (nothing is emitted for it), matching prior
/// per-provider behaviour.
///
/// Stream read errors are mapped to [`CoreError::ProviderError`] with the
/// prefix `"stream error: "` and yielded as `Err` exactly once, after which
/// the stream ends — so the caller can surface the error (and stop) rather
/// than silently truncating the response.
///
/// The **raw** trimmed line is yielded verbatim — blank lines, `:` comment
/// lines, `event:` lines, etc. are all passed through unchanged; filtering
/// those is the caller's job (it differs per provider). This function unifies
/// only the "produce text lines from a byte stream" layer.
///
/// [`trim`]: str::trim
// Returns a boxed `Pin<Box<dyn Stream + Send>>` (rather than `impl Stream`) so
// the result is unconditionally `Unpin` — callers can drive it with
// `StreamExt::next` (which requires `Self: Unpin`) inside the streaming task,
// and the task itself needs the future to be `Send`. A single heap allocation
// per response is negligible next to network I/O.
pub fn sse_line_stream<S, B, E>(body: S) -> Pin<Box<dyn Stream<Item = Result<String>> + Send>>
where
    S: Stream<Item = std::result::Result<B, E>> + Send + Unpin + 'static,
    B: AsRef<[u8]> + Send + 'static,
    E: std::fmt::Display + Send + 'static,
{
    /// Unfold state: either still pulling/decoding, or finished after an error.
    ///
    /// `Done` exists so a yielded stream error terminates the stream on the
    /// next poll (rather than re-polling the underlying stream and possibly
    /// emitting a second error).
    enum State<S> {
        Live(S, Vec<u8>),
        Done,
    }

    Box::pin(stream::unfold(
        State::Live(body, Vec::with_capacity(4096)),
        |state| async move {
            let (mut inner, mut buf) = match state {
                State::Live(inner, buf) => (inner, buf),
                State::Done => return None,
            };
            loop {
                // Emit every complete line currently buffered.
                if let Some(nl) = buf.iter().position(|&b| b == b'\n') {
                    // The line is bytes [0..nl]; strip a trailing CR if present.
                    let line_end = if nl > 0 && buf[nl - 1] == b'\r' {
                        nl - 1
                    } else {
                        nl
                    };
                    // Drain the line (including the `\n`) into an owned Vec,
                    // then directly turn it into a `String` (consumes the Vec,
                    // no copy) and trim. This is **one** allocation per line
                    // instead of the previous two (`Vec<u8>` + trimmed
                    // `String::from(&str)`). For a 10 K-token LLM response
                    // that's ~50 lines × ~200 bytes — a measurable saving on
                    // the streaming hot path.
                    let mut line_bytes: Vec<u8> = buf.drain(..=nl).collect();
                    // Truncate the trailing CR we already detected so the
                    // emitted line doesn't include it.
                    line_bytes.truncate(line_end);
                    let line = match String::from_utf8(line_bytes) {
                        Ok(s) => s.trim().to_string(),
                        Err(e) => {
                            // A line that isn't valid UTF-8 shouldn't happen for
                            // SSE; skip it rather than aborting the whole stream.
                            tracing::warn!(len = e.as_bytes().len(), "skipping non-utf8 SSE line");
                            continue;
                        }
                    };
                    return Some((Ok(line), State::Live(inner, buf)));
                }

                // No complete line buffered — pull the next network chunk.
                match inner.next().await {
                    Some(Ok(bytes)) => buf.extend_from_slice(bytes.as_ref()),
                    Some(Err(e)) => {
                        return Some((
                            Err(CoreError::ProviderError(format!("stream error: {e}"))),
                            State::Done,
                        ));
                    }
                    None => return None,
                }
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream::{self, StreamExt};
    use std::io;

    /// Feed `chunks` (as Ok byte slices) through [`sse_line_stream`] and
    /// collect the resulting items.
    async fn run(chunks: Vec<&'static [u8]>) -> Vec<Result<String>> {
        let src = stream::iter(chunks.into_iter().map(Ok::<_, io::Error>));
        sse_line_stream(src).collect::<Vec<_>>().await
    }

    #[tokio::test]
    async fn splits_on_newline() {
        let out = run(vec![b"data: {\"a\"}\ndata: {\"b\"}\n"]).await;
        let lines: Vec<_> = out.into_iter().map(|r| r.unwrap()).collect();
        assert_eq!(lines, vec!["data: {\"a\"}", "data: {\"b\"}"]);
    }

    #[tokio::test]
    async fn assembles_a_line_split_across_chunks() {
        // A line fragmented across two network chunks is reassembled into one.
        let out = run(vec![b"dat", b"a: 1", b"23\n"]).await;
        let lines: Vec<_> = out.into_iter().map(|r| r.unwrap()).collect();
        assert_eq!(lines, vec!["data: 123"]);
    }

    #[tokio::test]
    async fn strips_trailing_cr() {
        let out = run(vec![b"data: x\r\n"]).await;
        assert_eq!(out[0].as_ref().unwrap(), "data: x");
    }

    #[tokio::test]
    async fn keeps_blank_lines_verbatim() {
        // Blank lines (SSE event delimiters) are yielded as "" — the caller
        // decides whether to skip them. Two consecutive `\n` → one blank line.
        let out = run(vec![b"a\n\nb\n"]).await;
        let lines: Vec<_> = out.into_iter().map(|r| r.unwrap()).collect();
        assert_eq!(lines, vec!["a", "", "b"]);
    }

    #[tokio::test]
    async fn reassembles_multibyte_char_split_across_chunks() {
        // '€' = U+20AC = E2 82 AC. Split across chunks it must NOT be
        // lossy-decoded into U+FFFD — decoding happens on the full line.
        let out = run(vec![b"hi \xe2\x82", b"\xac!\n"]).await;
        assert_eq!(out[0].as_ref().unwrap(), "hi €!");
    }

    #[tokio::test]
    async fn skips_non_utf8_line_with_warning() {
        // An invalid-UTF-8 line is skipped; surrounding valid lines survive.
        let out = run(vec![b"\xff\xfe\nkeep\n"]).await;
        let lines: Vec<_> = out.into_iter().map(|r| r.unwrap()).collect();
        assert_eq!(lines, vec!["keep"]);
    }

    #[tokio::test]
    async fn yields_stream_error_once_then_ends() {
        let src = stream::iter(vec![
            Ok::<_, io::Error>(b"a\n".as_ref()),
            Err(io::Error::other("boom")),
            Ok(b"never\n".as_ref()),
        ]);
        let out: Vec<_> = sse_line_stream(src).collect().await;
        // First the valid line, then exactly one mapped error, then end.
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].as_ref().unwrap(), "a");
        match &out[1] {
            Err(CoreError::ProviderError(msg)) => {
                assert!(msg.starts_with("stream error: "), "got: {msg}");
                assert!(msg.contains("boom"));
            }
            other => panic!("expected ProviderError, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn empty_stream_yields_nothing() {
        let out = run(vec![]).await;
        assert!(out.is_empty());
    }
}
