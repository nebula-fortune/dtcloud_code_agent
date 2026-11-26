//! `search_replace`: find and replace text across many files at once.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use regex::Regex;
use serde::Deserialize;
use std::path::{Path, PathBuf};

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
        let base_path = PathBuf::from(&base);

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

        // RFC batch10 S2锛氭枃浠跺彂鐜版崲 `ignore` 搴曞骇锛堜笌 grep_tool 鍏辩敤
        // walk::collect_files锛岄殣钘?.git/target/node_modules 璺宠繃璇箟涓€鑷达級锛?
        // 閫愭枃浠跺鐞嗕繚鎸?async锛坧rocess_file 璧?tokio 鍐欑洏锛夈€傛棫瀹炵幇鏃犳埅鏂?
        // 涓婇檺涓庡彇娑堥€氶亾锛岀淮鎸佷笉鍙樸€?
        let glob_pattern = args.glob.clone();
        let (files, _walk_truncated) = {
            let root = base_path.clone();
            tokio::task::spawn_blocking(move || {
                let out = crate::walk::collect_files(
                    &root,
                    None,
                    None,
                    &["target", "node_modules", "__pycache__"],
                    &tokio_util::sync::CancellationToken::new(),
                );
                (out.files, out.truncated)
            })
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("walk task failed: {e}"))
            })?
        };
        for path in files {
            // glob 杩囨护鎸夋枃浠跺悕鍖归厤锛堝師璇箟锛歚*.rs` 瀵逛换鎰忔繁搴︾敓鏁堬級銆?
            if let Some(pattern) = &glob_pattern {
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
                &re,
                &args.replace,
                args.dry_run,
                &mut results,
                &mut total_replacements,
                &mut total_files,
            )
            .await?;
        }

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
                crate::fs_atomic::symlink_refusal(&path.to_string_lossy(), &e).unwrap_or_else(
                    || {
                        dtcloud_code_core::error::CoreError::ToolError(format!(
                            "failed to write {}: {e}",
                            path.display()
                        ))
                    },
                )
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

    /// S5 回归锁定：walk 用 `entry.file_type()`（lstat 语义）判定，
    /// symlink 目录不递归、symlink 文件不处理——外部文件永不被动。
    /// Windows 无特权建不了 symlink，行为由同一分支的 lstat 语义保证。
    #[cfg(unix)]
    #[tokio::test]
    async fn search_replace_walk_skips_symlinks() {
        let dir = unique_tmp_dir("symlink-walk");
        std::fs::write(dir.join("real.txt"), "needle here\n").unwrap();

        // 外部文件 + 外部目录（含 needle），经 symlink 指入。放在临时根的
        // 唯一子目录里，避免与其他并发测试同名冲突。
        let outside_root = dir
            .parent()
            .unwrap()
            .join(format!("sr-outside-{}", std::process::id()));
        std::fs::create_dir_all(&outside_root).unwrap();
        let outside_file = outside_root.join("outside.txt");
        std::fs::write(&outside_file, "needle outside\n").unwrap();
        let outside_dir = outside_root.join("outside-dir");
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(outside_dir.join("deep.txt"), "needle deep\n").unwrap();

        std::os::unix::fs::symlink(&outside_file, dir.join("file-link.txt")).unwrap();
        std::os::unix::fs::symlink(&outside_dir, dir.join("dir-link")).unwrap();

        let out = SearchReplace
            .execute(serde_json::json!({
                "search": "needle",
                "replace": "REPLACED",
                "glob": "*.txt",
                "path": dir.to_str().unwrap(),
            }))
            .await
            .unwrap();

        // 只有真身被替换；经 symlink 的外部文件/目录原封不动。
        assert!(out.contains("1 file"), "got: {out}");
        assert_eq!(
            std::fs::read_to_string(&outside_file).unwrap(),
            "needle outside\n"
        );
        assert_eq!(
            std::fs::read_to_string(outside_dir.join("deep.txt")).unwrap(),
            "needle deep\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("real.txt")).unwrap(),
            "REPLACED here\n"
        );

        let _ = std::fs::remove_dir_all(&outside_root);
    }
}
