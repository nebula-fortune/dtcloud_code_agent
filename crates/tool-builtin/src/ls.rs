//! ls tool: list directory contents.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, lists the directory over
/// SSH (`ssh host 'ls -1p path'`) instead of `tokio::fs::read_dir`. `ls -p`
/// appends `/` to directory names so we can split them out without a second
/// round-trip — the local path uses `file_type().is_dir()` for the same split.
pub struct Ls {
    remote: Option<Arc<RemoteTarget>>,
}

impl Ls {
    #[must_use]
    pub fn new() -> Self {
        Self { remote: None }
    }

    #[must_use]
    pub fn with_remote(mut self, target: Arc<RemoteTarget>) -> Self {
        self.remote = Some(target);
        self
    }
}

impl Default for Ls {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    path: String,
}

#[async_trait]
impl Tool for Ls {
    fn name(&self) -> &'static str {
        "ls"
    }

    fn description(&self) -> &'static str {
        "List directory contents. Directories are marked with '/'."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory path to list" }
            },
            "required": ["path"]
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

        //档B remote workspace: `ls -1p` over SSH. `-1` forces one entry per line
        // (machine-parseable), `-p` appends `/` to directory names so we can
        // sort identically to the local path without a second round-trip for
        // file types. Output is already cleaned/sorted by remote_fs::execute_ssh.
        if let Some(remote) = &self.remote {
            let cmd = format!("ls -1p {}", crate::remote_fs::shell_quote(&args.path));
            let out = crate::remote_fs::execute_ssh(remote, &cmd).await?;
            // ls already sorts on most systems, but enforce a stable sort so
            // the LLM-facing output matches the local path's ordering.
            let mut lines: Vec<String> = out.lines().map(|l| l.to_string()).collect();
            lines.sort_unstable();
            // S6 出参预算：远程列表同样受 12 KiB 行预算保护。
            return Ok(dtcloud_code_core::output_budget::truncate_utf8_safe_lines(
                &lines.join("\n"),
            ));
        }

        let mut entries = tokio::fs::read_dir(&args.path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to list {}: {}",
                args.path, e
            ))
        })?;

        let mut result = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("read_dir error: {e}"))
        })? {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().await.is_ok_and(|ft| ft.is_dir());
            if is_dir {
                result.push(format!("{name}/"));
            } else {
                result.push(name);
            }
        }

        result.sort();
        // S6 出参预算：超大目录列表受 12 KiB 行预算保护（UTF-8 边界安全）。
        Ok(dtcloud_code_core::output_budget::truncate_utf8_safe_lines(
            &result.join("\n"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-ls-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[tokio::test]
    async fn ls_lists_files_and_dirs_with_slash_suffix() {
        let dir = unique_tmp_dir("list");
        std::fs::write(dir.join("a.txt"), "").unwrap();
        std::fs::write(dir.join("b.rs"), "").unwrap();
        std::fs::create_dir(dir.join("sub")).unwrap();

        let out = Ls::new()
            .execute(serde_json::json!({ "path": dir.to_str().unwrap() }))
            .await
            .unwrap();
        let lines: Vec<&str> = out.lines().collect();
        // Sorted: a.txt, b.rs, sub/
        assert_eq!(lines.len(), 3, "got: {out}");
        assert!(lines[0].ends_with("a.txt"));
        assert!(lines[1].ends_with("b.rs"));
        assert!(lines[2].ends_with("sub/"), "dirs must end with '/': {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ls_clips_oversized_listing() {
        // S6 出参预算：条目总字节超 12 KiB → 截断 + 尾标。
        let dir = unique_tmp_dir("budget");
        for i in 0..600 {
            let name = format!("entry-{i:04}-{}", "n".repeat(30));
            std::fs::write(dir.join(&name), "").unwrap();
        }
        let out = Ls::new()
            .execute(serde_json::json!({ "path": dir.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("[Preview clipped]"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ls_missing_dir_returns_tool_error() {
        let err = Ls::new()
            .execute(serde_json::json!({ "path": "/tmp/this-does-not-exist-zzz" }))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("failed to list") || err.to_string().contains("[exit code")
        );
    }

    #[tokio::test]
    async fn ls_invalid_args_errors() {
        let err = Ls::new()
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn default_is_local_only() {
        assert!(Ls::default().remote.is_none());
    }
}
