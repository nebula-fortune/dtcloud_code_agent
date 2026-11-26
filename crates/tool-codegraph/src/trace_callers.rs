//! `trace_callers`: trace all callers of a symbol (reverse call graph), BFS.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::LazyLock;

/// Cached call-extraction regex. Previously recompiled on every line via
/// `Regex::new(...)` inside `extract_calls`; in a BFS over a large codebase
/// this compiled the same pattern thousands of times.
static CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([a-z_][a-z0-9_]*)\s*\(").expect("valid static regex literal"));

pub struct TraceCallers;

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
impl Tool for TraceCallers {
    fn name(&self) -> &'static str {
        "trace_callers"
    }
    fn description(&self) -> &'static str {
        "Trace all callers of a symbol (reverse call graph), BFS up to a depth. Shows the caller chain with depth + defining file."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "Symbol name to trace callers for" },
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

        // Build a reverse call graph: for each symbol, who calls it.
        let call_graph = build_call_graph(base_path).await;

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

            if let Some(callers) = call_graph.get(&sym) {
                for caller in callers {
                    if !visited.contains(caller) {
                        visited.insert(caller.clone());
                        queue.push_back((caller.clone(), d + 1));
                    }
                }
            }
        }

        if results.len() <= 1 {
            Ok(format!("No callers found for '{}'", args.symbol))
        } else {
            Ok(results.join("\n"))
        }
    }
}

/// Build a reverse call graph by scanning source files for function calls.
async fn build_call_graph(dir: &Path) -> HashMap<String, Vec<String>> {
    let mut graph: HashMap<String, Vec<String>> = HashMap::new();
    scan_dir_for_calls(dir, &mut graph).await;
    graph
}

async fn scan_dir_for_calls(dir: &Path, graph: &mut HashMap<String, Vec<String>>) {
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
            Box::pin(scan_dir_for_calls(&path, graph)).await;
        } else if ft.is_file() {
            scan_file_for_calls(&path, graph).await;
        }
    }
}

async fn scan_file_for_calls(path: &Path, graph: &mut HashMap<String, Vec<String>>) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    // AST 主路径：函数范围 + 调用点都来自 tree-sitter（注释/字符串中的
    // 伪调用、缩进误判不再出现）；无 grammar 语言回落行扫描。
    if let Some(lang) = crate::ast::lang_for_path(path) {
        let fns = crate::ast::function_defs(&path.to_string_lossy(), &content, lang);
        for (callee, line) in crate::ast::call_sites(&path.to_string_lossy(), &content, lang) {
            // 调用点所属函数：起始行 <= line 且 line <= 结束行的最内层
            // （起始行最大者）。函数体外的调用（顶层/测试宏内）归不到人，
            // 与 regex 时代"current_fn 为空时跳过"语义一致。
            if let Some(enclosing) = fns
                .iter()
                .filter(|f| f.line_start <= line && line <= f.line_end)
                .max_by_key(|f| f.line_start)
            {
                graph
                    .entry(callee)
                    .or_default()
                    .push(enclosing.name.clone());
            }
        }
        return;
    }

    let lines: Vec<&str> = content.lines().collect();

    let mut current_fn = String::new();

    for line in &lines {
        // Detect function definitions (Rust, Python, Go, JS/TS).
        let trimmed = line.trim();
        if let Some(name) = detect_fn_name(trimmed) {
            current_fn = name;
        }

        // If we're inside a function, detect calls.
        if !current_fn.is_empty() {
            for called in extract_calls(trimmed) {
                graph.entry(called).or_default().push(current_fn.clone());
            }
        }
    }
}

fn detect_fn_name(line: &str) -> Option<String> {
    // Rust: fn name
    if let Some(rest) = line.strip_prefix("fn ") {
        return Some(
            rest.split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                .next()?
                .to_string(),
        );
    }
    if let Some(rest) = line.strip_prefix("pub fn ") {
        return Some(
            rest.split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                .next()?
                .to_string(),
        );
    }
    if let Some(rest) = line.strip_prefix("pub async fn ") {
        return Some(
            rest.split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                .next()?
                .to_string(),
        );
    }
    if let Some(rest) = line.strip_prefix("async fn ") {
        return Some(
            rest.split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                .next()?
                .to_string(),
        );
    }
    // Python: def name
    if let Some(rest) = line.strip_prefix("def ") {
        return Some(rest.split('(').next()?.to_string());
    }
    // Go: func name
    if let Some(rest) = line.strip_prefix("func ") {
        if rest.starts_with('(') {
            return None;
        } // method receiver
        return Some(
            rest.split(|c: char| c == '(' || c.is_whitespace())
                .next()?
                .to_string(),
        );
    }
    None
}

fn extract_calls(line: &str) -> Vec<String> {
    let mut calls = Vec::new();
    // Match word followed by ( — heuristic for function calls.
    for cap in CALL_RE.captures_iter(line) {
        let name = cap[1].to_string();
        // Skip keywords.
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
            "dtcloud-trc-{}-{}-{}",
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
    fn detect_fn_name_rust_variants() {
        assert_eq!(detect_fn_name("fn alpha()"), Some("alpha".to_string()));
        assert_eq!(detect_fn_name("pub fn beta()"), Some("beta".to_string()));
        assert_eq!(
            detect_fn_name("async fn gamma()"),
            Some("gamma".to_string())
        );
        assert_eq!(
            detect_fn_name("pub async fn delta()"),
            Some("delta".to_string())
        );
        assert_eq!(
            detect_fn_name("fn epsilon<T>(x: T)"),
            Some("epsilon".to_string())
        );
        // Not a function definition.
        assert_eq!(detect_fn_name("let x = 1;"), None);
    }

    #[test]
    fn detect_fn_name_python_and_go() {
        assert_eq!(detect_fn_name("def hello()"), Some("hello".to_string()));
        assert_eq!(detect_fn_name("func server()"), Some("server".to_string()));
        // Go method receiver — must return None.
        assert_eq!(detect_fn_name("func (s *Server) Start()"), None);
    }

    #[test]
    fn extract_calls_skips_keywords() {
        let calls = extract_calls("if x { foo(); } else { bar(); }");
        assert!(calls.contains(&"foo".to_string()));
        assert!(calls.contains(&"bar".to_string()));
        assert!(!calls.contains(&"if".to_string()));
        assert!(!calls.contains(&"else".to_string()));
    }

    #[test]
    fn extract_calls_collects_function_calls() {
        // CALL_RE matches identifiers followed by `(`. Inner args (followed by `,`)
        // are NOT captured — only the callee.
        let calls = extract_calls("let x = compute(a, b);");
        assert_eq!(calls, vec!["compute".to_string()]);
    }

    #[test]
    fn extract_calls_captures_multiple_calls_on_same_line() {
        let calls = extract_calls("foo(1); bar(2);");
        assert_eq!(calls, vec!["foo".to_string(), "bar".to_string()]);
    }

    #[tokio::test]
    async fn trace_callers_finds_call_chain() {
        let dir = unique_tmp_dir("chain");
        // main → alpha → target
        std::fs::write(
            dir.join("a.rs"),
            "fn alpha() { target(); }\n\
             fn target() {}\n\
             fn main() { alpha(); }\n",
        )
        .unwrap();

        let out = TraceCallers
            .execute(serde_json::json!({
                "symbol": "target",
                "path": dir.to_str().unwrap(),
                "depth": 3,
            }))
            .await
            .unwrap();
        // Should find: target (depth 0) → alpha (depth 1) → main (depth 2).
        assert!(out.contains("alpha"), "got: {out}");
        assert!(out.contains("main"), "got: {out}");
        assert!(out.contains("depth 1"), "got: {out}");
        assert!(out.contains("depth 2"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_callers_no_callers_returns_message() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.rs"), "fn lonely() {}\n").unwrap();
        let out = TraceCallers
            .execute(serde_json::json!({
                "symbol": "lonely",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("No callers"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_callers_respects_depth_limit() {
        let dir = unique_tmp_dir("depth");
        std::fs::write(
            dir.join("a.rs"),
            "fn l1() { l2(); }\n\
             fn l2() { l3(); }\n\
             fn l3() { l4(); }\n\
             fn l4() {}\n",
        )
        .unwrap();
        // depth=1 → only l3 should appear (depth 1), not l2 or l1.
        let out = TraceCallers
            .execute(serde_json::json!({
                "symbol": "l4",
                "path": dir.to_str().unwrap(),
                "depth": 1,
            }))
            .await
            .unwrap();
        assert!(out.contains("l3"), "got: {out}");
        assert!(!out.contains("depth 2"), "depth limit not respected: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_callers_ast_ignores_comment_fake_calls() {
        let dir = unique_tmp_dir("ast");
        std::fs::write(
            dir.join("a.rs"),
            "fn helper() {}

fn caller() {
    // helper()
    helper();
}
",
        )
        .unwrap();
        let out = TraceCallers
            .execute(serde_json::json!({
                "symbol": "helper",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        // caller 调了 helper（一次），注释中的伪调用不应重复建边。
        assert!(out.contains("caller"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    async fn trace_callers_invalid_args_errors() {
        let err = TraceCallers
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
