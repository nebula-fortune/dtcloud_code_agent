//! `trace_callers`: trace all callers of a symbol (reverse call graph), BFS.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;

/// Cached call-extraction regex. Previously recompiled on every line via
/// `Regex::new(...)` inside `extract_calls`; in a BFS over a large codebase
/// this compiled the same pattern thousands of times.
static CALL_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\b([a-z_][a-z0-9_]*)\s*\(").unwrap());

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
