//! 代码索引命令。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
}

/// 构建项目代码索引（提取所有符号）。
#[tauri::command]
pub async fn build_index(app: AppHandle, root_path: String) -> Result<(), String> {
    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "start", "data": "正在扫描项目文件..." }),
    );

    // 收集源代码文件
    let mut files: Vec<String> = Vec::new();
    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    let code_exts = ["py", "rs", "js", "ts", "go", "java", "c", "cpp", "h"];

    while let Some(dir) = queue.pop_front() {
        if files.len() >= 500 {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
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
                if code_exts.contains(&ext) {
                    files.push(path.to_string_lossy().to_string());
                }
            }
        }
    }

    let total = files.len();
    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "progress", "data": format!("找到 {total} 个源代码文件，正在提取符号...") }),
    );

    // 用 codegraph 的 list_symbols 提取符号
    let mut all_symbols: Vec<SymbolInfo> = Vec::new();

    for (i, file_path) in files.iter().enumerate() {
        if i % 20 == 0 {
            let pct = (i * 100 / total.max(1)) as u32;
            let _ = app.emit(
                "index-event",
                serde_json::json!({ "event_type": "progress", "data": format!("索引中 {i}/{total} ({pct}%)") }),
            );
        }

        // 用正则简单提取符号（轻量，不依赖 codegraph tool 运行时）
        if let Ok(content) = std::fs::read_to_string(file_path) {
            let ext = Path::new(file_path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let symbols = extract_symbols(&content, ext, file_path);
            all_symbols.extend(symbols);
        }
    }

    let symbol_count = all_symbols.len();
    let _ = app.emit(
        "index-event",
        serde_json::json!({
            "event_type": "done",
            "data": format!("索引完成：{total} 个文件，{symbol_count} 个符号"),
            "symbols": all_symbols,
        }),
    );

    Ok(())
}

/// 从源码中提取符号（简单正则方式）。
fn extract_symbols(content: &str, ext: &str, file: &str) -> Vec<SymbolInfo> {
    let mut symbols = Vec::new();
    let file_name = file.split('/').next_back().unwrap_or(file);

    let patterns: &[(&str, &str)] = match ext {
        "py" => &[
            (r"^\s*class\s+(\w+)", "class"),
            (r"^\s*def\s+(\w+)", "function"),
            (r"^\s*async\s+def\s+(\w+)", "async_function"),
        ],
        "rs" => &[
            (r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)", "function"),
            (r"^\s*(pub\s+)?struct\s+(\w+)", "struct"),
            (r"^\s*(pub\s+)?enum\s+(\w+)", "enum"),
            (r"^\s*(pub\s+)?trait\s+(\w+)", "trait"),
            (r"^\s*impl\s+(\w+)", "impl"),
        ],
        "js" | "ts" => &[
            (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
            (r"^\s*(export\s+)?class\s+(\w+)", "class"),
            (r"^\s*(export\s+)?const\s+(\w+)", "const"),
        ],
        "go" => &[
            (r"^\s*func\s+(\w+)", "function"),
            (r"^\s*type\s+(\w+)\s+struct", "struct"),
            (r"^\s*type\s+(\w+)\s+interface", "interface"),
        ],
        "java" => &[
            (r"^\s*(public|private|protected)?\s*class\s+(\w+)", "class"),
            (
                r"^\s*(public|private|protected)?\s*.*\s+(\w+)\s*\(",
                "method",
            ),
        ],
        _ => &[],
    };

    for (line_num, line) in content.lines().enumerate() {
        for (pattern, kind) in patterns {
            if let Some(name) = regex_extract(pattern, line) {
                symbols.push(SymbolInfo {
                    name: name.clone(),
                    kind: kind.to_string(),
                    file: file_name.to_string(),
                    line: (line_num + 1) as u32,
                });
            }
        }
    }

    symbols
}

/// 从正则模式中提取最后一个捕获组。
fn regex_extract(pattern: &str, text: &str) -> Option<String> {
    // 简单实现：用 regex crate（已在主项目依赖中）
    // 这里用字符串匹配的简化版本避免引入 regex 依赖到 Tauri
    let tokens: Vec<&str> = pattern.split_whitespace().collect();
    let keywords: Vec<&str> = tokens
        .iter()
        .filter(|t| {
            matches!(
                **t,
                "class"
                    | "def"
                    | "fn"
                    | "struct"
                    | "enum"
                    | "trait"
                    | "impl"
                    | "function"
                    | "const"
                    | "func"
                    | "type"
                    | "interface"
            )
        })
        .cloned()
        .collect();

    for kw in keywords {
        if let Some(pos) = text.find(kw) {
            let after = &text[pos + kw.len()..];
            let trimmed = after.trim_start();
            // 提取标识符
            let name: String = trimmed
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            if !name.is_empty() && name.len() > 1 {
                return Some(name);
            }
        }
    }
    None
}

/// 搜索符号（在已索引的符号中搜索）。
#[tauri::command]
pub async fn search_symbols(root_path: String, query: String) -> Result<Vec<SymbolInfo>, String> {
    let root = Path::new(&root_path);
    let mut results: Vec<SymbolInfo> = Vec::new();
    let query_lower = query.to_lowercase();
    let code_exts = ["py", "rs", "js", "ts", "go", "java", "c", "cpp"];

    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if results.len() >= 50 {
            break;
        }
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if matches!(
                    name.as_str(),
                    "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build"
                ) {
                    continue;
                }
                queue.push_back(path);
            } else {
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if code_exts.contains(&ext) {
                    let file_path = path.to_string_lossy().to_string();
                    if let Ok(content) = std::fs::read_to_string(&path) {
                        let file_name = name.clone();
                        let symbols = extract_symbols(&content, ext, &file_path);
                        for sym in symbols {
                            if sym.name.to_lowercase().contains(&query_lower) {
                                results.push(SymbolInfo {
                                    name: sym.name,
                                    kind: sym.kind,
                                    file: file_name.clone(),
                                    line: sym.line,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(results)
}
