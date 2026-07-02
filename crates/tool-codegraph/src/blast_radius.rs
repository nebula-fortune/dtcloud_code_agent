//! `blast_radius`: estimate the impact of changing a file (who depends on it, transitively).

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub struct BlastRadius;

#[derive(Deserialize)]
struct Args {
    file: String,
}

#[async_trait]
impl Tool for BlastRadius {
    fn name(&self) -> &'static str {
        "blast_radius"
    }
    fn description(&self) -> &'static str {
        "Estimate the blast radius of changing a file: direct dependents (depth 1), indirect dependents (depth 2-3), and total impacted file count."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file": { "type": "string", "description": "File path to analyze" }
            },
            "required": ["file"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let target = PathBuf::from(&args.file);
        let base = target.parent().unwrap_or(Path::new(".")).to_path_buf();

        // Build a dependency graph: file → files it imports.
        let dep_graph = build_dep_graph(&base).await;

        // Reverse it: file → files that import it.
        let mut rev_graph: HashMap<String, Vec<String>> = HashMap::new();
        for (file, deps) in &dep_graph {
            for dep in deps {
                rev_graph.entry(dep.clone()).or_default().push(file.clone());
            }
        }

        // BFS from target.
        let target_str = target.display().to_string();
        let mut depth1 = Vec::new();
        let mut depth2 = Vec::new();
        let mut depth3 = Vec::new();
        let mut visited = HashSet::new();
        visited.insert(target_str.clone());

        // Depth 1: direct dependents.
        if let Some(deps) = rev_graph.get(&target_str) {
            for dep in deps {
                if !visited.contains(dep) {
                    visited.insert(dep.clone());
                    depth1.push(dep.clone());
                }
            }
        }

        // Depth 2.
        for d1 in depth1.clone() {
            if let Some(deps) = rev_graph.get(&d1) {
                for dep in deps {
                    if !visited.contains(dep) {
                        visited.insert(dep.clone());
                        depth2.push(dep.clone());
                    }
                }
            }
        }

        // Depth 3.
        for d2 in depth2.clone() {
            if let Some(deps) = rev_graph.get(&d2) {
                for dep in deps {
                    if !visited.contains(dep) {
                        visited.insert(dep.clone());
                        depth3.push(dep.clone());
                    }
                }
            }
        }

        let mut result = String::new();
        result.push_str(&format!("Blast radius for: {target_str}\n\n"));
        result.push_str(&format!("Direct dependents (depth 1): {}\n", depth1.len()));
        for f in &depth1 {
            result.push_str(&format!("  → {f}\n"));
        }
        result.push_str(&format!(
            "\nIndirect dependents (depth 2): {}\n",
            depth2.len()
        ));
        for f in depth2.iter().take(20) {
            result.push_str(&format!("  → {f}\n"));
        }
        if depth2.len() > 20 {
            result.push_str(&format!("  ... and {} more\n", depth2.len() - 20));
        }
        result.push_str(&format!(
            "\nDeeper dependents (depth 3): {}\n",
            depth3.len()
        ));
        for f in depth3.iter().take(10) {
            result.push_str(&format!("  → {f}\n"));
        }
        if depth3.len() > 10 {
            result.push_str(&format!("  ... and {} more\n", depth3.len() - 10));
        }
        result.push_str(&format!(
            "\nTotal impacted files: {}",
            depth1.len() + depth2.len() + depth3.len()
        ));

        Ok(result)
    }
}

async fn build_dep_graph(dir: &Path) -> HashMap<String, Vec<String>> {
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
            ) {
                continue;
            }
            let content = match tokio::fs::read_to_string(&path).await {
                Ok(c) => c,
                Err(_) => continue,
            };
            let file_str = path.display().to_string();
            // Find imports that reference other local files.
            for line in content.lines() {
                for dep in extract_local_imports(line, ext) {
                    graph.entry(file_str.clone()).or_default().push(dep);
                }
            }
        }
    }
}

fn extract_local_imports(line: &str, ext: &str) -> Vec<String> {
    let mut deps = Vec::new();
    let trimmed = line.trim();
    match ext {
        "rs" => {
            if trimmed.starts_with("use ") || trimmed.starts_with("mod ") {
                // Heuristic: extract mod name, map to file.
                if let Some(name) = trimmed.split_whitespace().nth(1) {
                    // Strip trailing semicolon and the path tail after `::`.
                    let name = name.trim_end_matches(';').split("::").next().unwrap_or("");
                    // Skip prelude paths and braced import groups.
                    if name.is_empty()
                        || name.starts_with('{')
                        || name == "self"
                        || name == "super"
                        || name == "crate"
                        || name.starts_with("std")
                    {
                        // skip
                    } else if trimmed.starts_with("mod ") && trimmed.contains('{') {
                        // `mod foo { ... }` — inline module, no external file.
                        // A real parser would track multi-line brace spans;
                        // this single-line check is the best simple heuristic.
                    } else {
                        // `use foo::bar;` or `mod foo;` — emit `foo.rs`.
                        deps.push(format!("{name}.rs"));
                    }
                }
            }
        }
        "py" => {
            if trimmed.starts_with("from ") || trimmed.starts_with("import ") {
                if let Some(name) = trimmed.split_whitespace().nth(1) {
                    // Capture the leading-dot count BEFORE trimming the
                    // trailing period that often follows relative-import
                    // segments (e.g. `from . import util` → name=".").
                    // Relative imports must be skipped entirely — they refer
                    // to the current package, not an external file.
                    if name.starts_with('.') {
                        // relative import — skip
                    } else {
                        let name = name.trim_end_matches('.').trim_end_matches(',');
                        if !name.is_empty() && !name.contains('/') {
                            deps.push(name.replace('.', "/") + ".py");
                        }
                    }
                }
            }
        }
        "ts" | "tsx" | "js" | "jsx"
            if trimmed.contains("from ") || trimmed.contains("require(") =>
        {
            let re = JS_IMPORT_RE.clone();
            if let Some(caps) = re.captures(trimmed) {
                deps.push(caps[1].to_string());
            }
        }
        _ => {}
    }
    deps
}

static JS_IMPORT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"['"](\.{1,2}/.+?)['"]"#).unwrap());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_local_imports_rust_use() {
        let deps = extract_local_imports("use foo::bar;", "rs");
        assert_eq!(deps, vec!["foo.rs".to_string()]);
    }

    #[test]
    fn extract_local_imports_rust_mod() {
        let deps = extract_local_imports("mod helper;", "rs");
        assert_eq!(deps, vec!["helper.rs".to_string()]);
    }

    #[test]
    fn extract_local_imports_skips_std_and_crate() {
        // Both std::* and crate::* are external; should NOT generate deps.
        assert!(extract_local_imports("use std::collections::HashMap;", "rs").is_empty());
        assert!(extract_local_imports("use crate::config::Config;", "rs").is_empty());
    }

    #[test]
    fn extract_local_imports_skips_self_and_super() {
        // `use self::foo;` and `use super::foo;` reference the current or
        // parent module — no external file dep. Previously these emitted
        // bogus `self.rs` / `super.rs` deps.
        assert!(extract_local_imports("use self::helper;", "rs").is_empty());
        assert!(extract_local_imports("use super::parent_mod;", "rs").is_empty());
    }

    #[test]
    fn extract_local_imports_rust_inline_module_has_no_file() {
        // `mod foo { ... }` is an inline module — no external file dep.
        // Previously this emitted a bogus `foo.rs`.
        assert!(extract_local_imports("mod foo { /* inline */ }", "rs").is_empty());
    }

    #[test]
    fn extract_local_imports_rust_braced_import_group() {
        // `use {a, b};` is a globbed import group — first token is `{a,`,
        // which starts with `{` and must be skipped.
        assert!(extract_local_imports("use {foo, bar};", "rs").is_empty());
    }

    #[test]
    fn extract_local_imports_rust_use_as_rename() {
        // `use foo::Bar as Baz;` — the rename doesn't change the file dep.
        let deps = extract_local_imports("use foo::Bar as Baz;", "rs");
        assert_eq!(deps, vec!["foo.rs".to_string()]);
    }

    #[test]
    fn extract_local_imports_python_relative() {
        // Relative imports must be skipped — they refer to the current package,
        // not an external file. Previously `trim_end_matches('.')` on a bare
        // "." produced "" which slipped past the starts_with('.') check and
        // emitted a bogus dependency.
        assert!(extract_local_imports("from . import util", "py").is_empty());
        // Multi-dot relative (parent package) also skipped.
        assert!(extract_local_imports("from .. import sibling", "py").is_empty());

        // Absolute import: `from helpers import foo` — `split_whitespace().nth(1)`
        // is the bare module name `helpers`. Function appends `.py` without
        // converting dotted paths (e.g. `from pkg.foo import x` would also
        // just emit `pkg.py` — a separate limitation).
        let deps = extract_local_imports("from helpers import foo", "py");
        assert_eq!(deps, vec!["helpers.py".to_string()]);
    }

    #[test]
    fn extract_local_imports_python_relative_with_trailing_dot() {
        // Edge: `from .foo import x` — single relative segment followed by name.
        // The first token after `from` starts with `.` and must be skipped.
        assert!(extract_local_imports("from .sibling import x", "py").is_empty());
    }

    #[test]
    fn extract_local_imports_python_dotted_package_emits_one_dep() {
        // `from pkg.mod import x` — `nth(1)` is `pkg.mod`. The function does
        // convert the dotted path: `".".replace(".", "/")` → `"pkg/mod"`,
        // then appends `.py`.
        let deps = extract_local_imports("from pkg.mod import x", "py");
        assert_eq!(deps, vec!["pkg/mod.py".to_string()]);
    }

    #[test]
    fn extract_local_imports_javascript_extracts_relative_path() {
        let deps = extract_local_imports("import x from './utils.js';", "ts");
        assert_eq!(deps, vec!["./utils.js".to_string()]);
        let deps = extract_local_imports("const x = require('../shared');", "js");
        assert_eq!(deps, vec!["../shared".to_string()]);
    }

    #[test]
    fn extract_local_imports_skips_unrelated_lines() {
        // Line that doesn't look like an import should produce no deps.
        assert!(extract_local_imports("let x = 1;", "rs").is_empty());
        assert!(extract_local_imports("def hello(): pass", "py").is_empty());
        assert!(extract_local_imports("console.log('hi');", "ts").is_empty());
    }

    #[test]
    fn extract_local_imports_unsupported_ext_returns_empty() {
        assert!(extract_local_imports("use foo;", "c").is_empty());
        assert!(extract_local_imports("use foo;", "hpp").is_empty());
    }
}
