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
        Ok::<_, String>(run_search(&root, &root_path, &query, case_sensitive, regex_mode))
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
) -> Vec<SearchResult> {
    let mut results: Vec<SearchResult> = Vec::new();
    let max_results = 200;
    let query_lower = query.to_lowercase();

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
                        let col_byte = if case_sensitive {
                            if regex_mode {
                                if simple_regex_match(line, query) {
                                    line.find(query).unwrap_or(0)
                                } else {
                                    continue;
                                }
                            } else {
                                match line.find(query) {
                                    Some(pos) => pos,
                                    None => continue,
                                }
                            }
                        } else {
                            let line_lower = line.to_lowercase();
                            if regex_mode {
                                if simple_regex_match(&line_lower, &query_lower) {
                                    line_lower.find(&query_lower).unwrap_or(0)
                                } else {
                                    continue;
                                }
                            } else {
                                match line_lower.find(&query_lower) {
                                    Some(pos) => pos,
                                    None => continue,
                                }
                            }
                        };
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

    results
}

/// 简单的正则匹配（仅支持 .* 和基础字符）。
fn simple_regex_match(text: &str, pattern: &str) -> bool {
    let cleaned = pattern.replace(".*", "").replace(".", "");
    if cleaned.is_empty() {
        return true;
    }
    text.contains(&cleaned)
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
        let results = run_search(tmp.path(), &root, "target", true, false);
        assert_eq!(results.len(), 1);
        let r = &results[0];
        assert_eq!(r.column, 6, "列号应为字符偏移+1（4 个汉字 + 空格后）");
        assert_eq!(r.before, "你好世界 ");
        assert!(r.after.starts_with("target"), "after 应从匹配处开始: {}", r.after);
    }
}
