//! `change_dir`: switch the working directory for subsequent `bash` calls.
//!
//! 不再调用 `std::env::set_current_dir`：进程全局 cwd 是整进程共享的，
//! serve 多会话下任一会话的 `cd` 会让所有会话的相对路径基准互相漂移。
//! 改为把目录写进 registry 级共享 cell（[`SharedWorkdir`]），`bash` 工具
//! 在未显式传 `workdir` 时读取该 cell 作为子进程 cwd。其他文件工具
//! （read_file 等）的相对路径仍解析到进程 cwd，基准不再移动。
//!
//! 已知限制：serve 模式下 registry 跨会话共享，cell 亦跨会话可见；真正的
//! 按会话隔离需要 Tool trait 携带会话上下文（跨 crate 改动，留后续）。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

/// Registry 级共享的工作目录覆盖：`change_dir` 写、`bash` 读。
pub(crate) type SharedWorkdir = Arc<RwLock<Option<PathBuf>>>;

pub(crate) fn new_shared_workdir() -> SharedWorkdir {
    Arc::new(RwLock::new(None))
}

pub struct ChangeDir {
    shared: SharedWorkdir,
}

impl ChangeDir {
    #[must_use]
    pub fn new(shared: SharedWorkdir) -> Self {
        Self { shared }
    }
}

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
        "Change the working directory used by subsequent Bash tool calls (pass an explicit `workdir` to Bash to override). Does not move the process cwd; relative paths in file tools still resolve from the agent's startup directory."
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

        // Canonicalize so the stored override is absolute and independent of
        // whatever the process cwd happens to be later.
        let canon = path.canonicalize().map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to resolve '{}': {e}",
                args.path
            ))
        })?;

        let mut guard = self.shared.write().map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "workdir override lock poisoned: {e}"
            ))
        })?;
        *guard = Some(canon.clone());

        Ok(format!(
            "Working directory for subsequent Bash calls changed to: {} (process cwd unchanged)",
            canon.display()
        ))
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
    async fn change_dir_sets_override_without_moving_process_cwd() {
        let dir = unique_tmp_dir("ok");
        let original = std::env::current_dir().unwrap();

        let shared = new_shared_workdir();
        let out = ChangeDir::new(Arc::clone(&shared))
            .execute(serde_json::json!({ "path": dir.to_str().unwrap() }))
            .await
            .unwrap();
        assert!(out.contains("Working directory"), "got: {out}");

        // The override cell holds the canonicalized dir...
        let stored = shared.read().unwrap().clone();
        assert_eq!(stored, Some(dir.canonicalize().unwrap()));
        // ...and the process-global cwd never moved.
        assert_eq!(std::env::current_dir().unwrap(), original);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn change_dir_missing_path_errors() {
        let err = ChangeDir::new(new_shared_workdir())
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

        let err = ChangeDir::new(new_shared_workdir())
            .execute(serde_json::json!({ "path": p.to_str().unwrap() }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("is not a directory"));
        let _ = std::fs::remove_file(&p);
    }
}
