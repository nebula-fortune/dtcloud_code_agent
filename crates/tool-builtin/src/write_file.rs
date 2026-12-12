//! `write_file` tool.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, writes over SSH via
/// `cat > path` with the content piped over the SSH channel's stdin (see
/// `remote_fs::execute_ssh_stdin`). This avoids `scp` (zero new deps) and
/// avoids embedding file content in the shell argv (which would break on
/// large files / shell metachars / NULs). Parent dirs pre-created via
/// `mkdir -p` in the same remote command.
pub struct WriteFile {
    remote: Option<Arc<RemoteTarget>>,
    /// 本会话工作根：相对路径解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<Arc<std::path::PathBuf>>,
}

impl WriteFile {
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

impl Default for WriteFile {
    fn default() -> Self {
        Self::new()
    }
}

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

        let bytes = args.content.len();

        //档B remote workspace: pipe content over SSH stdin to `cat > path`,
        // with `mkdir -p parent` prepended so destination dirs exist. We use
        // `execute_ssh_stdin` (not execute_ssh) so the content travels over
        // the channel's stdin rather than the argv — safe for NULs, large
        // files, and shell metachars without escaping contortions.
        if let Some(remote) = &self.remote {
            let parent = std::path::Path::new(&args.path)
                .parent()
                .and_then(|p| p.to_str())
                .unwrap_or(".");
            let cmd = format!(
                "mkdir -p {} && cat > {}",
                crate::remote_fs::shell_quote(parent),
                crate::remote_fs::shell_quote(&args.path),
            );
            let out =
                crate::remote_fs::execute_ssh_stdin(remote, &cmd, args.content.as_bytes()).await?;
            if out.contains("[exit code:") && !out.contains("[exit code: 0]") {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to write {}: {}",
                    args.path, out
                )));
            }
            return Ok(format!("Wrote {} bytes to {}", bytes, args.path));
            // NB: 远程文件不接 LSP 诊断（server 在本地）。
        }

        // 相对路径解析到本会话工作根；没有根时原样交给 fs（与改动前一致）。
        let target = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &args.path,
        );

        // Create parent directories.
        if let Some(parent) = target.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to create dirs for {}: {}",
                    args.path, e
                ))
            })?;
        }

        crate::fs_atomic::atomic_write(&target, args.content.as_bytes())
            .await
            .map_err(|e| {
                crate::fs_atomic::symlink_refusal(&args.path, &e).unwrap_or_else(|| {
                    dtcloud_code_core::error::CoreError::ToolError(format!(
                        "failed to write {}: {}",
                        args.path, e
                    ))
                })
            })?;

        let out = format!("Wrote {} bytes to {}", bytes, args.path);
        // LSP-in-write：写成功后拉诊断（新文件通常是骨架，干净则轻量确认）。
        Ok(crate::diag_feedback::attach_diagnostics(&args.path, out).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 两个会话各配一个工作根时，同名的相对路径**各写各的**，且不落到进程 cwd。
    ///
    /// 这是 worktree 隔离要保的不变量：并行两轮跑同一条 `write_file` 指令，结果必须
    /// 是两份独立文件。若哪个环节按 cwd 解析，第二个会话会覆盖第一个。
    #[tokio::test]
    async fn two_sessions_write_to_their_own_roots() {
        let base = std::env::temp_dir().join(format!("two-roots-{}", std::process::id()));
        let root_a = base.join("worktree-a");
        let root_b = base.join("worktree-b");
        std::fs::create_dir_all(&root_a).unwrap();
        std::fs::create_dir_all(&root_b).unwrap();

        WriteFile::new()
            .with_workspace_root(std::sync::Arc::new(root_a.clone()))
            .execute(serde_json::json!({ "path": "same.txt", "content": "from-a" }))
            .await
            .expect("session a write");
        WriteFile::new()
            .with_workspace_root(std::sync::Arc::new(root_b.clone()))
            .execute(serde_json::json!({ "path": "same.txt", "content": "from-b" }))
            .await
            .expect("session b write");

        assert_eq!(
            std::fs::read_to_string(root_a.join("same.txt")).unwrap(),
            "from-a",
            "会话 A 的文件被覆盖了"
        );
        assert_eq!(
            std::fs::read_to_string(root_b.join("same.txt")).unwrap(),
            "from-b"
        );

        let _ = std::fs::remove_dir_all(&base);
    }
    ///
    /// 与 read_file 的同名测试配对：写入侧若仍按 cwd 解析，并行会话会把改动落进
    /// 主仓库——那正是 worktree 隔离要防的事。
    #[tokio::test]
    async fn relative_path_writes_under_workspace_root() {
        let root = std::env::temp_dir().join(format!("rooted-write-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();

        WriteFile::new()
            .with_workspace_root(std::sync::Arc::new(root.clone()))
            .execute(serde_json::json!({ "path": "deep/new.txt", "content": "hi" }))
            .await
            .expect("write under root");

        // 关键断言：文件落在根下的深层目录（父目录自动创建），而不是 cwd。
        let written = root.join("deep/new.txt");
        assert!(written.exists(), "文件未落在工作根下: {written:?}");
        assert_eq!(std::fs::read_to_string(&written).unwrap(), "hi");

        let _ = std::fs::remove_dir_all(&root);
    }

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
        let out = WriteFile::new()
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
        WriteFile::new()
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
        let err = WriteFile::new()
            .execute(serde_json::json!({ "path": "/tmp/x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn metadata_smoke() {
        let tool = WriteFile::new();
        assert_eq!(tool.name(), "write_file");
        assert!(!tool.read_only());
    }

    /// S5 e2e（unix）：目标是 symlink → 沙箱拒绝文案（SandboxDenied），
    /// 穿透目标内容不动。Windows 无特权建不了 symlink，reparse 判定由
    /// fs_atomic 同分支代码承担。
    #[cfg(unix)]
    #[tokio::test]
    async fn write_to_symlink_is_sandbox_denied() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.txt");
        std::fs::write(&target, b"keep me").unwrap();
        let link = dir.path().join("alias.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let err = WriteFile::new()
            .execute(serde_json::json!({
                "path": link.to_str().unwrap(),
                "content": "evil",
            }))
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("Sandbox denied"), "{msg}");
        assert!(msg.contains("symlink"), "{msg}");
        assert_eq!(std::fs::read(&target).unwrap(), b"keep me");
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn default_is_local_only() {
        assert!(WriteFile::default().remote.is_none());
    }
}
