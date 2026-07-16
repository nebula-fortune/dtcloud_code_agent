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
}

impl Glob {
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

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());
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
}
