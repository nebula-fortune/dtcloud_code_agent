//! `search_replace`: find and replace text across many files at once.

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
    fn name(&self) -> &'static str {
        "search_replace"
    }
    fn description(&self) -> &'static str {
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
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let base = args.path.unwrap_or_else(|| ".".to_string());
        let base_path = Path::new(&base);

        let re = if args.regex {
            Regex::new(&args.search).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "invalid regex: {e} Recovery: fix the pattern (regex crate syntax, no lookbehind/lookahead) or set regex=false to match literally. First 80 chars: {:?}",
                    args.search.chars().take(80).collect::<String>()
                ))
            })?
        } else {
            Regex::new(&regex::escape(&args.search)).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("regex error: {e}"))
            })?
        };

        let mut results = Vec::new();
        let mut total_replacements = 0usize;
        let mut total_files = 0usize;

        search_and_replace_dir(SearchContext {
            dir: base_path,
            re: &re,
            replace: &args.replace,
            glob_pattern: args.glob.as_deref(),
            dry_run: args.dry_run,
            results: &mut results,
            total_replacements: &mut total_replacements,
            total_files: &mut total_files,
        })
        .await?;

        if results.is_empty() {
            Ok("No matches found".to_string())
        } else {
            let mut out = results.join("\n");
            if args.dry_run {
                out.push_str(&format!(
                    "\n\n[dry run] Would replace {total_replacements} occurrences in {total_files} files"
                ));
            } else {
                out.push_str(&format!(
                    "\n\nReplaced {total_replacements} occurrences in {total_files} files"
                ));
            }
            Ok(out)
        }
    }
}

/// Context for recursive search-and-replace traversal.
struct SearchContext<'a> {
    dir: &'a Path,
    re: &'a Regex,
    replace: &'a str,
    glob_pattern: Option<&'a str>,
    dry_run: bool,
    results: &'a mut Vec<String>,
    total_replacements: &'a mut usize,
    total_files: &'a mut usize,
}

async fn search_and_replace_dir(ctx: SearchContext<'_>) -> Result<()> {
    let SearchContext {
        dir,
        re,
        replace,
        glob_pattern,
        dry_run,
        results,
        total_replacements,
        total_files,
    } = ctx;
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return Ok(()),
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
            Box::pin(search_and_replace_dir(SearchContext {
                dir: &path,
                re,
                replace,
                glob_pattern,
                dry_run,
                results,
                total_replacements,
                total_files,
            }))
            .await?;
        } else if ft.is_file() {
            // Check glob filter: match against the file name so that patterns
            // like `*.rs` work regardless of how deep the file is nested.
            if let Some(pattern) = glob_pattern {
                if let Ok(glob) = glob::Pattern::new(pattern) {
                    let matches_name = path
                        .file_name()
                        .map(|name| glob.matches(&name.to_string_lossy()))
                        .unwrap_or(false);
                    if !matches_name {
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
            .await?;
        }
    }
    Ok(())
}

async fn process_file(
    path: &Path,
    re: &Regex,
    replace: &str,
    dry_run: bool,
    results: &mut Vec<String>,
    total_replacements: &mut usize,
    total_files: &mut usize,
) -> Result<()> {
    let content = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(_) => return Ok(()),
    };

    let mut file_replacements = 0usize;
    let mut new_content = String::new();
    let mut last_end = 0usize;

    for cap in re.captures_iter(&content) {
        // Group 0 is the whole match and always exists when a capture is
        // yielded, but handle a None gracefully instead of panicking.
        let Some(m) = cap.get(0) else {
            continue;
        };
        file_replacements += 1;

        new_content.push_str(&content[last_end..m.start()]);

        // Expand $1, $2, etc. in the replacement string.
        let mut expanded = replace.to_string();
        for i in 1..=cap.len() {
            if let Some(group) = cap.get(i) {
                expanded = expanded.replace(&format!("${i}"), group.as_str());
            }
        }
        new_content.push_str(&expanded);
        last_end = m.end();
    }

    if file_replacements == 0 {
        return Ok(());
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
        crate::fs_atomic::atomic_write(path, new_content.as_bytes())
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "failed to write {}: {e}",
                    path.display()
                ))
            })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-sr-{}-{}-{}",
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
    async fn search_replace_literal_replaces_in_matching_files() {
        let dir = unique_tmp_dir("literal");
        std::fs::write(dir.join("a.txt"), "alpha beta\nalpha beta\n").unwrap();
        std::fs::write(dir.join("b.txt"), "alpha\n").unwrap();
        std::fs::write(dir.join("c.md"), "alpha\n").unwrap();

        let out = SearchReplace
            .execute(serde_json::json!({
                "search": "alpha",
                "replace": "ALPHA",
                "glob": "*.txt",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(
            out.contains("Replaced 3 occurrences in 2 files"),
            "got: {out}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "ALPHA beta\nALPHA beta\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("b.txt")).unwrap(),
            "ALPHA\n"
        );
        // Glob filter excluded .md.
        assert_eq!(
            std::fs::read_to_string(dir.join("c.md")).unwrap(),
            "alpha\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_replace_regex_uses_capture_groups() {
        let dir = unique_tmp_dir("regex");
        std::fs::write(dir.join("a.txt"), "name=Alice\nname=Bob\n").unwrap();

        let out = SearchReplace
            .execute(serde_json::json!({
                "search": r"name=(\w+)",
                "replace": "user=$1",
                "regex": true,
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("Replaced 2 occurrences"), "got: {out}");
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "user=Alice\nuser=Bob\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_replace_dry_run_does_not_modify_files() {
        let dir = unique_tmp_dir("dryrun");
        std::fs::write(dir.join("a.txt"), "hello\n").unwrap();
        let out = SearchReplace
            .execute(serde_json::json!({
                "search": "hello",
                "replace": "world",
                "dry_run": true,
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert!(out.contains("dry run"), "got: {out}");
        assert!(out.contains("Would replace 1 occurrence"), "got: {out}");
        // File unchanged.
        assert_eq!(
            std::fs::read_to_string(dir.join("a.txt")).unwrap(),
            "hello\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_replace_no_match_returns_no_matches() {
        let dir = unique_tmp_dir("none");
        std::fs::write(dir.join("a.txt"), "alpha\n").unwrap();
        let out = SearchReplace
            .execute(serde_json::json!({
                "search": "zzz-no-match",
                "replace": "x",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();
        assert_eq!(out, "No matches found");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_replace_invalid_regex_errors() {
        let dir = unique_tmp_dir("badregex");
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        let err = SearchReplace
            .execute(serde_json::json!({
                "search": "(unclosed",
                "replace": "y",
                "regex": true,
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid regex"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_replace_invalid_args_errors() {
        let err = SearchReplace
            .execute(serde_json::json!({ "search": "x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
