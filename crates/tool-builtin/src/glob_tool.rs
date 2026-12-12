//! glob tool: find files by glob pattern.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, globs over SSH
/// (`ssh host 'find base -name pattern'`) instead of the local `glob` crate.
/// `find -name` accepts the same `*` / `?` / `[...]` metachars the agent
/// already uses, so no pattern translation is needed. `**` (cross-directory)
/// is handled by `find` walking recursively by default.
pub struct Glob {
    remote: Option<Arc<RemoteTarget>>,
    /// 本会话工作根：相对 base 解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<Arc<std::path::PathBuf>>,
}

impl Glob {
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

impl Default for Glob {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    pattern: String,
    #[serde(default)]
    path: Option<String>,
}

#[async_trait]
impl Tool for Glob {
    fn name(&self) -> &'static str {
        "glob"
    }

    fn description(&self) -> &'static str {
        "Find files by glob pattern (e.g. '**/*.rs', 'src/**/*.ts'). ** crosses directories, * does not."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Glob pattern" },
                "path": { "type": "string", "description": "Base directory (default: current dir)" }
            },
            "required": ["pattern"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());

        // 与 grep 同策略：拒绝把 glob 锚在文件系统根上（详见 util::paths）。
        if let Some(reason) = dtcloud_code_core::util::filesystem_root_scope_rejection(&base) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(reason));
        }
        // 相对 base 解析到本会话工作根；没有根时原样（行为与改动前一致）。
        let base = dtcloud_code_core::util::resolve_in_root(
            self.workspace_root.as_deref().map(|p| p.as_path()),
            &base,
        )
        .display()
        .to_string();
        let pattern = args.pattern;

        //档B remote workspace: `find base -name pattern`. `find` walks recursively
        // (matching `**` semantics) and `-name` accepts the same glob metachars
        // the agent already writes. We quote both args for spaces/metachars.
        if let Some(remote) = &self.remote {
            let cmd = format!(
                "find {} -name {}",
                crate::remote_fs::shell_quote(&base),
                crate::remote_fs::shell_quote(&pattern),
            );
            let out = crate::remote_fs::execute_ssh(remote, &cmd).await?;
            // find prints paths verbatim; an empty result means no matches.
            return Ok(if out.trim().is_empty() {
                "No files found".to_string()
            } else {
                out
            });
        }

        //本地分支: 以 `base` 作为 glob 根，用 `Path::join` 跨平台拼接
        // pattern。base 与 pattern 都是 UTF-8 String，join 后 to_str 必为 Some。
        let full_pattern = std::path::Path::new(&base)
            .join(&pattern)
            .to_str()
            .unwrap_or("")
            .to_string();

        // 逃逸防护的锚点：glob 的 `**` 会跟随符号链接、pattern 里的 `..`
        // 可爬出 base，两者都让结果落到 base 之外。相对 pattern 时把 base
        // canonicalize 成绝对真实路径，随后逐条 canonicalize 结果做前缀检查。
        // 绝对 pattern 时 `Path::join` 本就忽略 base（无 base 可守），保持
        // 旧行为不做锚点过滤。base 不存在时 glob 也匹配不到文件，直接返回空。
        let anchor: Option<std::path::PathBuf> = if std::path::Path::new(&pattern).is_absolute() {
            None
        } else {
            match std::path::Path::new(&base).canonicalize() {
                Ok(b) => Some(b),
                Err(_) => return Ok("No files found".to_string()),
            }
        };

        // glob crate 的目录遍历是同步阻塞的，大仓库可秒级卡住 tokio worker。
        // 放进 spawn_blocking 让它跑在阻塞线程池里，不拖住异步运行时。
        let paths: Vec<String> = match tokio::task::spawn_blocking(move || {
            glob::glob_with(
                &full_pattern,
                glob::MatchOptions {
                    case_sensitive: true,
                    require_literal_separator: false,
                    require_literal_leading_dot: false,
                },
            )
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("invalid glob pattern: {e}"))
            })
            .map(|iter| {
                iter.filter_map(std::result::Result::ok)
                    // 逐条过沙箱锚点：canonicalize 解析符号链接与 `..`，
                    // 逃出 anchor 的结果（含解析失败的悬空链接）丢弃。
                    .filter(|p| match &anchor {
                        Some(base) => p
                            .canonicalize()
                            .map(|c| c.starts_with(base))
                            .unwrap_or(false),
                        None => true,
                    })
                    .map(|p| p.display().to_string())
                    .collect::<Vec<String>>()
            })
        })
        .await
        {
            Ok(Ok(paths)) => paths,
            Ok(Err(e)) => return Err(e),
            Err(e) => {
                return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                    "glob task failed: {e}"
                )))
            }
        };

        if paths.is_empty() {
            Ok("No files found".to_string())
        } else {
            Ok(paths.join("\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-glob-{}-{}-{}",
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

    /// 与 grep 同策略：锚在文件系统根上的 glob 一律拒绝。
    #[tokio::test]
    async fn glob_rejects_filesystem_root_scope() {
        let err = Glob::new()
            .execute(serde_json::json!({ "pattern": "*.rs", "path": "/" }))
            .await
            .expect_err("root scope must be rejected");
        assert!(err.to_string().contains("filesystem root"), "got: {err}");
    }

    #[tokio::test]
    async fn glob_matches_extension_under_base() {
        let dir = unique_tmp_dir("ext");
        std::fs::write(dir.join("a.rs"), "").unwrap();
        std::fs::write(dir.join("b.rs"), "").unwrap();
        std::fs::write(dir.join("c.txt"), "").unwrap();
        let pattern = format!("{}/*.rs", dir.to_str().unwrap());
        let out = Glob::new()
            .execute(serde_json::json!({ "pattern": pattern }))
            .await
            .unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "got: {out}");
        assert!(out.contains("a.rs"));
        assert!(out.contains("b.rs"));
        assert!(!out.contains("c.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn glob_no_match_returns_no_files() {
        let out = Glob::new()
            .execute(serde_json::json!({
                "pattern": "/tmp/dtcloud-glob-definitely-no-match-zzzz/*.xyz"
            }))
            .await
            .unwrap();
        assert_eq!(out, "No files found");
    }

    #[tokio::test]
    async fn glob_invalid_args_errors() {
        let err = Glob::new()
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn default_is_local_only() {
        assert!(Glob::default().remote.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn glob_does_not_escape_base_via_symlink() {
        // outside/ holds the "secret"; base/ contains a symlink to outside/.
        // `**` must not surface outside.txt through the symlink.
        let root = unique_tmp_dir("escape");
        let base = root.join("base");
        let outside = root.join("outside");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("outside.txt"), "secret").unwrap();
        std::fs::write(base.join("inside.txt"), "ok").unwrap();
        std::os::unix::fs::symlink(&outside, base.join("link")).unwrap();

        let out = Glob::new()
            .execute(serde_json::json!({
                "pattern": "**/*.txt",
                "path": base.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("inside.txt"), "got: {out}");
        assert!(
            !out.contains("outside.txt"),
            "symlink escape must be filtered: {out}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn glob_dotdot_pattern_cannot_escape_base() {
        let root = unique_tmp_dir("dotdot");
        let base = root.join("base");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(root.join("outside.txt"), "secret").unwrap();
        std::fs::write(base.join("inside.txt"), "ok").unwrap();

        let out = Glob::new()
            .execute(serde_json::json!({
                "pattern": "../*.txt",
                "path": base.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No files found", "got: {out}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
