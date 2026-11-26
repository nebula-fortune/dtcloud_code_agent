//! `trace_chain`: find the shortest call chain between two symbols.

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

pub struct TraceChain;

#[derive(Deserialize)]
struct Args {
    from: String,
    to: String,
    #[serde(default)]
    path: Option<String>,
}

#[async_trait]
impl Tool for TraceChain {
    fn name(&self) -> &'static str {
        "trace_chain"
    }
    fn description(&self) -> &'static str {
        "Find the shortest call chain between two symbols (BFS, max 10 hops). Example: from=main, to=db_query."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "from": { "type": "string", "description": "Source symbol name" },
                "to": { "type": "string", "description": "Target symbol name" },
                "path": { "type": "string", "description": "Directory to search (default: current dir)" }
            },
            "required": ["from", "to"]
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

        // Build forward call graph.
        let call_graph = build_forward_call_graph(base_path).await;

        // BFS from `from` to `to`.
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        // Store (current_symbol, path_so_far).
        queue.push_back((args.from.clone(), vec![args.from.clone()]));
        visited.insert(args.from.clone());

        let max_hops = 10;

        while let Some((sym, path)) = queue.pop_front() {
            if sym == args.to {
                let result: Vec<String> = path
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        if i == 0 {
                            s.clone()
                        } else {
                            format!("  → {s}")
                        }
                    })
                    .collect();
                return Ok(format!(
                    "Chain found ({} hops):\n{}",
                    path.len() - 1,
                    result.join("\n")
                ));
            }

            if path.len() > max_hops {
                continue;
            }

            if let Some(callees) = call_graph.get(&sym) {
                for callee in callees {
                    if !visited.contains(callee) {
                        visited.insert(callee.clone());
                        let mut new_path = path.clone();
                        new_path.push(callee.clone());
                        queue.push_back((callee.clone(), new_path));
                    }
                }
            }
        }

        Ok(format!(
            "No call chain found from '{}' to '{}' (within {} hops)",
            args.from, args.to, max_hops
        ))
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

    // AST 主路径（与 trace_callers/callees 同一机制）。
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

    let mut current_fn = String::new();
    for line in content.lines() {
        let trimmed = line.trim();
        for prefix in &[
            "fn ",
            "pub fn ",
            "pub async fn ",
            "async fn ",
            "def ",
            "func ",
        ] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                if *prefix == "func " && rest.starts_with('(') {
                    continue;
                }
                if let Some(name) = rest
                    .split(|c: char| c == '(' || c == '<' || c.is_whitespace())
                    .next()
                {
                    current_fn = name.to_string();
                }
            }
        }
        if !current_fn.is_empty() {
            for cap in CALL_RE.captures_iter(trimmed) {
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
                        | "self"
                        | "true"
                        | "false"
                ) {
                    graph.entry(current_fn.clone()).or_default().push(name);
                }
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
            "dtcloud-trchn-{}-{}-{}",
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
    async fn trace_chain_finds_shortest_path() {
        let dir = unique_tmp_dir("short");
        // main → alpha → target
        std::fs::write(
            dir.join("a.rs"),
            "fn alpha() { target(); }\n\
             fn target() {}\n\
             fn main() { alpha(); }\n",
        )
        .unwrap();
        let out = TraceChain
            .execute(serde_json::json!({
                "from": "main",
                "to": "target",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("Chain found"), "got: {out}");
        assert!(out.contains("main"), "got: {out}");
        assert!(out.contains("alpha"), "got: {out}");
        assert!(out.contains("target"), "got: {out}");
        // 2 hops: main → alpha → target.
        assert!(out.contains("2 hops"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_chain_no_path_returns_message() {
        let dir = unique_tmp_dir("nopath");
        std::fs::write(dir.join("a.rs"), "fn alpha() {}\nfn beta() {}\n").unwrap();
        let out = TraceChain
            .execute(serde_json::json!({
                "from": "alpha",
                "to": "beta",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("No call chain"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_chain_from_equals_to_returns_zero_hops() {
        let dir = unique_tmp_dir("self");
        std::fs::write(dir.join("a.rs"), "fn alpha() { alpha(); }\n").unwrap();
        let out = TraceChain
            .execute(serde_json::json!({
                "from": "alpha",
                "to": "alpha",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("Chain found"), "got: {out}");
        assert!(out.contains("0 hops"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn trace_chain_invalid_args_errors() {
        let err = TraceChain
            .execute(serde_json::json!({ "from": "a" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
