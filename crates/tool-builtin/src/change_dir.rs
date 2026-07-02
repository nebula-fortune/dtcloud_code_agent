//! `change_dir`: switch the agent's working directory.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct ChangeDir;

#[derive(Deserialize)]
struct Args {
    path: String,
}

#[async_trait]
impl Tool for ChangeDir {
    fn name(&self) -> &'static str {
        "change_dir"
    }
    fn description(&self) -> &'static str {
        "Change the working directory for subsequent tool calls. Updates the agent's workspace root."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Directory path to switch to" }
            },
            "required": ["path"]
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let path = std::path::Path::new(&args.path);
        if !path.exists() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "directory '{}' does not exist",
                args.path
            )));
        }
        if !path.is_dir() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "'{}' is not a directory",
                args.path
            )));
        }

        std::env::set_current_dir(path).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to change directory: {e}"
            ))
        })?;

        let cwd = std::env::current_dir()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        Ok(format!("Working directory changed to: {cwd}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-cd-{}-{}-{}",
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
    async fn change_dir_to_existing_directory_succeeds() {
        let dir = unique_tmp_dir("ok");
        let original = std::env::current_dir().unwrap();

        let out = ChangeDir
            .execute(serde_json::json!({ "path": dir.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("Working directory changed"), "got: {out}");
        assert_eq!(std::env::current_dir().unwrap(), dir);

        // Restore.
        let _ = std::env::set_current_dir(&original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn change_dir_missing_path_errors() {
        let err = ChangeDir
            .execute(serde_json::json!({ "path": "/tmp/dtcloud-cd-no-such-zzz" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("does not exist"));
    }

    #[tokio::test]
    async fn change_dir_file_path_errors() {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-cd-notdir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&p, "").unwrap();

        let err = ChangeDir
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("is not a directory"));
        let _ = std::fs::remove_file(&p);
    }
}
