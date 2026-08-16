//! 全局搜索命令。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone)]
pub struct SearchResult {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub text: String,
    pub before: String,
    pub after: String,
}

/// 全局搜索（grep 风格）。
#[tauri::command]
pub async fn global_search(
    root_path: String,
    query: String,
    case_sensitive: bool,
    regex_mode: bool,
) -> Result<Vec<SearchResult>, String> {
    let root = PathBuf::from(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    // 目录遍历 + 全文读取是同步阻塞 IO，移出 tokio worker。
    tokio::task::spawn_blocking(move || {
        run_search(&root, &root_path, &query, case_sensitive, regex_mode)
    })
    .await
    .map_err(|e| format!("搜索任务失败: {e}"))?
}

fn run_search(
    root: &Path,
    root_path: &str,
    query: &str,
    case_sensitive: bool,
    regex_mode: bool,
) -> Result<Vec<SearchResult>, String> {
    // 正则模式直接编译用户输入，非法正则返回明确错误；
    // 字面量模式转义后复用同一引擎，大小写不敏感用 flag 一次解决，
    // 避免逐行 to_lowercase() 重复分配。
    let pattern = if regex_mode {
        query.to_string()
    } else {
        regex::escape(query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| format!("正则表达式无效: {e}"))?;

    let mut results: Vec<SearchResult> = Vec::new();
    let max_results = 200;

    let code_exts = [
        "py", "rs", "js", "ts", "tsx", "jsx", "vue", "html", "css", "scss", "json", "md", "xml",
        "yaml", "yml", "toml", "sh", "go", "java", "c", "cpp", "h", "sql", "txt",
    ];

    let mut queue: VecDeque<PathBuf> = VecDeque::new();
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
                let file_path = path.to_string_lossy().to_string();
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
                        results.push(SearchResult {
                            file: file_path.replace(&format!("{root_path}/"), ""),
                            line: (line_num + 1) as u32,
                            column: col_char as u32 + 1,
                            text: line.trim().to_string(),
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
        // 中文前缀行：字节偏移远大于字符偏移，修复前 column/before/after 全错。
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "你好世界 target 出现\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let results = run_search(tmp.path(), &root, "target", true, false).unwrap();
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
        // `foo.*bar` 应作为真正的正则匹配，而非退化为 contains("foobar")。
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.rs");
        std::fs::write(&file, "foo123bar\nfoobar\nfoo baz qux\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let results = run_search(tmp.path(), &root, "foo.*bar", true, true).unwrap();
        let lines: Vec<u32> = results.iter().map(|r| r.line).collect();
        assert_eq!(lines, vec![1, 2], "应匹配 1、2 两行: {lines:?}");
    }

    #[test]
    fn regex_mode_invalid_pattern_returns_error() {
        // 非法正则必须报错，不能悄悄退化为字面量匹配。
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "anything\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let err = run_search(tmp.path(), &root, "([", true, true)
            .err()
            .unwrap();
        assert!(err.contains("正则表达式无效"), "错误信息不符: {err}");
    }

    #[test]
    fn regex_mode_case_insensitive_flag() {
        // 大小写不敏感正则搜索用 case_insensitive flag，无需逐行 to_lowercase。
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "Hello World\nhello again\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let results = run_search(tmp.path(), &root, "hello", false, true).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].column, 1);
    }

    #[test]
    fn literal_mode_escapes_regex_metacharacters() {
        // 字面量模式下 `a.c` 只匹配字面 "a.c"，不匹配 "abc"。
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "abc\na.c\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let results = run_search(tmp.path(), &root, "a.c", true, false).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].line, 2);
    }

    #[test]
    fn literal_mode_case_insensitive_cjk_offsets() {
        // 大小写不敏感 + CJK：列号仍按字符偏移计算。
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "你好 TARGET 出现\n").unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let results = run_search(tmp.path(), &root, "target", false, false).unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].column, 4, "2 个汉字 + 空格后为第 4 列");
        assert_eq!(results[0].before, "你好 ");
    }
}
