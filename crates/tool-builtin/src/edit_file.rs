//! `edit_file` tool: replace an exact text fragment in a file.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use dtcloud_code_core::tool_errors;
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
    /// 本会话工作根：相对路径解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<Arc<std::path::PathBuf>>,
}

impl EditFile {
    #[must_use]
    pub fn new() -> Self {
        Self {
            remote: None,
            workspace_root: None,
        }
    }

    /// 指定本会话工作根（缺省 = 按进程 cwd 解析，行为与改动前一致）。
    #[must_use]
    pub fn with_workspace_root(mut self, root: Arc<std::path::PathBuf>) -> Self {
        self.workspace_root = Some(root);
        self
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
        let args: Args = serde_json::from_value(args).map_err(|e| tool_errors::invalid_args(&e))?;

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
                return Err(tool_errors::not_found(
                    &args.path,
                    &args.old_string,
                    &content,
                ));
            }
            if count > 1 && !args.replace_all {
                return Err(tool_errors::ambiguous(
                    &args.path,
                    &args.old_string,
                    count,
                    &content,
                ));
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
                return Err(tool_errors::write_failure(&args.path, out));
            }
            return Ok(format!("Replaced {} occurrence(s) in {}", count, args.path));
        }

        // 相对路径解析到本会话工作根；没有根时原样交给 fs（与改动前一致）。
        // 注意：content-tag 仍用**原始参数**计算——read_file 记录 tag 时用的也是
        // 原始参数，两边必须同一口径，否则 rooted/非 rooted 会算出不同 tag。
        let target = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &args.path,
        );

        let content = tokio::fs::read_to_string(&target)
            .await
            .map_err(|e| tool_errors::read_failure(&args.path, &e))?;

        // hashline-lite 陈旧校验：expect_tag 来自模型最近一次 read_file 的输出尾部，
        // 与磁盘现状不符说明文件已变（并发编辑/后台格式化/lint），拒绝落地。
        // S3 恢复升级：错误回显当前 tag + old_string 在现文件中的 closest-match
        // 窗口，让模型能判断「目标文本是否仍在」并决定免重读重发还是先重读。
        if let Some(expect) = &args.expect_tag {
            let current = dtcloud_code_core::content_tag::file_tag(&args.path, &content);
            let expected =
                u32::from_str_radix(expect.trim_start_matches("0x").trim(), 16).unwrap_or(u32::MAX);
            if current != expected {
                return Err(tool_errors::stale_tag_recovery(
                    &args.path,
                    expect,
                    current,
                    Some(&args.old_string),
                    Some(&content),
                ));
            }
        }

        let count = content.matches(&args.old_string).count();
        if count == 0 {
            return Err(tool_errors::not_found(
                &args.path,
                &args.old_string,
                &content,
            ));
        }
        if count > 1 && !args.replace_all {
            return Err(tool_errors::ambiguous(
                &args.path,
                &args.old_string,
                count,
                &content,
            ));
        }

        let new_content = if args.replace_all {
            content.replace(&args.old_string, &args.new_string)
        } else {
            content.replacen(&args.old_string, &args.new_string, 1)
        };

        crate::fs_atomic::atomic_write(&target, new_content.as_bytes())
            .await
            .map_err(|e| {
                crate::fs_atomic::symlink_refusal(&args.path, &e)
                    .unwrap_or_else(|| tool_errors::write_failure(&args.path, &e))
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

// 教学式 not-found 文案（omp 风格）与 ambiguous 行号清单已收口到
// `dtcloud_code_core::tool_errors`（RFC batch8 S1）：文案逐字节稳定、
// 由 fixture harness 锁定，工具内不再手写错误文本。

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
