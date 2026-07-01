//! search_replace: find and replace text across many files at once.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::Path;

pub struct SearchReplace;

#[derive(Deserialize)]
struct Args {
    search: String,
    replace: String,
    #[serde(default)]
    glob: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    regex: bool,
    #[serde(default)]
    dry_run: bool,
}

#[async_trait]
impl Tool for SearchReplace {
    fn name(&self) -> &str {
        "search_replace"
    }
    fn description(&self) -> &str {
        "Find and replace text across many files at once. Supports literal or regex matching with $1/$2 capture groups. Use dry_run=true to preview without modifying."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "search": { "type": "string", "description": "Text or regex pattern to find" },
                "replace": { "type": "string", "description": "Replacement text (use $1/$2 for regex captures)" },
                "glob": { "type": "string", "description": "File pattern to limit scope (e.g. '*.rs', 'src/**/*.ts')" },
                "path": { "type": "string", "description": "Directory to search in (default: current dir)" },
                "regex": { "type": "boolean", "description": "Use regex matching (default false = literal)" },
                "dry_run": { "type": "boolean", "description": "Preview only, don't modify files (default false)" }
            },
            "required": ["search", "replace"]
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());
        let base_path = Path::new(&base);

        let re = if args.regex {
            Regex::new(&args.search).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("invalid regex: {}", e))
            })?
        } else {
            Regex::new(&regex::escape(&args.search)).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("regex error: {}", e))
            })?
        };

        let mut results = Vec::new();
        let mut total_replacements = 0usize;
        let mut total_files = 0usize;

        search_and_replace_dir(
            base_path,
            &re,
            &args.replace,
            args.glob.as_deref(),
            args.dry_run,
            &mut results,
            &mut total_replacements,
            &mut total_files,
        )
        .await;

        if results.is_empty() {
            Ok("No matches found".to_string())
        } else {
            let mut out = results.join("\n");
            if args.dry_run {
                out.push_str(&format!(
                    "\n\n[dry run] Would replace {} occurrences in {} files",
                    total_replacements, total_files
                ));
            } else {
                out.push_str(&format!(
                    "\n\nReplaced {} occurrences in {} files",
                    total_replacements, total_files
                ));
            }
            Ok(out)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn search_and_replace_dir(
    dir: &Path,
    re: &Regex,
    replace: &str,
    glob_pattern: Option<&str>,
    dry_run: bool,
    results: &mut Vec<String>,
    total_replacements: &mut usize,
    total_files: &mut usize,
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
                    "target" | "node_modules" | ".git" | "__pycache__"
                )
            {
                continue;
            }
            Box::pin(search_and_replace_dir(
                &path,
                re,
                replace,
                glob_pattern,
                dry_run,
                results,
                total_replacements,
                total_files,
            ))
            .await;
        } else if ft.is_file() {
            // Check glob filter.
            if let Some(pattern) = glob_pattern {
                if let Ok(glob) = glob::Pattern::new(pattern) {
                    let rel = path.to_string_lossy();
                    if !glob.matches(&rel) {
                        continue;
                    }
                }
            }
            process_file(
                &path,
                re,
                replace,
                dry_run,
                results,
                total_replacements,
                total_files,
            )
            .await;
        }
    }
}

async fn process_file(
    path: &Path,
    re: &Regex,
    replace: &str,
    dry_run: bool,
    results: &mut Vec<String>,
    total_replacements: &mut usize,
    total_files: &mut usize,
) {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return,
    };

    let mut file_replacements = 0usize;
    let mut new_content = String::new();
    let mut last_end = 0usize;

    for cap in re.captures_iter(&content) {
        let m = cap.get(0).unwrap();
        file_replacements += 1;

        new_content.push_str(&content[last_end..m.start()]);

        // Expand $1, $2, etc. in the replacement string.
        let mut expanded = replace.to_string();
        for i in 1..=cap.len() {
            if let Some(group) = cap.get(i) {
                expanded = expanded.replace(&format!("${}", i), group.as_str());
            }
        }
        new_content.push_str(&expanded);
        last_end = m.end();
    }

    if file_replacements == 0 {
        return;
    }

    new_content.push_str(&content[last_end..]);

    results.push(format!(
        "{}: {} replacement(s)",
        path.display(),
        file_replacements
    ));
    *total_replacements += file_replacements;
    *total_files += 1;

    if !dry_run {
        let _ = tokio::fs::write(path, &new_content).await;
    }
}
