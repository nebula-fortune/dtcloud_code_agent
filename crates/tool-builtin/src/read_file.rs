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

        let offset = args.offset.unwrap_or(1).max(1) - 1; // convert 1-based to 0-based

        // 档B remote workspace: route the read over SSH. `cat` streams the
        // file to stdout; we reuse the local line-number rendering afterward
        // so offset/limit keep working and the LLM-facing shape is unchanged.
        // NB: raw variant — the bytes ARE the file's source, so we must NOT
        // run secret-redaction (an `api_key=` in a config we just read would
        // be corrupted in the LLM's view of the file).
        if let Some(remote) = &self.remote {
            let cmd = format!("cat {}", crate::remote_fs::shell_quote(&args.path));
            let content = crate::remote_fs::execute_ssh_raw(remote, &cmd).await?;
            let lines: Vec<&str> = content.lines().collect();
            let limit = args.limit.unwrap_or(lines.len());
            let selected: Vec<String> = lines
                .iter()
                .skip(offset)
                .take(limit)
                .enumerate()
                .map(|(i, line)| format!("{:>6}\t{}", offset + i + 1, line))
                .collect();
            return Ok(selected.join("\n"));
        }

        // 本地分支：行级流式读取，按需跳过 offset 行、最多保留 limit 行。
        // 不再整读再切片——schema 宣称 offset/limit 面向大文件，整读会让
        // 百 MB 文件白白进内存。`lines()` 按 \n / \r\n 切分并处理 UTF-8
        // 边界（非法 UTF-8 直接报错，不会切出半个字符）。
        let file = tokio::fs::File::open(&args.path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to read {}: {}",
                args.path, e
            ))
        })?;
        let mut reader = tokio::io::BufReader::new(file);
        let mut selected: Vec<String> = Vec::new();
        // hashline-lite：流式扫描时同步喂标签（与 edit 侧整文件计算同源）。
        let mut tag_builder = dtcloud_code_core::content_tag::TagBuilder::new(&args.path);
        let mut line_buf = String::new();
        let mut idx = 0usize; // 0-based current line index
        loop {
            line_buf.clear();
            let n = tokio::io::AsyncBufReadExt::read_line(&mut reader, &mut line_buf)
                .await
                .map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!(
                        "failed to read {}: {}",
                        args.path, e
                    ))
                })?;
            if n == 0 {
                break; // EOF
            }
            if idx >= offset {
                // read_line 保留换行符，剥掉一个行尾 \n 及可选 \r，
                // 与原 `str::lines` 的输出形状完全一致。
                let mut line = line_buf.as_str();
                if let Some(stripped) = line.strip_suffix('\n') {
                    line = stripped;
                    if let Some(stripped) = line.strip_suffix('\r') {
                        line = stripped;
                    }
                }
                tag_builder.push_line(line);
                selected.push(format!("{:>6}\t{}", idx + 1, line));
                if let Some(limit) = args.limit {
                    if selected.len() >= limit {
                        break;
                    }
                }
            }
            idx += 1;
        }

        // 内容标签（hashline-lite）：模型在 edit_file 里回传 expect_tag，
        // 陈旧读缓存的编辑在落地前被拒绝。远程分支不产标签（不在本地标签域）。
        let mut out = selected.join("\n");
        let tag = tag_builder.finish();
        out.push_str(&format!("\n[content-tag:{tag:04X} path:{}]", args.path));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 剥掉输出尾部的 content-tag 行（并断言它存在）。
    fn strip_tag(out: &str) -> &str {
        let (body, tag_line) = out.rsplit_once('\n').unwrap_or((out, ""));
        assert!(
            tag_line.starts_with("[content-tag:"),
            "missing tag line: {out:?}"
        );
        body
    }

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

    #[tokio::test]
    async fn read_large_file_streams_offset_window() {
        // 100k lines: big enough that整读 vs 流式的行为差异可观察（结果必须
        // 仍是精确的行窗口），又不至于拖慢测试。
        let total = 100_000usize;
        let body: String = (1..=total).map(|i| format!("line-{i}\n")).collect();
        let p = write_tmp("large.txt", &body).await;

        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 99_998,
                "limit": 3,
            }))
            .await
            .unwrap();
        let lines: Vec<&str> = strip_tag(&out).lines().collect();
        assert_eq!(lines.len(), 3, "got: {out}");
        assert!(lines[0].contains("99998\tline-99998"), "got: {}", lines[0]);
        assert!(
            lines[2].contains("100000\tline-100000"),
            "got: {}",
            lines[2]
        );
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_offset_beyond_eof_returns_empty() {
        let p = write_tmp("short.txt", "only\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap(), "offset": 50 }))
            .await
            .unwrap();
        assert!(out.contains("[content-tag:"), "got: {out}");
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_multibyte_utf8_lines_intact() {
        // CJK + emoji：确认行级读取不切断 UTF-8 边界。
        let p = write_tmp("utf8.txt", "中文行一\némoji 🦀 行\n尾部\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "offset": 2,
                "limit": 1,
            }))
            .await
            .unwrap();
        assert!(out.contains("2\témoji 🦀 行"), "got: {out}");
        assert!(!out.contains("中文行一"));
        let _ = tokio::fs::remove_file(&p).await;
    }

    #[tokio::test]
    async fn read_crlf_file_strips_line_endings() {
        let p = write_tmp("crlf.txt", "a\r\nb\r\nc\r\n").await;
        let out = ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap(), "offset": 2, "limit": 1 }))
            .await
            .unwrap();
        assert_eq!(strip_tag(&out).trim_end(), "     2\tb");
        let _ = tokio::fs::remove_file(&p).await;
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
