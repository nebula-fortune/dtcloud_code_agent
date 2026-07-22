//! 全局搜索命令。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;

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
    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let mut results: Vec<SearchResult> = Vec::new();
    let max_results = 200;
    let query_lower = query.to_lowercase();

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
                let file_path = path.to_string_lossy().to_string();
                if let Ok(content) = std::fs::read_to_string(&path) {
                    for (line_num, line) in content.lines().enumerate() {
                        if results.len() >= max_results {
                            break;
                        }
                        let matched = if case_sensitive {
                            if regex_mode {
                                simple_regex_match(line, &query)
                            } else {
                                line.contains(&query)
                            }
                        } else {
                            if regex_mode {
                                simple_regex_match(&line.to_lowercase(), &query_lower)
                            } else {
                                line.to_lowercase().contains(&query_lower)
                            }
                        };
                        if matched {
                            let col = if case_sensitive {
                                line.find(&query).unwrap_or(0)
                            } else {
                                line.to_lowercase().find(&query_lower).unwrap_or(0)
                            };
                            // 提取前后文
                            let chars: Vec<char> = line.chars().collect();
                            let col_char = chars
                                .iter()
                                .take(col)
                                .map(|c| *c)
                                .collect::<String>()
                                .chars()
                                .count();
                            let before: String = chars
                                .iter()
                                .rev()
                                .skip(chars.len().saturating_sub(col_char))
                                .take(30)
                                .copied()
                                .collect::<Vec<_>>()
                                .iter()
                                .rev()
                                .collect();
                            let after: String = chars.iter().skip(col_char).take(60).collect();
                            results.push(SearchResult {
                                file: file_path.replace(&format!("{}/", root_path), ""),
                                line: (line_num + 1) as u32,
                                column: col as u32 + 1,
                                text: line.trim().to_string(),
                                before,
                                after,
                            });
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}

/// 简单的正则匹配（仅支持 .* 和基础字符）。
fn simple_regex_match(text: &str, pattern: &str) -> bool {
    let cleaned = pattern.replace(".*", "").replace(".", "");
    if cleaned.is_empty() {
        return true;
    }
    text.contains(&cleaned)
}
