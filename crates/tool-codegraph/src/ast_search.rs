//! `ast_search`: 按结构 pattern 搜索代码（tree-sitter Query，ast-grep 式）。
//!
//! 模型想找"所有调用 `.unwrap()` 的语句"或"所有 impl 块里的 pub fn"时，
//! grep/正则只能拼文本；本工具接受 tree-sitter Query（S-expression），
//! 在 AST 层面精确匹配并返回 capture。复用 `ast.rs` 的 grammar 注册，
//! 限制返回条数（默认 50，上限 200），逐文件编译一次查询。

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct AstSearch;

#[derive(Deserialize)]
struct Args {
    /// tree-sitter Query S-expression，如 `(call_expression function: (identifier) @callee)`。
    pattern: String,
    /// 搜索根目录（默认当前目录）。
    #[serde(default)]
    path: Option<String>,
    /// 文件扩展名过滤（默认全部受支持语言），如 ["rs"]。
    #[serde(default)]
    extensions: Vec<String>,
    /// 最大返回命中数（默认 50，上限 200）。
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    50
}

const MAX_LIMIT: usize = 200;

#[async_trait]
impl Tool for AstSearch {
    fn name(&self) -> &'static str {
        "ast_search"
    }
    fn description(&self) -> &'static str {
        "Search code by structural pattern using tree-sitter queries (like ast-grep). \
The pattern is a tree-sitter Query S-expression; captures marked @name are returned. \
Examples: \
`(call_expression function: (field_expression property: (field_identifier) @method))` finds all method calls capturing the method name; \
`(function_item name: (identifier) @fn)` finds all Rust function definitions; \
`(function_definition name: (identifier) @def body: (block))` finds Python defs. \
Supported languages: Rust(.rs), Python(.py), JS(.js), TS(.ts/.tsx), Go(.go). \
Returns file:line + snippet + captures. Read-only."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "pattern": { "type": "string", "description": "tree-sitter Query S-expression, e.g. (call_expression function: (identifier) @callee)" },
                "path": { "type": "string", "description": "Root directory to search (default: current dir)" },
                "extensions": { "type": "array", "items": { "type": "string" }, "description": "File extensions to search, e.g. [\"rs\"] (default: all supported)" },
                "limit": { "type": "integer", "description": "Max hits to return (default 50, max 200)" }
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
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        let limit = args.limit.clamp(1, MAX_LIMIT);
        let base = args.path.clone().unwrap_or_else(|| ".".to_string());

        // pattern 跨语言通用：任一 grammar 能编译即有效（Python 节点名在
        // Rust grammar 下不存在是正常的）。全部语言都编译失败才是语法错
        // ——把第一个错误报给模型，不用扫全仓。
        {
            let mut first_err: Option<String> = None;
            let mut any_ok = false;
            for lang in [
                crate::ast::Lang::Rust,
                crate::ast::Lang::Python,
                crate::ast::Lang::Javascript,
                crate::ast::Lang::Typescript,
                crate::ast::Lang::Tsx,
                crate::ast::Lang::Go,
            ] {
                let (language, _) = lang.language_and_query();
                match tree_sitter::Query::new(&language, &args.pattern) {
                    Ok(_) => {
                        any_ok = true;
                        break;
                    }
                    Err(e) => {
                        first_err.get_or_insert_with(|| e.to_string());
                    }
                }
            }
            if !any_ok {
                return Err(CoreError::ToolError(format!(
                    "invalid pattern: {}",
                    first_err.unwrap_or_default()
                )));
            }
        }

        // 每语言只编译一次查询（HashMap 缓存；编译失败说明 pattern 用了该
        // grammar 没有的节点名——跳过该语言而不是整体失败）。
        let mut query_cache: HashMap<crate::ast::Lang, Option<Arc<tree_sitter::Query>>> =
            HashMap::new();
        let mut results: Vec<String> = Vec::new();
        let mut truncated = false;
        let ext_filter: Option<std::collections::HashSet<String>> = if args.extensions.is_empty() {
            None
        } else {
            Some(args.extensions.iter().cloned().collect())
        };

        walk_and_search(
            Path::new(&base),
            &args.pattern,
            &ext_filter,
            &mut query_cache,
            &mut results,
            limit,
            &mut truncated,
        )
        .await;

        if results.is_empty() {
            return Ok(format!("No matches for pattern: {}", args.pattern));
        }
        let header = if truncated {
            format!(
                "Showing first {} matches (truncated; narrow the pattern or path):\n",
                results.len()
            )
        } else {
            String::new()
        };
        Ok(header + &results.join("\n"))
    }
}

async fn walk_and_search(
    dir: &Path,
    pattern: &str,
    ext_filter: &Option<std::collections::HashSet<String>>,
    query_cache: &mut HashMap<crate::ast::Lang, Option<Arc<tree_sitter::Query>>>,
    results: &mut Vec<String>,
    limit: usize,
    truncated: &mut bool,
) {
    if results.len() >= limit {
        *truncated = true;
        return;
    }
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };
    // 先收集排序后的子项，保证输出顺序稳定（目录名排序）。
    let mut children: Vec<PathBuf> = Vec::new();
    while let Ok(Some(entry)) = entries.next_entry().await {
        children.push(entry.path());
    }
    children.sort();
    for path in children {
        let Ok(ft) = tokio::fs::metadata(&path).await else {
            continue;
        };
        if ft.is_dir() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "target" | "node_modules" | "__pycache__" | "dist" | "build"
                )
            {
                continue;
            }
            Box::pin(walk_and_search(
                &path,
                pattern,
                ext_filter,
                query_cache,
                results,
                limit,
                truncated,
            ))
            .await;
        } else if ft.is_file() {
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if let Some(filter) = ext_filter {
                if !filter.contains(ext) {
                    continue;
                }
            }
            let Some(lang) = crate::ast::lang_for_ext(ext) else {
                continue;
            };
            let Ok(content) = tokio::fs::read_to_string(&path).await else {
                continue;
            };
            // 该语言的查询（缓存；None = pattern 与此 grammar 不兼容）。
            let query = if let Some(cached) = query_cache.get(&lang) {
                cached.clone()
            } else {
                let (language, _) = lang.language_and_query();
                let compiled = tree_sitter::Query::new(&language, pattern)
                    .ok()
                    .map(Arc::new);
                query_cache.insert(lang, compiled.clone());
                compiled
            };
            let Some(query) = query else {
                continue;
            };
            for hit in
                crate::ast::run_compiled_query(&path.to_string_lossy(), &content, lang, &query)
            {
                if results.len() >= limit {
                    *truncated = true;
                    return;
                }
                let caps = hit
                    .captures
                    .iter()
                    .map(|(n, t)| format!("{n}={t}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                results.push(format!(
                    "{}:{}  {}  [{}]",
                    path.display(),
                    hit.line,
                    hit.snippet.trim(),
                    caps
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-astsearch-{}-{}-{}",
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
    async fn ast_search_finds_unwrap_calls() {
        let dir = unique_tmp_dir("unwrap");
        std::fs::write(
            dir.join("a.rs"),
            "fn f() {\n    let x = maybe().unwrap();\n    let y = other();\n}\n",
        )
        .unwrap();
        let out = AstSearch
            .execute(serde_json::json!({
                "pattern": "(call_expression function: (field_expression (field_identifier) @m))",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("m=unwrap"), "got: {out}");
        assert!(!out.contains("m=other"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ast_search_python_defs() {
        let dir = unique_tmp_dir("py");
        std::fs::write(
            dir.join("m.py"),
            "def alpha():\n    pass\n\ndef beta():\n    pass\n",
        )
        .unwrap();
        let out = AstSearch
            .execute(serde_json::json!({
                "pattern": "(function_definition name: (identifier) @def)",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("def=alpha"), "got: {out}");
        assert!(out.contains("def=beta"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ast_search_invalid_pattern_errors() {
        let err = AstSearch
            .execute(serde_json::json!({ "pattern": "(broken" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid pattern"), "got: {err}");
    }

    #[tokio::test]
    async fn ast_search_no_match_message() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.rs"), "fn f() {}\n").unwrap();
        let out = AstSearch
            .execute(serde_json::json!({
                "pattern": "(struct_item name: (type_identifier) @s)",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("No matches"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ast_search_extension_filter_skips_other_langs() {
        let dir = unique_tmp_dir("filter");
        std::fs::write(dir.join("a.rs"), "struct S;\n").unwrap();
        std::fs::write(dir.join("b.py"), "class C:\n    pass\n").unwrap();
        let out = AstSearch
            .execute(serde_json::json!({
                "pattern": "(struct_item name: (type_identifier) @s)",
                "path": dir.to_str().unwrap(),
                "extensions": ["rs"],
            }))
            .await
            .unwrap();
        assert!(out.contains("a.rs"), "got: {out}");
        assert!(!out.contains("b.py"), "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ast_search_limit_truncates() {
        let dir = unique_tmp_dir("limit");
        let mut src = String::new();
        for i in 0..20 {
            src.push_str(&format!("struct S{i};\n"));
        }
        std::fs::write(dir.join("a.rs"), src).unwrap();
        let out = AstSearch
            .execute(serde_json::json!({
                "pattern": "(struct_item name: (type_identifier) @s)",
                "path": dir.to_str().unwrap(),
                "limit": 5,
            }))
            .await
            .unwrap();
        assert!(out.contains("truncated"), "got: {out}");
        assert_eq!(out.lines().count() - 1, 5, "got: {out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
