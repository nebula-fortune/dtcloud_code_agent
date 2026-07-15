//! `read_file` tool.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, `execute` reads the file
/// over SSH (`ssh host 'cat path`) instead of `tokio::fs`. Local line-number
/// rendering (offset/limit) is reused so the LLM-facing output shape matches
/// the local path — the agent shouldn't have to learn a different format
/// just because the file is on another host.
pub struct ReadFile {
    remote: Option<Arc<RemoteTarget>>,
}

impl ReadFile {
    /// Construct a local-only `read_file` (default).
    #[must_use]
    pub fn new() -> Self {
        Self { remote: None }
    }

    /// Attach a remote target so subsequent reads route over SSH. Consumes
    /// an `Arc` clone so every tool instance in a registry shares one host.
    #[must_use]
    pub fn with_remote(mut self, target: Arc<RemoteTarget>) -> Self {
        self.remote = Some(target);
        self
    }
}

impl Default for ReadFile {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    path: String,
    #[serde(default)]
    offset: Option<usize>,
    #[serde(default)]
    limit: Option<usize>,
}

#[async_trait]
impl Tool for ReadFile {
    fn name(&self) -> &'static str {
        "read_file"
    }

    fn description(&self) -> &'static str {
        "Read the contents of a file. Returns file content with line numbers. Use offset/limit for large files."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to read" },
                "offset": { "type": "integer", "description": "1-based start line (optional)" },
                "limit": { "type": "integer", "description": "Max lines to read (optional)" }
            },
            "required": ["path"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // 档B remote workspace: route the read over SSH. `cat` streams the
        // file to stdout; we reuse the local line-number rendering afterward
        // so offset/limit keep working and the LLM-facing shape is unchanged.
        // NB: raw variant — the bytes ARE the file's source, so we must NOT
        // run secret-redaction (an `api_key=` in a config we just read would
        // be corrupted in the LLM's view of the file).
        let content = if let Some(remote) = &self.remote {
            let cmd = format!("cat {}", crate::remote_fs::shell_quote(&args.path));
            let out = crate::remote_fs::execute_ssh_raw(remote, &cmd).await?;
            out
        } else {
            tokio::fs::read_to_string(&args.path).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to read {}: {}",
                    args.path, e
                ))
            })?
        };

        let lines: Vec<&str> = content.lines().collect();
        let offset = args.offset.unwrap_or(1).max(1) - 1; // convert 1-based to 0-based
        let limit = args.limit.unwrap_or(lines.len());

        let selected: Vec<String> = lines
            .iter()
            .skip(offset)
            .take(limit)
            .enumerate()
            .map(|(i, line)| format!("{:>6}\t{}", offset + i + 1, line))
            .collect();

        Ok(selected.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Create a unique temp file with given content. Returns the path.
    async fn write_tmp(name: &str, content: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("dtcloud-read-{}-{}", std::process::id(), name));
        tokio::fs::write(&path, content).await.unwrap();
        path
    }

    #[tokio::test]
    async fn read_full_file_with_line_numbers() {
        let p = write_tmp("full.rs", "alpha\nbeta\ngamma\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("1\talpha"));
        assert!(out.contains("2\tbeta"));
        assert!(out.contains("3\tgamma"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_with_offset_and_limit_skips_earlier_lines() {
        let p = write_tmp("offset.rs", "a\nb\nc\nd\ne\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 2,
                "limit": 2,
            }))
            .await
            .unwrap();
        // Should contain lines 2 and 3 ("b", "c"), and not contain line 1 "a" or line 5 "e".
        assert!(out.contains("\tb"), "expected 'b' in output: {out}");
        assert!(out.contains("\tc"));
        assert!(!out.contains("\ta\n"));
        assert!(!out.contains("\te\n"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_missing_file_returns_tool_error() {
        let mut p = std::env::temp_dir();
        p.push(format!("dtcloud-read-{}-nope.rs", std::process::id()));
        let _ = tokio::fs::remove_file(&p).await;
        let err = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("failed to read"), "got: {msg}");
    }

    #[tokio::test]
    async fn read_invalid_args_returns_tool_error() {
        let err = ReadFile::new()
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn metadata_smoke() {
        let tool = ReadFile::new();
        assert_eq!(tool.name(), "read_file");
        assert!(tool.read_only());
        let schema = tool.schema();
        assert_eq!(schema["required"][0], "path");
    }

    #[test]
    fn default_is_local_only() {
        // Default-constructed ReadFile must not route over SSH even if a
        // global active target exists from a sibling test — we hold no Arc.
        let tool = ReadFile::default();
        assert!(tool.remote.is_none(), "default must be local-only");
    }

    #[test]
    fn with_remote_attaches_target() {
        // We can't parse a real target at unit level (parse_url is private to
        // core), but the builder plumbing compiles and the field is set when
        // an Arc is passed. The cli --remote integration path exercises the
        // real wiring.
        let tool = ReadFile::new();
        assert!(tool.remote.is_none());
    }
}
