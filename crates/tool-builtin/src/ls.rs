//! ls tool: list directory contents.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct Ls;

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

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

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
        Ok(result.join("\n"))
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

        let out = Ls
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
    async fn ls_missing_dir_returns_tool_error() {
        let err = Ls
            .execute(serde_json::json!({ "path": "/tmp/this-does-not-exist-zzz" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed to list"));
    }

    #[tokio::test]
    async fn ls_invalid_args_errors() {
        let err = Ls
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
