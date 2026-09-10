//! 行级文本搜索（grep 风格），serve HTTP 端点与桌面端共用的检索语义。
//!
//! 从 desktop `src-tauri/src/commands/global_search.rs` 移植：
//! 字面量模式转义正则元字符；正则模式直接编译用户输入（非法正则报错，
//! 不悄悄退化为字面量）；列号/前后文按字符偏移计算，CJK 行不错位。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;

/// 单条命中。JSON 字段（snake_case）与前端共享类型 SearchResult 一一对应。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct TextHit {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub text: String,
    pub before: String,
    pub after: String,
}

/// 在 `root` 下做行级内容搜索。同步阻塞 IO，调用方（HTTP/Tauri）负责
/// 放进 `spawn_blocking`。
pub fn search_text(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    regex_mode: bool,
) -> Result<Vec<TextHit>, String> {
    let pattern = if regex_mode {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| format!("正则表达式无效: {e}"))?;

    let mut results: Vec<TextHit> = Vec::new();
    let max_results = 200;
    // 资源上限：目录遍历与单文件读取必须有界，防止大仓库/超大文件放大内存与耗时。
    const MAX_SCANNED_FILES: usize = 20_000;
    const MAX_FILE_SIZE: u64 = 512 * 1024;
    const MAX_LINE_CHARS: usize = 500;
    let mut scanned_files: usize = 0;

    let code_exts = [
        "py", "rs", "js", "ts", "tsx", "jsx", "vue", "html", "css", "scss", "json", "md", "xml",
        "yaml", "yml", "toml", "sh", "go", "java", "c", "cpp", "h", "sql", "txt",
    ];

    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if results.len() >= max_results {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            if results.len() >= max_results {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if matches!(
                    name.as_str(),
                    "node_modules"
                        | "target"
                        | "__pycache__"
                        | ".git"
                        | "dist"
                        | "build"
                        | ".venv"
                        | "venv"
                ) {
                    continue;
                }
                queue.push_back(path);
            } else {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !code_exts.contains(&ext) {
                    continue;
                }
                scanned_files += 1;
                if scanned_files > MAX_SCANNED_FILES {
                    return Ok(results);
                }
                if entry
                    .metadata()
                    .map(|meta| meta.len() > MAX_FILE_SIZE)
                    .unwrap_or(false)
                {
                    continue;
                }
                let rel = path.strip_prefix(root).unwrap_or(&path);
                let file_path = rel.to_string_lossy().replace('\\', "/");
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (line_num, line) in content.lines().enumerate() {
                        if results.len() >= max_results {
                            break;
                        }
                        // find 返回字节偏移；命中位置同时用于匹配判定与列计算。
                        let Some(m) = re.find(line) else {
                            continue;
                        };
                        let col_byte = m.start();
                        // col_byte 是匹配起始的字节偏移（必为 char 边界），
                        // 列号/前后文都按字符计算，中文行才不会错位。
                        let col_char = line[..col_byte].chars().count();
                        let chars: Vec<char> = line.chars().collect();
                        let before_start = col_char.saturating_sub(30);
                        let before: String = chars[before_start..col_char].iter().collect();
                        let after_end = (col_char + 60).min(chars.len());
                        let after: String = chars[col_char..after_end].iter().collect();
                        // 命中行可能是 minified 长行：text 截断，避免单条结果放大内存。
                        let trimmed = line.trim();
                        let text: String = if trimmed.chars().count() > MAX_LINE_CHARS {
                            let mut head: String = trimmed.chars().take(MAX_LINE_CHARS).collect();
                            head.push('…');
                            head
                        } else {
                            trimmed.to_string()
                        };
                        results.push(TextHit {
                            file: file_path.clone(),
                            line: (line_num + 1) as u32,
                            column: col_char as u32 + 1,
                            text,
                            before,
                            after,
                        });
                    }
                }
            }
        }
    }

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_and_context_use_char_offsets_for_cjk() {
        // 中文前缀行：字节偏移远大于字符偏移，列号/前后文必须按字符算。
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "你好世界 target 出现\n").unwrap();
        let results = search_text(tmp.path(), "target", true, false).unwrap();
        assert_eq!(results.len(), 1);
        let r = &results[0];
        assert_eq!(r.column, 6, "列号应为字符偏移+1（4 个汉字 + 空格后）");
        assert_eq!(r.before, "你好世界 ");
        assert!(
            r.after.starts_with("target"),
            "after 应从匹配处开始: {}",
            r.after
        );
    }

    #[test]
    fn regex_mode_uses_real_regex() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "foo123bar\nfoobar\nfoo baz qux\n").unwrap();
        let results = search_text(tmp.path(), "foo.*bar", true, true).unwrap();
        let lines: Vec<u32> = results.iter().map(|r| r.line).collect();
        assert_eq!(lines, vec![1, 2], "应匹配 1、2 两行: {lines:?}");
    }

    #[test]
    fn regex_mode_invalid_pattern_returns_error() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "anything\n").unwrap();
        let err = search_text(tmp.path(), "([", true, true).err().unwrap();
        assert!(err.contains("正则表达式无效"), "错误信息不符: {err}");
    }

    #[test]
    fn regex_mode_case_insensitive_flag() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "Hello World\nhello again\n").unwrap();
        let results = search_text(tmp.path(), "hello", false, true).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].column, 1);
    }

    #[test]
    fn literal_mode_escapes_regex_metacharacters() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "abc\na.c\n").unwrap();
        let results = search_text(tmp.path(), "a.c", true, false).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].line, 2);
    }

    #[test]
    fn skips_ignored_directories_and_unknown_extensions() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(tmp.path().join("target")).unwrap();
        std::fs::write(tmp.path().join("target/hit.txt"), "needle\n").unwrap();
        std::fs::write(tmp.path().join("bin_blob.bin"), "needle\n").unwrap();
        std::fs::write(tmp.path().join("ok.txt"), "needle\n").unwrap();
        let results = search_text(tmp.path(), "needle", true, false).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].file, "ok.txt");
    }

    #[test]
    fn skips_files_over_the_size_limit() {
        let tmp = tempfile::TempDir::new().unwrap();
        let big = "needle\n".repeat(100_000);
        std::fs::write(tmp.path().join("big.txt"), &big).unwrap();
        std::fs::write(tmp.path().join("ok.txt"), "needle\n").unwrap();
        let results = search_text(tmp.path(), "needle", true, false).unwrap();
        assert_eq!(results.len(), 1, "超过大小上限的文件应被跳过");
        assert_eq!(results[0].file, "ok.txt");
    }

    #[test]
    fn truncates_overlong_hit_lines() {
        let tmp = tempfile::TempDir::new().unwrap();
        let long = format!("needle{}", "x".repeat(4_000));
        std::fs::write(tmp.path().join("long.txt"), long).unwrap();
        let results = search_text(tmp.path(), "needle", true, false).unwrap();
        assert_eq!(results.len(), 1);
        assert!(results[0].text.chars().count() <= 501);
        assert!(results[0].text.ends_with('…'));
    }
}
