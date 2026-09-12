//! `file_deps`: show a file's dependencies (imports) and dependents (who imports it).

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

use std::path::{Path, PathBuf};

/// Cached per-language import patterns, keyed by extension. Previously
/// `parse_imports` rebuilt the Vec<Regex> on every file scanned.
fn import_patterns(ext: &str) -> Option<&'static [Regex]> {
    static RS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        vec![
            Regex::new(r"use\s+([^;]+)").expect("valid static regex literal"),
            Regex::new(r"mod\s+(\w+)").expect("valid static regex literal"),
        ]
    });
    static PY: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        vec![Regex::new(r"^(?:from|import)\s+(.+?)(?:\s+import|\s*$)")
            .expect("valid static regex literal")]
    });
    static JS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        vec![
            Regex::new(r#"import\s+.+\s+from\s+['"](.+?)['"]"#)
                .expect("valid static regex literal"),
            Regex::new(r#"require\s*\(\s*['"](.+?)['"]\s*\)"#).expect("valid static regex literal"),
        ]
    });
    static GO: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        vec![
            Regex::new(r#"import\s+"(.+?)""#).expect("valid static regex literal"),
            Regex::new(r#""(.+?)""#).expect("valid static regex literal"), // multi-line import block
        ]
    });
    static JAVA: LazyLock<Vec<Regex>> =
        LazyLock::new(|| vec![Regex::new(r"import\s+(.+?);").expect("valid static regex literal")]);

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
    fn parallel_safe(&self) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-fdeps-{}-{}-{}",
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
    async fn file_deps_reports_uses_and_importers_for_rust() {
        let dir = unique_tmp_dir("rust");
        std::fs::write(dir.join("helper.rs"), "pub fn x() {}\n").unwrap();
        std::fs::write(
            dir.join("main.rs"),
            "use helper::x;\nmod helper;\nfn main() { x(); }\n",
        )
        .unwrap();
        std::fs::write(dir.join("other.rs"), "use helper::y;\n").unwrap();

        let out = FileDeps
            .execute(serde_json::json!({
                "file": dir.join("helper.rs").to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("Uses"), "got: {out}");
        assert!(out.contains("Used by"), "got: {out}");
        // main.rs imports helper, so should appear in "Used by".
        assert!(out.contains("main.rs"), "got: {out}");
        // other.rs also imports helper (substring match).
        assert!(out.contains("other.rs"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn file_deps_reports_none_for_orphan_file() {
        let dir = unique_tmp_dir("orphan");
        std::fs::write(dir.join("lonely.rs"), "fn x() {}\n").unwrap();

        let out = FileDeps
            .execute(serde_json::json!({
                "file": dir.join("lonely.rs").to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("(none)"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn file_deps_skips_target_node_modules() {
        let dir = unique_tmp_dir("skip");
        std::fs::write(dir.join("helper.rs"), "pub fn x() {}\n").unwrap();
        std::fs::create_dir(dir.join("target")).unwrap();
        std::fs::write(dir.join("target/noise.rs"), "use helper;\n").unwrap();
        std::fs::write(dir.join("visible.rs"), "use helper;\n").unwrap();

        let out = FileDeps
            .execute(serde_json::json!({
                "file": dir.join("helper.rs").to_str().unwrap(),
            }))
            .await
            .unwrap();
        // target/noise.rs must NOT appear in Used by (whole-word match includes 'helper' too).
        assert!(!out.contains("noise.rs"), "must skip target/: {out}");
        assert!(out.contains("visible.rs"), "got: {out}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn file_deps_invalid_args_errors() {
        let err = FileDeps
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
