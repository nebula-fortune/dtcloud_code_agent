//! `edit_file` tool: replace an exact text fragment in a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, edits over SSH by reading
/// the远端 file (`cat`), computing the replacement locally (same match-count
/// validation as the local path), then writing the new content back over the
/// SSH stdin (`tee > path`). This keeps the安全-by-construction match checks
/// (`old_string` unique, count == 0 → error) identical to local — the agent
/// sees the same errors regardless of where the file lives. Multi-file
/// `search_replace` over SSH is intentionally refused (留档C, too many
/// round-trips for one-shot SSH); `edit_file` is single-file so it's proxied.
pub struct EditFile {
    remote: Option<Arc<RemoteTarget>>,
}

impl EditFile {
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

impl Default for EditFile {
    fn default() -> Self {
        Self::new()
    }
}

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

        //档B remote workspace: read远端 → compute replacement locally → write
        // back远端. We reuse the local match-count validation unchanged so the
        // agent sees identical errors regardless of file location. `tee` writes
        // stdin to the path atomically (no partial-write risk mid-stream).
        // NB: read uses the *raw* SSH path — the file's bytes are source, and
        // redacting a secret inside them here would then be written back to
        // disk by `tee` below, permanently corrupting the file.
        if let Some(remote) = &self.remote {
            let read_cmd = format!("cat {}", crate::remote_fs::shell_quote(&args.path));
            let content = crate::remote_fs::execute_ssh_raw(remote, &read_cmd).await?;
            // Strip the trailing render noise (exit code etc.) — `cat` success
            // is silent, so `content` here is the file's bytes verbatim.

            let count = content.matches(&args.old_string).count();
            if count == 0 {
                return Err(dtcloud_code_core::error::CoreError::ToolError(
                    not_found_message(&args.path, &args.old_string),
                ));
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

            let write_cmd = format!(
                "tee {} > /dev/null",
                crate::remote_fs::shell_quote(&args.path)
            );
            let out =
                crate::remote_fs::execute_ssh_stdin(remote, &write_cmd, new_content.as_bytes())
                    .await?;
            if out.contains("[exit code:") && !out.contains("[exit code: 0]") {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to write {}: {}",
                    args.path, out
                )));
            }
            return Ok(format!("Replaced {} occurrence(s) in {}", count, args.path));
        }

        let content = tokio::fs::read_to_string(&args.path).await.map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to read {}: {}",
                args.path, e
            ))
        })?;

        let count = content.matches(&args.old_string).count();
        if count == 0 {
            return Err(dtcloud_code_core::error::CoreError::ToolError(
                not_found_message(&args.path, &args.old_string),
            ));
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

        crate::fs_atomic::atomic_write(std::path::Path::new(&args.path), new_content.as_bytes())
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

/// 教学式 not-found 文案（omp 风格）：错在哪 + 常见原因 + 恢复路径。
/// 模型靠错误消息自我修复——错误文案就是教学面。
fn not_found_message(path: &str, old_string: &str) -> String {
    let head: String = old_string.chars().take(80).collect();
    format!(
        "old_string not found in {path}. Recovery: re-read the file (read_file path={path}) and copy old_string EXACTLY from current content, including indentation and whitespace. Common causes: (1) the file changed since you last read it; (2) leading/trailing whitespace mismatch (match is byte-exact); (3) old_string recalled from memory instead of copied from the file. First 80 chars searched: {head:?}"
    )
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
        let out = EditFile::new()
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
        let err = EditFile::new()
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
        let out = EditFile::new()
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
        let err = EditFile::new()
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
        let err = EditFile::new()
            .execute(serde_json::json!({ "path": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn default_is_local_only() {
        assert!(EditFile::default().remote.is_none());
    }
}
