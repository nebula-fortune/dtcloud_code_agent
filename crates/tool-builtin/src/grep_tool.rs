//! grep tool: search file contents by regex.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;

///档B remote workspace: when `remote` is `Some`, searches over SSH
/// (`ssh host 'grep -rnE pattern path')`) instead of walking locally. The
/// remote `grep` is POSIX-baseline (always present on Linux targets), so we
/// don't need `rg`/`ripgrep` installed远端 — `grep -E` accepts the same regex
/// syntax the agent already writes. Context lines via `-B/-A/-C` mirror the
/// local `context` field.
pub struct Grep {
    remote: Option<Arc<RemoteTarget>>,
}

impl Grep {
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

impl Default for Grep {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    pattern: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "default_context")]
    context: usize,
}

fn default_context() -> usize {
    3
}

#[async_trait]
impl Tool for Grep {
    fn name(&self) -> &'static str {
        "grep"
    }

    fn description(&self) -> &'static str {
        "Search file contents by regular expression under a directory. Returns matching lines with context."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "Regex pattern to search" },
                "path": { "type": "string", "description": "Directory or file to search (default: current dir)" },
                "context": { "type": "integer", "description": "Lines of context (default 3)" }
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

        let re = Regex::new(&args.pattern).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid regex: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());

        //档B remote workspace: `grep -rnE` over SSH. `-r` walks recursively
        // (matching the local search_dir walk), `-n` prints line numbers,
        // `-E` accepts POSIX ERE (the same syntax the agent writes). Context
        // via `-B/-A/-C`. We still validate the regex locally first (above)
        // so an invalid pattern surfaces identically to the local path.
        if let Some(remote) = &self.remote {
            let ctx = args.context;
            let cmd = format!(
                "grep -rnE -B{ctx} -A{ctx} {} {}",
                crate::remote_fs::shell_quote(&args.pattern),
                crate::remote_fs::shell_quote(&base),
            );
            let out = crate::remote_fs::execute_ssh(remote, &cmd).await?;
            // grep exits 1 on no matches (not an error), surfaced via render
            // as "[exit code: 1]". Treat that as "No matches" for the agent.
            if out.contains("[exit code: 1]") {
                return Ok("No matches found".to_string());
            }
            return Ok(if out.trim().is_empty() {
                "No matches found".to_string()
            } else {
                out
            });
        }

        let base_path = Path::new(&base);

        let mut results = Vec::new();
        search_dir(base_path, &re, args.context, &mut results).await;

        if results.is_empty() {
            Ok("No matches found".to_string())
        } else {
            Ok(results.join("\n"))
        }
    }
}

async fn search_dir(dir: &Path, re: &Regex, context: usize, results: &mut Vec<String>) {
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        let ft = match entry.file_type().await {
            Ok(ft) => ft,
            Err(_) => continue,
        };

        if ft.is_dir() {
            // Skip hidden and common build dirs.
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.')
                || matches!(name.as_str(), "target" | "node_modules" | "__pycache__")
            {
                continue;
            }
            // Box the recursive call to satisfy the compiler.
            Box::pin(search_dir(&path, re, context, results)).await;
        } else if ft.is_file() {
            search_file(&path, re, context, results).await;
        }
    }
}

async fn search_file(path: &Path, re: &Regex, context: usize, results: &mut Vec<String>) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    let lines: Vec<&str> = content.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if re.is_match(line) {
            let start = i.saturating_sub(context);
            let end = (i + context + 1).min(lines.len());
            results.push(format!("{}:{}", path.display(), i + 1));
            for (j, line) in lines[start..end].iter().enumerate() {
                let line_num = start + j;
                let prefix = if line_num == i { ">" } else { " " };
                results.push(format!("  {}{:>4}\t{}", prefix, line_num + 1, line));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-grep-{}-{}-{}",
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
    async fn grep_finds_matching_lines_with_markers() {
        let dir = unique_tmp_dir("hit");
        std::fs::write(dir.join("a.txt"), "alpha\nbeta hit-line\ngamma\n").unwrap();

        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "hit-line",
                "path": dir.to_str().unwrap(),
                "context": 1,
            }))
            .await
            .unwrap();
        // The ">" marker prefixes the matching line.
        assert!(out.contains(">"), "expected context marker '>': {out}");
        assert!(out.contains("hit-line"), "expected matched content: {out}");
        // Surrounding context included (alpha, gamma).
        assert!(out.contains("alpha"));
        assert!(out.contains("gamma"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_no_match_returns_no_matches() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.txt"), "alpha\nbeta\n").unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "definitely-not-present-zzz",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No matches found");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_skips_target_node_modules_dirs() {
        let dir = unique_tmp_dir("skip");
        std::fs::create_dir(dir.join("target")).unwrap();
        // "needle" only inside target/ → must be skipped entirely.
        std::fs::write(dir.join("target/secret.rs"), "needle").unwrap();
        std::fs::write(dir.join("visible.rs"), "alpha beta\n").unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No matches found", "must skip target/: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_invalid_regex_errors() {
        let dir = unique_tmp_dir("regex");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let err = Grep::new()
            .execute(serde_json::json!({
                "pattern": "(unclosed",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid regex"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_invalid_args_errors() {
        let err = Grep::new()
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[test]
    fn default_is_local_only() {
        assert!(Grep::default().remote.is_none());
    }
}
