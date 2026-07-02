//! `edit_file` tool: replace an exact text fragment in a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct EditFile;

#[derive(Deserialize)]
struct Args {
    path: String,
    old_string: String,
    new_string: String,
    #[serde(default)]
    replace_all: bool,
}

#[async_trait]
impl Tool for EditFile {
    fn name(&self) -> &'static str {
        "edit_file"
    }

    fn description(&self) -> &'static str {
        "Replace an exact text fragment in a file. old_string must match exactly. Unless replace_all is true, old_string must be unique in the file."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to edit" },
                "old_string": { "type": "string", "description": "Exact text to find" },
                "new_string": { "type": "string", "description": "Replacement text" },
                "replace_all": { "type": "boolean", "description": "Replace all occurrences (default false)" }
            },
            "required": ["path", "old_string", "new_string"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let content = tokio::fs::read_to_string(&args.path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to read {}: {}",
                args.path, e
            ))
        })?;

        let count = content.matches(&args.old_string).count();
        if count == 0 {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "old_string not found in {}",
                args.path
            )));
        }
        if count > 1 && !args.replace_all {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "old_string found {} times in {}; set replace_all=true or make old_string unique",
                count, args.path
            )));
        }

        let new_content = if args.replace_all {
            content.replace(&args.old_string, &args.new_string)
        } else {
            content.replacen(&args.old_string, &args.new_string, 1)
        };

        tokio::fs::write(&args.path, &new_content)
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to write {}: {}",
                    args.path, e
                ))
            })?;

        Ok(format!("Replaced {} occurrence(s) in {}", count, args.path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-edit-{}-{}-{}",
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
    async fn edit_replaces_unique_string() {
        let path = unique_tmp_path("unique.txt");
        tokio::fs::write(&path, "hello world\nfoo bar\n")
            .await
            .unwrap();
        let out = EditFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_string": "world",
                "new_string": "rust",
            }))
            .await
            .unwrap();
        assert!(out.contains("Replaced 1 occurrence"), "got: {out}");
        let got = tokio::fs::read_to_string(&path).await.unwrap();
        assert_eq!(got, "hello rust\nfoo bar\n");
        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn edit_ambiguous_match_without_replace_all_errors() {
        let path = unique_tmp_path("ambig.txt");
        tokio::fs::write(&path, "foo foo foo\n").await.unwrap();
        let err = EditFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_string": "foo",
                "new_string": "bar",
            }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("found 3 times"), "got: {msg}");
        // File must remain unchanged on error.
        let got = tokio::fs::read_to_string(&path).await.unwrap();
        assert_eq!(got, "foo foo foo\n");
        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn edit_replace_all_replaces_every_occurrence() {
        let path = unique_tmp_path("all.txt");
        tokio::fs::write(&path, "foo foo foo\n").await.unwrap();
        let out = EditFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_string": "foo",
                "new_string": "bar",
                "replace_all": true,
            }))
            .await
            .unwrap();
        assert!(out.contains("Replaced 3 occurrence"), "got: {out}");
        let got = tokio::fs::read_to_string(&path).await.unwrap();
        assert_eq!(got, "bar bar bar\n");
        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn edit_old_string_not_found_errors() {
        let path = unique_tmp_path("missing.txt");
        tokio::fs::write(&path, "hello\n").await.unwrap();
        let err = EditFile
            .execute(serde_json::json!({
                "path": path.to_str().unwrap(),
                "old_string": "absent",
                "new_string": "x",
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not found"));
        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn edit_invalid_args_errors() {
        let err = EditFile
            .execute(serde_json::json!({ "path": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
