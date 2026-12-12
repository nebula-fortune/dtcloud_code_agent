//! grep tool: search file contents by regex.

use crate::pattern_matcher::PatternMatcher;
use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::remote::RemoteTarget;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::{Path, PathBuf};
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
/// 目录名跳过清单（`ignore` walk 的 filter_entry 用；隐藏目录/.git 由
/// `ignore` 的 hidden(true) 处理）。
const SKIP_DIRS: &[&str] = &["target", "node_modules", "__pycache__"];
/// 二进制检测窗口（omp scan.rs 同语义）：首 64KiB 含 NUL → 整文件跳过。
const BINARY_PROBE_BYTES: usize = 64 * 1024;

///档B remote workspace: when `remote` is `Some`, searches over SSH
/// (`ssh host 'grep -rnE pattern path')`) instead of walking locally. The
/// remote `grep` is POSIX-baseline (always present on Linux targets), so we
/// don't need `rg`/`ripgrep` installed远端 — `grep -E` accepts the same regex
/// syntax the agent already writes. Context lines via `-B/-A/-C` mirror the
/// local `context` field.
pub struct Grep {
    remote: Option<Arc<RemoteTarget>>,
    cancel: CancellationToken,
    /// 本会话工作根：相对 base 解析到它下面（并行 + worktree 隔离需要）。
    workspace_root: Option<Arc<std::path::PathBuf>>,
}

impl Grep {
    #[must_use]
    pub fn new() -> Self {
        Self {
            remote: None,
            cancel: CancellationToken::new(),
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

        // 模式降级链（RFC batch10 S2 + S6 第三级 PCRE2）：除字面量兜底外永不
        // 报错。远端路径仍发原始 pattern（远端是 POSIX grep -E，Rust regex
        // 降级后的转义语义对 ERE 不成立）；本地 matcher 按链条档位选引擎。
        let matcher = PatternMatcher::compile(&args.pattern)?;

        let base = args.path.unwrap_or_else(|| ".".to_string());

        // 全盘范围会灌进海量无关命中并把会话卡住；workspace-write 下沙箱会拦，
        // 但 --yolo 下没有这层保护，所以工具自身也要拒绝（omp 19.3.0 同款策略）。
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

        let base_path = PathBuf::from(&base);

        // walk + 扫描全部是同步阻塞操作（ignore / std::fs / 字节扫描），按
        // workspace 异步纪律整体放进 spawn_blocking；取消令牌在阻塞侧逐条
        // 目/逐文件检查。
        let cancel = self.cancel.clone();
        let ctx = args.context;
        let state = tokio::task::spawn_blocking(move || {
            let mut state = SearchState::default();
            let walk = crate::walk::collect_files(
                &base_path,
                Some(MAX_DEPTH),
                Some(MAX_FILES),
                SKIP_DIRS,
                &cancel,
            );
            if let Some(reason) = walk.truncated {
                state.cut_off(reason);
            }
            for path in &walk.files {
                if state.stopped() {
                    break;
                }
                scan_file(path, &matcher, ctx, &mut state);
            }
            state
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("search task failed: {e}"))
        })?;

        let mut out = if state.results.is_empty() {
            "No matches found".to_string()
        } else {
            // S6 出参预算：结果体先过 12 KiB 行预算，[truncated: …] 记号
            // 在其后追加，永不因截断丢失。
            dtcloud_code_core::output_budget::truncate_utf8_safe_lines(&state.results.join("\n"))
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

/// 逐文件字节扫描（RFC batch10 S2）：grep-regex 引擎在**字节级**匹配，非
/// UTF-8 文件不再被整文件跳过；二进制检测沿用 omp scan.rs 语义。输出格式
/// （`path:line` + `  >  N\tline` 窗口）与旧实现逐字节一致，由既有单测锁定。
fn scan_file(path: &Path, matcher: &PatternMatcher, context: usize, state: &mut SearchState) {
    if state.matches >= MAX_RESULTS {
        state.cut_off(format!("hit {MAX_RESULTS} matches"));
        return;
    }
    let Ok(md) = std::fs::metadata(path) else {
        return;
    };
    if md.len() > MAX_FILE_BYTES {
        return;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    if bytes.iter().take(BINARY_PROBE_BYTES).any(|&b| b == 0) {
        return;
    }

    // 行切分，与 `str::lines()` 语义对齐：\n 分行、剥尾部 \r、末行无换行
    // 也算一行、文件尾单个 \n 不产生额外空行。
    let total = bytes.len();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut pos = 0usize;
    while pos < total {
        let nl = bytes[pos..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| pos + p);
        let mut end = nl.unwrap_or(total);
        if end > pos && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        ranges.push((pos, end));
        match nl {
            Some(n) => {
                pos = n + 1;
                if pos == total {
                    break;
                }
            }
            None => break,
        }
    }

    for (idx, (start, end)) in ranges.iter().enumerate() {
        if state.matches >= MAX_RESULTS {
            state.cut_off(format!("hit {MAX_RESULTS} matches"));
            return;
        }
        if matcher.is_match(&bytes[*start..*end]) {
            state.matches += 1;
            let win_start = idx.saturating_sub(context);
            let win_end = (idx + context + 1).min(ranges.len());
            state
                .results
                .push(format!("{}:{}", path.display(), idx + 1));
            for j in win_start..win_end {
                let prefix = if j == idx { ">" } else { " " };
                let text = String::from_utf8_lossy(&bytes[ranges[j].0..ranges[j].1]);
                state
                    .results
                    .push(format!("  {prefix}{:>4}\t{}", j + 1, text));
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

    /// 检索范围被指到文件系统根时直接拒绝，并给出缩窄建议。
    #[tokio::test]
    async fn grep_rejects_filesystem_root_scope() {
        let err = Grep::new()
            .execute(serde_json::json!({ "pattern": "x", "path": "/" }))
            .await
            .expect_err("root scope must be rejected");
        let msg = err.to_string();
        assert!(msg.contains("filesystem root"), "got: {msg}");
        assert!(msg.contains("拒绝"), "应给出可执行的缩窄建议, got: {msg}");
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
    async fn grep_degrades_unbalanced_parens_instead_of_erroring() {
        // RFC batch10 S2 模式降级链：模型写的坏正则不再报错——`fn(` 括号
        // 不平衡 → 档4 转义裸括号后按字面量匹配。原 "invalid regex" 报错
        // 行为按拍板移除。
        let dir = unique_tmp_dir("degrade");
        // 文件里含字面量 "fn("（括号不平衡的模式 → 转义后字面量匹配）。
        std::fs::write(dir.join("a.txt"), "call fn(x) here\nother\n").unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "fn(",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        assert!(out.contains("fn("), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_degrades_bare_braces_instead_of_erroring() {
        // 花括号不构成量词 → 档2 转义后正常搜索不报错。
        let dir = unique_tmp_dir("braces");
        std::fs::write(dir.join("a.txt"), "export const x = 1\n").unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "const x {",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No matches found", "降级后正常搜索，不报错");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_skips_binary_files() {
        // 首 64KiB 含 NUL → 整文件跳过（omp scan.rs 同语义）。
        let dir = unique_tmp_dir("binary");
        let mut bytes = vec![0u8; 128];
        bytes.extend_from_slice(b"needle");
        std::fs::write(dir.join("blob.bin"), &bytes).unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No matches found", "binary file must be skipped");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn grep_finds_matches_in_non_utf8_file() {
        // grep-regex 字节级匹配：无效 UTF-8 文件不再被整文件跳过（旧实现
        // read_to_string 失败 → 永远搜不到）。命中行按 lossy 输出。
        let dir = unique_tmp_dir("nonutf8");
        let mut bytes = b"valid line\n".to_vec();
        bytes.extend_from_slice(b"needle \xFF\xFE tail\n");
        bytes.extend_from_slice(b"after\n");
        std::fs::write(dir.join("mixed.txt"), &bytes).unwrap();
        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
                "context": 1,
            }))
            .await
            .unwrap();
        assert!(out.contains("needle"), "{out}");
        assert!(out.contains("after"), "{out}");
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
    async fn grep_clips_oversized_output_but_keeps_truncation_note() {
        // S6 出参预算：命中结果体超 12 KiB → 正文截断 + 尾标；[truncated: …]
        // 记号在预算之后追加，永不因截断丢失。
        let dir = unique_tmp_dir("byte-budget");
        let body: String = (0..1200)
            .map(|i| format!("needle-{i:04}-{}\n", "y".repeat(40)))
            .collect();
        std::fs::write(dir.join("huge.txt"), body).unwrap();

        let out = Grep::new()
            .execute(serde_json::json!({
                "pattern": "needle",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        assert!(out.contains("[Preview clipped]"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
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
