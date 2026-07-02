//! `write_file` tool.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct WriteFile;

#[derive(Deserialize)]
struct Args {
    path: String,
    content: String,
}

#[async_trait]
impl Tool for WriteFile {
    fn name(&self) -> &'static str {
        "write_file"
    }

    fn description(&self) -> &'static str {
        "Write content to a file. Creates the file and any parent directories if they don't exist. Overwrites if the file exists."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to write" },
                "content": { "type": "string", "description": "Content to write" }
            },
            "required": ["path", "content"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Create parent directories.
        if let Some(parent) = std::path::Path::new(&args.path).parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to create dirs for {}: {}",
                    args.path, e
                ))
            })?;
        }

        tokio::fs::write(&args.path, &args.content)
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to write {}: {}",
                    args.path, e
                ))
            })?;

        Ok(format!(
            "Wrote {} bytes to {}",
            args.content.len(),
            args.path
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-write-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[tokio::test]
    async fn write_creates_file_and_parent_dirs() {
        let path = unique_tmp_path("a/b/c.txt");
        // Ensure parent doesn't exist.
        let _ = tokio::fs::remove_dir_all(&path.parent().unwrap()).await;
        let out = WriteFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "content": "hello world",
            }))
            .await
            .unwrap();
        assert!(out.contains("Wrote 11 bytes"), "got: {out}");
        let read_back = tokio::fs::read_to_string(&path).await.unwrap();
        assert_eq!(read_back, "hello world");
        let _ = tokio::fs::remove_dir_all(&path.parent().unwrap()).await;
    }

    #[tokio::test]
    async fn write_overwrites_existing() {
        let path = unique_tmp_path("overwrite.txt");
        tokio::fs::write(&path, "first").await.unwrap();
        WriteFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "content": "second",
            }))
            .await
            .unwrap();
        let got = tokio::fs::read_to_string(&path).await.unwrap();
        assert_eq!(got, "second");
        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn write_invalid_args_returns_tool_error() {
        let err = WriteFile
            .execute(serde_json::json!({ "path": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn metadata_smoke() {
        assert_eq!(WriteFile.name(), "write_file");
        assert!(!WriteFile.read_only());
    }
}
