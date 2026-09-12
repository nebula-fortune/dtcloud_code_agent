//! `blast_radius`: estimate the impact of changing a file (who depends on it, transitively).

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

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
    fn parallel_safe(&self) -> bool {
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

        // BFS from target. Normalize to a canonical key (file basename) so the
        // lookup matches rev_graph keys, which are basenamed import strings.
        let target_display = target.display().to_string();
        let target_str = normalize_key(&target_display);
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
        result.push_str(&format!("Blast radius for: {target_display}\n\n"));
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

/// Canonical graph key: reduce any path or import string to its file name
/// (basename). Import strings vary by language (`foo.rs`, `pkg/mod.py`,
/// `./utils.js`, `../shared`); `file_name()` collapses all of them — and a
/// file's full path reduced the same way — onto the same basename, which is
/// what lets `rev_graph.get(&target_str)` actually hit. Falls back to the
/// original string when no basename can be derived.
fn normalize_key(s: &str) -> String {
    Path::new(s)
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.to_string())
        .unwrap_or_else(|| s.to_string())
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
            let file_key = normalize_key(&file_str);
            // Find imports that reference other local files.
            for line in content.lines() {
                for dep in extract_local_imports(line, ext) {
                    // Normalize the import string to the same basename form as
                    // the file key, so the reversed graph can be keyed by the
                    // dependee's canonical name (e.g. "foo.rs" matches both a
                    // Rust `use foo::..` dep and the file `foo.rs`).
                    graph
                        .entry(file_key.clone())
                        .or_default()
                        .push(normalize_key(&dep));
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

static JS_IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"['"](\.{1,2}/.+?)['"]"#).expect("valid static regex literal"));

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

    #[test]
    fn normalize_key_collapses_paths_and_imports_to_basename() {
        // Full path, bare filename, and dotted/relative import strings all
        // reduce to the same basename — the core invariant the bug fix relies on.
        assert_eq!(normalize_key("/abs/path/foo.rs"), "foo.rs");
        assert_eq!(normalize_key("foo.rs"), "foo.rs");
        assert_eq!(normalize_key("pkg/mod.py"), "mod.py");
        assert_eq!(normalize_key("./utils.js"), "utils.js");
        assert_eq!(normalize_key("../shared"), "shared");
    }

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-blast-{}-{}-{}",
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
    async fn blast_radius_counts_transitive_dependents() {
        // Chain: top.rs → mid.rs → leaf.rs. Changing leaf should ripple to
        // mid (depth 1) and top (depth 2). Before the key-normalization fix,
        // rev_graph keys were raw import strings (e.g. "leaf.rs") while the
        // lookup used the target's full path, so depth1/2/3 were always 0.
        let dir = unique_tmp_dir("chain");
        std::fs::write(dir.join("leaf.rs"), "pub fn leaf() {}\n").unwrap();
        std::fs::write(
            dir.join("mid.rs"),
            "use leaf::leaf;\nmod leaf;\npub fn mid() { leaf(); }\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("top.rs"),
            "use mid::mid;\nmod mid;\npub fn top() { mid(); }\n",
        )
        .unwrap();

        let out = BlastRadius
            .execute(serde_json::json!({
                "file": dir.join("leaf.rs").to_str().unwrap(),
            }))
            .await
            .unwrap();

        assert!(out.contains("Direct dependents (depth 1): 1"), "got: {out}");
        assert!(out.contains("→ mid.rs"), "got: {out}");
        assert!(
            out.contains("Indirect dependents (depth 2): 1"),
            "got: {out}"
        );
        assert!(out.contains("→ top.rs"), "got: {out}");
        assert!(out.contains("Deeper dependents (depth 3): 0"), "got: {out}");
        assert!(out.contains("Total impacted files: 2"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn blast_radius_no_dependents_for_orphan() {
        // Negative case: a file nothing imports must report zero impact.
        let dir = unique_tmp_dir("orphan");
        std::fs::write(dir.join("lonely.rs"), "fn x() {}\n").unwrap();
        std::fs::write(dir.join("main.rs"), "fn main() {}\n").unwrap();

        let out = BlastRadius
            .execute(serde_json::json!({
                "file": dir.join("lonely.rs").to_str().unwrap(),
            }))
            .await
            .unwrap();

        assert!(out.contains("Direct dependents (depth 1): 0"), "got: {out}");
        assert!(out.contains("Total impacted files: 0"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
