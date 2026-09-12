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
    /// read_file 输出尾部的 [content-tag:XXXX]（hashline-lite 陈旧校验）。
    /// 提供时与磁盘现状不符 → 拒绝编辑，防止基于过期读缓存的写入。
    #[serde(default)]
    expect_tag: Option<String>,
}

#[async_trait]
impl Tool for EditFile {
    fn name(&self) -> &'static str {
        "edit_file"
    }

    fn description(&self) -> &'static str {
        "Replace an exact text fragment in a file. old_string must match exactly. Unless replace_all is true, old_string must be unique in the file. When your last read_file of this path ended with a content-tag trailer line, pass that 4-hex tag as expect_tag: the edit is rejected as stale if the file changed on disk since."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Path to the file to edit" },
                "old_string": { "type": "string", "description": "Exact text to find" },
                "new_string": { "type": "string", "description": "Replacement text" },
                "replace_all": { "type": "boolean", "description": "Replace all occurrences (default false)" },
                "expect_tag": { "type": "string", "description": "The [content-tag:XXXX] value from the tail of your most recent read_file of this path. Optional but recommended: detects stale reads (file changed on disk since you read it)." }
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

        // hashline-lite 陈旧校验：expect_tag 来自模型最近一次 read_file 的输出尾部，
        // 与磁盘现状不符说明文件已变（并发编辑/后台格式化/lint），拒绝落地。
        if let Some(expect) = &args.expect_tag {
            let current = dtcloud_code_core::content_tag::file_tag(&args.path, &content);
            let expected =
                u32::from_str_radix(expect.trim_start_matches("0x").trim(), 16).unwrap_or(u32::MAX);
            if current != expected {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "stale read detected: content-tag mismatch for {path} (expected {expect}, file now {current}). Recovery: re-read the file (read_file path={path}) and retry the edit with the new [content-tag:...] from its tail. The file changed since you last read it; editing on a stale view could corrupt concurrent changes.",
                    path = args.path,
                    expect = expect,
                    current = current,
                )));
            }
        }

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

        let out = format!("Replaced {} occurrence(s) in {}", count, args.path);
        // LSP-in-write：编辑成功后拉诊断，模型同轮看到编译错误自修复。
        Ok(crate::diag_feedback::attach_diagnostics(&args.path, out).await)
    }
}

#[cfg(test)]
mod tag_tests {
    use super::*;

    async fn write_tmp(name: &str, content: &str) -> std::path::PathBuf {
        let mut path = std::env::temp_dir();
        path.push(format!("dtcloud-edit-tag-{}-{}", std::process::id(), name));
        std::fs::write(&path, content).unwrap();
        path
    }

    #[tokio::test]
    async fn stale_tag_rejects_edit() {
        let p = write_tmp("stale.txt", "v1 content\n").await;
        // 读 v1 后文件被并发改成 v2：旧标签失配 → 拒绝。
        std::fs::write(&p, "v2 content\n").unwrap();
        let err = EditFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "old_string": "v2 content",
                "new_string": "v3",
                "expect_tag": "0001",
            }))
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("stale read detected"),
            "got: {err}"
        );
        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn fresh_tag_allows_edit() {
        let p = write_tmp("fresh.txt", "alpha\nbeta\n").await;
        // 用 read_file 算真实标签，再带同标签编辑 → 成功。
        let read_out = crate::read_file::ReadFile::new()
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap();
        let tag_line = read_out.lines().last().unwrap();
        let tag = tag_line
            .strip_prefix("[content-tag:")
            .and_then(|r| r.split(' ').next())
            .unwrap();
        let out = EditFile::new()
            .execute(serde_json::json!({
                "path": p.to_str().unwrap(),
                "old_string": "beta",
                "new_string": "gamma",
                "expect_tag": tag,
            }))
            .await
            .unwrap();
        assert!(out.contains("1 occurrence"));
        let _ = std::fs::remove_file(&p);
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
