//! `file_deps`: show a file's dependencies (imports) and dependents (who imports it).

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use regex::Regex;
use serde::Deserialize;

use std::path::{Path, PathBuf};

/// Cached per-language import patterns, keyed by extension. Previously
/// `parse_imports` rebuilt the Vec<Regex> on every file scanned.
fn import_patterns(ext: &str) -> Option<&'static [Regex]> {
    static RS: Lazy<Vec<Regex>> = Lazy::new(|| {
        vec![
            Regex::new(r"use\s+([^;]+)").unwrap(),
            Regex::new(r"mod\s+(\w+)").unwrap(),
        ]
    });
    static PY: Lazy<Vec<Regex>> =
        Lazy::new(|| vec![Regex::new(r"^(?:from|import)\s+(.+?)(?:\s+import|\s*$)").unwrap()]);
    static JS: Lazy<Vec<Regex>> = Lazy::new(|| {
        vec![
            Regex::new(r#"import\s+.+\s+from\s+['"](.+?)['"]"#).unwrap(),
            Regex::new(r#"require\s*\(\s*['"](.+?)['"]\s*\)"#).unwrap(),
        ]
    });
    static GO: Lazy<Vec<Regex>> = Lazy::new(|| {
        vec![
            Regex::new(r#"import\s+"(.+?)""#).unwrap(),
            Regex::new(r#""(.+?)""#).unwrap(), // multi-line import block
        ]
    });
    static JAVA: Lazy<Vec<Regex>> = Lazy::new(|| vec![Regex::new(r"import\s+(.+?);").unwrap()]);

    match ext {
        "rs" => Some(&RS),
        "py" => Some(&PY),
        "ts" | "tsx" | "js" | "jsx" => Some(&JS),
        "go" => Some(&GO),
        "java" => Some(&JAVA),
        _ => None,
    }
}

pub struct FileDeps;

#[derive(Deserialize)]
struct Args {
    file: String,
}

#[async_trait]
impl Tool for FileDeps {
    fn name(&self) -> &'static str {
        "file_deps"
    }
    fn description(&self) -> &'static str {
        "Show a file's dependencies: which files it USES (imports) and which files USE it (importers)."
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

        // Parse imports from the target file.
        let uses = parse_imports(&target).await;

        // Scan project for files that import the target.
        let importers = find_importers(&base, &target).await;

        let mut result = String::new();
        result.push_str(&format!("File: {}\n", target.display()));

        result.push_str(&format!("\nUses ({}):\n", uses.len()));
        if uses.is_empty() {
            result.push_str("  (none)\n");
        } else {
            for u in &uses {
                result.push_str(&format!("  → {u}\n"));
            }
        }

        result.push_str(&format!("\nUsed by ({}):\n", importers.len()));
        if importers.is_empty() {
            result.push_str("  (none)\n");
        } else {
            for i in &importers {
                result.push_str(&format!("  ← {i}\n"));
            }
        }

        Ok(result)
    }
}

async fn parse_imports(path: &Path) -> Vec<String> {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");

    let patterns = match import_patterns(ext) {
        Some(p) => p,
        None => return Vec::new(),
    };

    let mut imports = Vec::new();
    for line in content.lines() {
        for re in patterns {
            if let Some(caps) = re.captures(line) {
                if let Some(m) = caps.get(1) {
                    imports.push(m.as_str().trim().to_string());
                }
            }
        }
    }
    imports
}

async fn find_importers(dir: &Path, target: &Path) -> Vec<String> {
    let target_name = target
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    if target_name.is_empty() {
        return Vec::new();
    }

    let mut importers = Vec::new();
    scan_dir_for_import(dir, &target_name, &mut importers).await;
    importers
}

async fn scan_dir_for_import(dir: &Path, target_name: &str, importers: &mut Vec<String>) {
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
            Box::pin(scan_dir_for_import(&path, target_name, importers)).await;
        } else if ft.is_file() {
            let content = match tokio::fs::read_to_string(&path).await {
                Ok(c) => c,
                Err(_) => continue,
            };
            if content.contains(target_name) {
                importers.push(path.display().to_string());
            }
        }
    }
}
