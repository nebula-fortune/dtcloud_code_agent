//! `trace_callees`: trace all callees of a symbol (forward call graph), BFS.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::LazyLock;

/// Cached call-extraction regex (see `trace_callers` for rationale).
static CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z_][a-z0-9_]*)\s*\(").expect("valid static regex literal"));

pub struct TraceCallees;

#[derive(Deserialize)]
struct Args {
    symbol: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "default_depth")]
    depth: usize,
}

fn default_depth() -> usize {
    3
}

#[async_trait]
impl Tool for TraceCallees {
    fn name(&self) -> &'static str {
        "trace_callees"
    }
    fn description(&self) -> &'static str {
        "Trace all callees of a symbol (forward call graph), BFS up to a depth. Shows the callee chain with depth + defining file."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "Symbol name to trace callees for" },
                "path": { "type": "string", "description": "Directory to search (default: current dir)" },
                "depth": { "type": "integer", "description": "Max traversal depth (default 3)" }
            },
            "required": ["symbol"]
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
        let base_path = Path::new(&base);

        // Build forward call graph: for each symbol, what does it call.
        let call_graph = build_forward_call_graph(base_path).await;

        // BFS from the target symbol.
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        let mut results = Vec::new();

        queue.push_back((args.symbol.clone(), 0usize));
        visited.insert(args.symbol.clone());

        while let Some((sym, d)) = queue.pop_front() {
            if d > 0 {
                results.push(format!("depth {d}: {sym}"));
            } else {
                results.push(format!("target: {sym}"));
            }

            if d >= args.depth {
                continue;
            }

            if let Some(callees) = call_graph.get(&sym) {
                for callee in callees {
                    if !visited.contains(callee) {
                        visited.insert(callee.clone());
                        queue.push_back((callee.clone(), d + 1));
                    }
                }
            }
        }

        if results.len() <= 1 {
            Ok(format!("No callees found for '{}'", args.symbol))
        } else {
            Ok(results.join("\n"))
        }
    }
}

async fn build_forward_call_graph(dir: &Path) -> HashMap<String, Vec<String>> {
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    scan_dir(dir, &mut graph).await;
    graph
}

async fn scan_dir(dir: &Path, graph: &mut HashMap<String, Vec<String>>) {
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
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | ".git")
            {
                continue;
            }
            Box::pin(scan_dir(&path, graph)).await;
        } else if ft.is_file() {
            scan_file(&path, graph).await;
        }
    }
}

async fn scan_file(path: &Path, graph: &mut HashMap<String, Vec<String>>) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    // AST 主路径（与 trace_callers 同一机制）：函数范围 + 调用点取自
    // tree-sitter；无 grammar 语言回落行扫描。
    if let Some(lang) = crate::ast::lang_for_path(path) {
        let fns = crate::ast::function_defs(&path.to_string_lossy(), &content, lang);
        for (callee, line) in crate::ast::call_sites(&path.to_string_lossy(), &content, lang) {
            if let Some(enclosing) = fns
                .iter()
                .filter(|f| f.line_start <= line && line <= f.line_end)
                .max_by_key(|f| f.line_start)
            {
                graph
                    .entry(enclosing.name.clone())
                    .or_default()
                    .push(callee);
            }
        }
        return;
    }

    let lines: Vec<&str> = content.lines().collect();
    let mut current_fn = String::new();

    for line in &lines {
        let trimmed = line.trim();
        if let Some(name) = detect_fn_name(trimmed) {
            current_fn = name;
        }
        if !current_fn.is_empty() {
            for called in extract_calls(trimmed) {
                graph.entry(current_fn.clone()).or_default().push(called);
            }
        }
    }
}

fn detect_fn_name(line: &str) -> Option<String> {
    for prefix in &[
        "fn ",
        "pub fn ",
        "pub async fn ",
        "async fn ",
        "def ",
        "func ",
    ] {
        if let Some(rest) = line.strip_prefix(prefix) {
            if *prefix == "func " && rest.starts_with('(') {
                continue;
            }
            return Some(
                rest.split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                    .next()?
                    .to_string(),
            );
        }
    }
    None
}

fn extract_calls(line: &str) -> Vec<String> {
    let mut calls = Vec::new();
    for cap in CALL_RE.captures_iter(line) {
        let name = cap[1].to_string();
        if !matches!(
            name.as_str(),
            "if" | "while"
                | "for"
                | "match"
                | "let"
                | "fn"
                | "pub"
                | "return"
                | "async"
                | "await"
                | "use"
                | "mod"
                | "struct"
                | "enum"
                | "impl"
                | "trait"
                | "type"
                | "where"
                | "self"
                | "super"
                | "crate"
                | "true"
                | "false"
        ) {
            calls.push(name);
        }
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-trcl-{}-{}-{}",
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

    #[test]
    fn trace_callees_detect_fn_name() {
        assert_eq!(detect_fn_name("fn alpha()"), Some("alpha".to_string()));
        assert_eq!(detect_fn_name("async fn beta()"), Some("beta".to_string()));
        assert_eq!(detect_fn_name("def gamma()"), Some("gamma".to_string()));
    }

    #[test]
    fn trace_callees_extract_calls_dedupes_not_done() {
        // extract_calls collects all matches (no dedup) — order matters.
        let calls = extract_calls("foo(); foo();");
        assert_eq!(calls, vec!["foo".to_string(), "foo".to_string()]);
    }

    #[tokio::test]
    async fn trace_callees_finds_called_symbols() {
        let dir = unique_tmp_dir("callees");
        // main → alpha → target
        std::fs::write(
            dir.join("a.rs"),
            "fn alpha() { target(); }\n\
             fn target() {}\n\
             fn main() { alpha(); }\n",
        )
        .unwrap();
        let out = TraceCallees
            .execute(serde_json::json!({
                "symbol": "main",
                "path": dir.to_str().unwrap(),
                "depth": 3,
            }))
            .await
            .unwrap();
        assert!(out.contains("alpha"), "got: {out}");
        assert!(out.contains("target"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_callees_no_callees_returns_message() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.rs"), "fn leaf() {}\n").unwrap();
        let out = TraceCallees
            .execute(serde_json::json!({
                "symbol": "leaf",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("No callees"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_callees_invalid_args_errors() {
        let err = TraceCallees
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
