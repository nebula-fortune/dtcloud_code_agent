//! `find_references`: find all references to a symbol across the project.
//!
//! 有 tree-sitter grammar 的语言走**标识符级**匹配（`ast::identifier_lines`）：
//! 只命中真正的标识符节点，注释/字符串字面量中的同名文本不再误报；
//! 其余语言回落全词 regex 行匹配。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;

pub struct FindReferences;

#[derive(Deserialize)]
struct Args {
    symbol: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default = "default_context")]
    context: usize,
}

fn default_context() -> usize {
    2
}

#[async_trait]
impl Tool for FindReferences {
    fn name(&self) -> &'static str {
        "find_references"
    }
    fn description(&self) -> &'static str {
        "Find all references to a symbol across the project. Tree-sitter languages match at identifier level (comments/strings excluded); others fall back to whole-word regex. Returns file:line: content."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "symbol": { "type": "string", "description": "Symbol name to find references for" },
                "path": { "type": "string", "description": "Directory to search (default: current dir)" },
                "context": { "type": "integer", "description": "Lines of context (default 2)" }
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

        // Build a whole-word regex for the symbol.
        let pattern = format!(r"\b{}\b", regex::escape(&args.symbol));
        let re = Regex::new(&pattern).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid pattern: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());
        let base_path = Path::new(&base);

        let mut results = Vec::new();
        search_dir(
            base_path,
            &re,
            args.context,
            &mut results,
            Some(&args.symbol),
        )
        .await;

        if results.is_empty() {
            Ok(format!("No references found for '{}'", args.symbol))
        } else {
            Ok(results.join("\n"))
        }
    }
}

async fn search_dir(
    dir: &Path,
    re: &Regex,
    context: usize,
    results: &mut Vec<String>,
    symbol: Option<&str>,
) {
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
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "target" | "node_modules" | "__pycache__" | ".git"
                )
            {
                continue;
            }
            Box::pin(search_dir(&path, re, context, results, symbol)).await;
        } else if ft.is_file() {
            // Only search source files.
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !matches!(
                ext,
                "rs" | "py"
                    | "ts"
                    | "tsx"
                    | "js"
                    | "jsx"
                    | "go"
                    | "java"
                    | "c"
                    | "cpp"
                    | "h"
                    | "hpp"
                    | "toml"
                    | "md"
            ) {
                continue;
            }
            search_file(&path, re, context, results, symbol).await;
        }
    }
}

async fn search_file(
    path: &Path,
    re: &Regex,
    context: usize,
    results: &mut Vec<String>,
    symbol: Option<&str>,
) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };
    let lines: Vec<&str> = content.lines().collect();

    // 命中行集合：AST 语言用标识符级匹配（注释/字符串不误报），
    // 其余走 regex 行匹配。统一以 1-based 行号收集。
    let matched_lines: Vec<usize> = match symbol.and_then(|_| crate::ast::lang_for_path(path)) {
        Some(lang) => {
            crate::ast::identifier_lines(&path.to_string_lossy(), &content, symbol.unwrap(), lang)
        }
        None => lines
            .iter()
            .enumerate()
            .filter(|(_, l)| re.is_match(l))
            .map(|(i, _)| i + 1)
            .collect(),
    };

    for line_no in matched_lines {
        let i = line_no - 1;
        results.push(format!("{}:{}", path.display(), i + 1));
        let start = i.saturating_sub(context);
        let end = (i + context + 1).min(lines.len());
        for (j, line) in lines[start..end].iter().enumerate() {
            let line_num = start + j;
            let prefix = if line_num == i { ">" } else { " " };
            results.push(format!("  {}{:>4}	{}", prefix, line_num + 1, line));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-fr-{}-{}-{}",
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
    async fn find_references_finds_whole_word_matches_with_context() {
        let dir = unique_tmp_dir("whole");
        // Three lines, only line 2 contains `alpha` as a whole word.
        // Line 3 contains `alpha_x` — must NOT be matched as a reference.
        std::fs::write(
            dir.join("a.rs"),
            "fn alpha() {}\nfn beta() { alpha(); }\nfn gamma() { let alpha_x = 1; }\n",
        )
        .unwrap();
        let out = FindReferences
            .execute(serde_json::json!({
                "symbol": "alpha",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        // Should match the def line and the call site.
        assert!(out.contains("fn alpha()"), "got: {out}");
        assert!(out.contains("alpha();"), "got: {out}");
        // With context=0, surrounding lines (including `alpha_x`) MUST NOT
        // appear — whole-word boundary is respected.
        assert!(
            !out.contains("alpha_x"),
            "whole-word boundary broken: {out}"
        );
        // ">" marker on the matched line.
        assert!(out.contains(">"), "expected '>' marker: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn find_references_no_match_returns_message() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.rs"), "fn alpha() {}\n").unwrap();
        let out = FindReferences
            .execute(serde_json::json!({
                "symbol": "no_such_symbol_zzz",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("No references found"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn find_references_skips_target_node_modules() {
        let dir = unique_tmp_dir("skip");
        std::fs::create_dir(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/secret.rs"), "fn alpha() {}\n").unwrap();
        std::fs::write(dir.join("visible.rs"), "fn alpha() {}\n").unwrap();
        let out = FindReferences
            .execute(serde_json::json!({
                "symbol": "alpha",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        // Should find only the visible.rs reference.
        assert!(out.contains("visible.rs"), "got: {out}");
        assert!(!out.contains("secret.rs"), "must skip target/: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn find_references_ast_ignores_comment_and_string_mentions() {
        let dir = unique_tmp_dir("ast");
        std::fs::write(
            dir.join("a.rs"),
            "// alpha mentioned in comment
let s = \"alpha in string\";
fn alpha() {}
fn call() { alpha(); }
",
        )
        .unwrap();
        let out = FindReferences
            .execute(serde_json::json!({
                "symbol": "alpha",
                "path": dir.to_str().unwrap(),
                "context": 0,
            }))
            .await
            .unwrap();
        // 只有 def 行与调用处命中；注释/字符串中的提及不算引用。
        assert!(out.contains("fn alpha()"), "got: {out}");
        assert!(out.contains("alpha();"), "got: {out}");
        assert!(!out.contains("in comment"), "comment leaked: {out}");
        assert!(!out.contains("in string"), "string leaked: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[tokio::test]
    async fn find_references_invalid_args_errors() {
        let err = FindReferences
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
