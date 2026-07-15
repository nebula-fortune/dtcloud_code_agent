//! `move_file` tool: rename or move a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, moves over SSH
/// (`ssh host 'mkdir -p parent && mv src dst'`) instead of `tokio::fs::rename`.
/// We pre-create the destination parent dir remotely (mirroring the local
/// `create_dir_all` behavior) then `mv` — both in one SSH round-trip via
/// `&&` so a missing source still surfaces `mv`'s error.
pub struct MoveFile {
    remote: Option<Arc<RemoteTarget>>,
}

impl MoveFile {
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

impl Default for MoveFile {
    fn default() -> Self {
        Self::new()
    }
}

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

        //档B remote workspace: `mkdir -p parent && mv src dst` over SSH. We
        // pre-create destination parent dir remotely (mirroring local
        // `create_dir_all`), then `mv`. `&&` chains so a missing source
        // surfaces `mv`'s error (exit 1) rather than silently succeeding.
        if let Some(remote) = &self.remote {
            let parent = std::path::Path::new(&args.destination)
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or(".");
            let cmd = format!(
                "mkdir -p {} && mv {} {}",
                crate::remote_fs::shell_quote(parent),
                crate::remote_fs::shell_quote(&args.source),
                crate::remote_fs::shell_quote(&args.destination),
            );
            let out = crate::remote_fs::execute_ssh(remote, &cmd).await?;
            // mv success is silent; a non-empty output means an error surfaced
            // by render (e.g. "[exit code: 1]" for missing source).
            if out.contains("[exit code:") && !out.contains("[exit code: 0]") {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to move {} to {}: {}",
                    args.source, args.destination, out
                )));
            }
            return Ok(format!("Moved {} to {}", args.source, args.destination));
        }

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
        let out = MoveFile::new()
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
        let err = MoveFile::new()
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
        let err = MoveFile::new()
            .execute(serde_json::json!({ "source": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn default_is_local_only() {
        assert!(MoveFile::default().remote.is_none());
    }
}
