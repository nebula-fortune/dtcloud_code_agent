//! `move_file` tool: rename or move a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct MoveFile;

#[derive(Deserialize)]
struct Args {
    source: String,
    destination: String,
}

#[async_trait]
impl Tool for MoveFile {
    fn name(&self) -> &'static str {
        "move_file"
    }

    fn description(&self) -> &'static str {
        "Move or rename a file from source to destination. Creates destination parent directories if needed."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "source": { "type": "string", "description": "Source path" },
                "destination": { "type": "string", "description": "Destination path" }
            },
            "required": ["source", "destination"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Create destination parent dirs.
        if let Some(parent) = std::path::Path::new(&args.destination).parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to create dirs: {e}"
                ))
            })?;
        }

        tokio::fs::rename(&args.source, &args.destination)
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to move {} to {}: {}",
                    args.source, args.destination, e
                ))
            })?;

        Ok(format!("Moved {} to {}", args.source, args.destination))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-move-{}-{}-{}",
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
    async fn move_file_renames_file_and_creates_destination_parent() {
        let src = unique_tmp_path("src.txt");
        let dst = unique_tmp_path("nested/dest/renamed.txt");
        // Clean dst parent if exists from previous runs.
        let _ = tokio::fs::remove_dir_all(&dst.parent().unwrap()).await;

        tokio::fs::write(&src, "payload").await.unwrap();
        let out = MoveFile
            .execute(serde_json::json!({
                "source": src.to_str().unwrap(),
                "destination": dst.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("Moved"), "got: {out}");

        // Source must be gone.
        assert!(!tokio::fs::try_exists(&src).await.unwrap());
        // Destination must exist with same content.
        assert_eq!(tokio::fs::read_to_string(&dst).await.unwrap(), "payload");

        let _ = tokio::fs::remove_file(&dst).await;
        let _ = tokio::fs::remove_dir_all(&dst.parent().unwrap()).await;
    }

    #[tokio::test]
    async fn move_file_missing_source_errors() {
        let err = MoveFile
            .execute(serde_json::json!({
                "source": "/tmp/dtcloud-move-no-such-file-zzz",
                "destination": "/tmp/dtcloud-move-dst-zzz",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("failed to move"));
    }

    #[tokio::test]
    async fn move_file_invalid_args_errors() {
        let err = MoveFile
            .execute(serde_json::json!({ "source": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
