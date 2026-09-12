//! grep tool: search file contents by regex.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// Match blocks (one matching line + its context) before the search is cut
/// short. A common pattern (`fn`, `use `) otherwise produces tens of MB.
const MAX_RESULTS: usize = 200;
/// Files scanned before the walk is cut short (bounds worst-case latency).
const MAX_FILES: usize = 10_000;
/// Directory recursion depth limit (defence against pathological trees and
/// symlink loops; `tokio::fs` metadata follows symlinks).
const MAX_DEPTH: usize = 24;
/// Per-file read cap: each file is read whole into memory, so skip anything
/// beyond this size instead of buffering a huge generated/binary-adjacent file.
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

///档B remote workspace: when `remote` is `Some`, searches over SSH
/// (`ssh host 'grep -rnE pattern path')`) instead of walking locally. The
/// remote `grep` is POSIX-baseline (always present on Linux targets), so we
/// don't need `rg`/`ripgrep` installed远端 — `grep -E` accepts the same regex
/// syntax the agent already writes. Context lines via `-B/-A/-C` mirror the
/// local `context` field.
pub struct Grep {
    remote: Option<Arc<RemoteTarget>>,
    cancel: CancellationToken,
}

impl Grep {
    #[must_use]
    pub fn new() -> Self {
        Self {
            remote: None,
            cancel: CancellationToken::new(),
        }
    }

    #[must_use]
    pub fn with_remote(mut self, target: Arc<RemoteTarget>) -> Self {
        self.remote = Some(target);
        self
    }

    /// Attach a cancellation token; the directory walk checks it between
    /// entries so a cancelled turn stops the search instead of walking the
    /// whole tree.
    // Tool trait 的 execute 目前没有 CancellationToken 通道（跨 crate 改动，
    // 留后续），调用方接线前该方法仅被测试使用。
    #[allow(dead_code)]
    #[must_use]
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = cancel;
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

    fn parallel_safe(&self) -> bool {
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

        let mut state = SearchState::default();
        search_dir(base_path, 0, &re, args.context, &self.cancel, &mut state).await;

        let mut out = if state.results.is_empty() {
            "No matches found".to_string()
        } else {
            state.results.join("\n")
        };
        if let Some(reason) = state.truncated {
            out.push_str(&format!(
                "\n[truncated: {reason} — results may be incomplete]"
            ));
        }
        Ok(out)
    }
}

#[derive(Default)]
struct SearchState {
    results: Vec<String>,
    matches: usize,
    files: usize,
    /// Set on the first cut-off (limit hit or cancellation); later cut-offs
    /// keep the original reason so the note stays stable.
    truncated: Option<String>,
}

impl SearchState {
    fn cut_off(&mut self, reason: String) {
        if self.truncated.is_none() {
            self.truncated = Some(reason);
        }
    }

    fn stopped(&self) -> bool {
        self.truncated.is_some()
    }
}

async fn search_dir(
    dir: &Path,
    depth: usize,
    re: &Regex,
    context: usize,
    cancel: &CancellationToken,
    state: &mut SearchState,
) {
    if cancel.is_cancelled() {
        state.cut_off("search cancelled".to_string());
        return;
    }
    if state.stopped() {
        return;
    }
    if depth > MAX_DEPTH {
        state.cut_off(format!("max depth {MAX_DEPTH} reached"));
        return;
    }

    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        if cancel.is_cancelled() {
            state.cut_off("search cancelled".to_string());
            return;
        }
        if state.stopped() {
            return;
        }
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
            Box::pin(search_dir(&path, depth + 1, re, context, cancel, state)).await;
        } else if ft.is_file() {
            state.files += 1;
            if state.files > MAX_FILES {
                state.cut_off(format!("scanned {MAX_FILES} files"));
                return;
            }
            search_file(&path, re, context, state).await;
        }
    }
}

async fn search_file(path: &Path, re: &Regex, context: usize, state: &mut SearchState) {
    // Whole-file read is bounded by MAX_FILE_BYTES so a huge generated file
    // can't blow up memory.
    match tokio::fs::metadata(path).await {
        Ok(md) if md.len() > MAX_FILE_BYTES => return,
        Err(_) => return,
        _ => {}
    }
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    let lines: Vec<&str> = content.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if state.matches >= MAX_RESULTS {
            state.cut_off(format!("hit {MAX_RESULTS} matches"));
            return;
        }
        if re.is_match(line) {
            state.matches += 1;
            let start = i.saturating_sub(context);
            let end = (i + context + 1).min(lines.len());
            state.results.push(format!("{}:{}", path.display(), i + 1));
            for (j, line) in lines[start..end].iter().enumerate() {
                let line_num = start + j;
                let prefix = if line_num == i { ">" } else { " " };
                state
                    .results
                    .push(format!("  {}{:>4}\t{}", prefix, line_num + 1, line));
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

    #[tokio::test]
    async fn grep_truncates_after_max_results_and_notes_it() {
        let dir = unique_tmp_dir("trunc");
        // MAX_RESULTS matching lines in one file, context 0.
        let body: String = (0..(MAX_RESULTS + 50))
            .map(|i| format!("needle-{i}\n"))
            .collect();
        std::fs::write(dir.join("big.txt"), body).unwrap();

        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        assert!(
            out.contains("[truncated:"),
            "expected truncation note: {out}"
        );
        assert!(
            out.contains(&format!("hit {MAX_RESULTS} matches")),
            "expected match-cap reason: {out}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_stops_beyond_max_depth() {
        let dir = unique_tmp_dir("deep");
        // Nest deeper than MAX_DEPTH; the needle lives below the cut-off.
        let mut deep = dir.clone();
        for i in 0..(MAX_DEPTH + 3) {
            deep.push(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("needle.txt"), "needle\n").unwrap();

        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        assert!(
            !out.contains("needle.txt"),
            "must not descend past MAX_DEPTH: {out}"
        );
        assert!(
            out.contains(&format!("max depth {MAX_DEPTH} reached")),
            "expected depth truncation note: {out}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_cancelled_token_stops_search() {
        let dir = unique_tmp_dir("cancel");
        std::fs::write(dir.join("a.txt"), "needle\n").unwrap();

        let cancel = CancellationToken::new();
        cancel.cancel();
        let out = Grep::new()
            .with_cancel(cancel)
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(
            out.contains("search cancelled"),
            "expected cancellation note: {out}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
