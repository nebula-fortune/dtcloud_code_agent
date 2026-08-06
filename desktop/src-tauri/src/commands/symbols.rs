//! 代码索引命令。

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone)]
pub struct SymbolInfo {
    pub name: String,
    pub kind: String,
    pub file: String,
    pub line: u32,
}

/// 预编译的符号提取正则（按扩展名分组），进程内只编译一次。
static SYMBOL_PATTERNS: once_cell::sync::Lazy<
    std::collections::HashMap<&'static str, Vec<(regex::Regex, &'static str)>>,
> = once_cell::sync::Lazy::new(|| {
    let raw: &[(&str, &[(&str, &str)])] = &[
        (
            "py",
            &[
                (r"^\s*class\s+(\w+)", "class"),
                (r"^\s*def\s+(\w+)", "function"),
                (r"^\s*async\s+def\s+(\w+)", "async_function"),
            ],
        ),
        (
            "rs",
            &[
                (r"^\s*(pub\s+)?(async\s+)?fn\s+(\w+)", "function"),
                (r"^\s*(pub\s+)?struct\s+(\w+)", "struct"),
                (r"^\s*(pub\s+)?enum\s+(\w+)", "enum"),
                (r"^\s*(pub\s+)?trait\s+(\w+)", "trait"),
                (r"^\s*impl\s+(\w+)", "impl"),
            ],
        ),
        (
            "js",
            &[
                (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
                (r"^\s*(export\s+)?class\s+(\w+)", "class"),
                (r"^\s*(export\s+)?const\s+(\w+)", "const"),
            ],
        ),
        (
            "ts",
            &[
                (r"^\s*(export\s+)?(async\s+)?function\s+(\w+)", "function"),
                (r"^\s*(export\s+)?class\s+(\w+)", "class"),
                (r"^\s*(export\s+)?const\s+(\w+)", "const"),
            ],
        ),
        (
            "go",
            &[
                (r"^\s*func\s+(\w+)", "function"),
                (r"^\s*type\s+(\w+)\s+struct", "struct"),
                (r"^\s*type\s+(\w+)\s+interface", "interface"),
            ],
        ),
        (
            "java",
            &[
                (r"^\s*(public|private|protected)?\s*class\s+(\w+)", "class"),
                (r"^\s*(public|private|protected)?\s*.*\s+(\w+)\s*\(", "method"),
            ],
        ),
    ];
    raw.iter()
        .map(|(ext, patterns)| {
            let compiled = patterns
                .iter()
                .filter_map(|(pat, kind)| regex::Regex::new(pat).ok().map(|re| (re, *kind)))
                .collect();
            (*ext, compiled)
        })
        .collect()
});

/// 构建项目代码索引（提取所有符号）。
#[tauri::command]
pub async fn build_index(app: AppHandle, root_path: String) -> Result<(), String> {
    let root = Path::new(&root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }
    let root = root.to_path_buf();

    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "start", "data": "正在扫描项目文件..." }),
    );

    // 目录遍历 + 文件读取是同步阻塞 IO，移出 tokio worker。
    let app_bg = app.clone();
    let (total, all_symbols) = tokio::task::spawn_blocking(move || scan_and_extract(&app_bg, &root))
        .await
        .map_err(|e| format!("索引任务失败: {e}"))?;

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

/// 收集源代码文件并提取符号（同步，在 spawn_blocking 中运行）。
fn scan_and_extract(app: &AppHandle, root: &Path) -> (usize, Vec<SymbolInfo>) {
    // 收集源代码文件
    let files = collect_code_files(root, 500, &["py", "rs", "js", "ts", "go", "java", "c", "cpp", "h"]);

    let total = files.len();
    let _ = app.emit(
        "index-event",
        serde_json::json!({ "event_type": "progress", "data": format!("找到 {total} 个源代码文件，正在提取符号...") }),
    );

    let mut all_symbols: Vec<SymbolInfo> = Vec::new();

    for (i, file_path) in files.iter().enumerate() {
        if i % 20 == 0 {
            let pct = (i * 100 / total.max(1)) as u32;
            let _ = app.emit(
                "index-event",
                serde_json::json!({ "event_type": "progress", "data": format!("索引中 {i}/{total} ({pct}%)") }),
            );
        }

        // 用预编译正则提取符号（轻量，不依赖 codegraph tool 运行时）
        if let Ok(content) = std::fs::read_to_string(file_path) {
            let ext = Path::new(file_path)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let symbols = extract_symbols(&content, ext, file_path);
            all_symbols.extend(symbols);
        }
    }

    (total, all_symbols)
}

/// 递归收集源代码文件（排除依赖/构建目录），最多 max_files 个。
fn collect_code_files(root: &Path, max_files: usize, code_exts: &[&str]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    let mut queue: VecDeque<PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    while let Some(dir) = queue.pop_front() {
        if files.len() >= max_files {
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
    files
}

/// 从源码中提取符号（预编译正则匹配）。
fn extract_symbols(content: &str, ext: &str, file: &str) -> Vec<SymbolInfo> {
    let mut symbols = Vec::new();
    let file_name = file.split('/').next_back().unwrap_or(file);

    let Some(patterns) = SYMBOL_PATTERNS.get(ext) else {
        return symbols;
    };

    for (line_num, line) in content.lines().enumerate() {
        for (pattern, kind) in patterns {
            if let Some(name) = regex_extract(pattern, line) {
                symbols.push(SymbolInfo {
                    name,
                    kind: kind.to_string(),
                    file: file_name.to_string(),
                    line: (line_num + 1) as u32,
                });
            }
        }
    }

    symbols
}

/// 用正则匹配文本，取最后一个捕获组作为符号名。
fn regex_extract(pattern: &regex::Regex, text: &str) -> Option<String> {
    let caps = pattern.captures(text)?;
    // 可选修饰组（pub/async/export 等）可能未参与匹配，从后往前取第一个命中的组。
    for i in (1..caps.len()).rev() {
        if let Some(m) = caps.get(i) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

/// 搜索符号（在已索引的符号中搜索）。
#[tauri::command]
pub async fn search_symbols(root_path: String, query: String) -> Result<Vec<SymbolInfo>, String> {
    let root = PathBuf::from(&root_path);
    let query_lower = query.to_lowercase();

    // 目录遍历 + 文件读取是同步阻塞 IO，移出 tokio worker。
    tokio::task::spawn_blocking(move || {
        let mut results: Vec<SymbolInfo> = Vec::new();
        let files = collect_code_files(&root, usize::MAX, &["py", "rs", "js", "ts", "go", "java", "c", "cpp"]);

        for file_path in files {
            if results.len() >= 50 {
                break;
            }
            let path = Path::new(&file_path);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let file_name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| file_path.clone());
            if let Ok(content) = std::fs::read_to_string(path) {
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

        Ok::<_, String>(results)
    })
    .await
    .map_err(|e| format!("符号搜索任务失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_python_symbols() {
        let content = "class Foo:\n    pass\n\ndef bar():\n    pass\nasync def baz():\n    pass\n";
        let symbols = extract_symbols(content, "py", "x.py");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Foo"), "缺 class Foo: {names:?}");
        assert!(names.contains(&"bar"), "缺 def bar: {names:?}");
        assert!(names.contains(&"baz"), "缺 async def baz: {names:?}");
    }

    #[test]
    fn extracts_rust_symbols() {
        let content = "pub struct Config {}\nfn main() {}\npub async fn run() {}\nimpl Agent {}\n";
        let symbols = extract_symbols(content, "rs", "x.rs");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"Config"), "缺 struct: {names:?}");
        assert!(names.contains(&"main"), "缺 fn: {names:?}");
        assert!(names.contains(&"run"), "缺 async fn: {names:?}");
        assert!(names.contains(&"Agent"), "缺 impl: {names:?}");
    }

    #[test]
    fn extracts_js_ts_symbols() {
        let content = "export function helper() {}\nclass Widget {}\nexport const MAX = 1;\n";
        let symbols = extract_symbols(content, "ts", "x.ts");
        let names: Vec<&str> = symbols.iter().map(|s| s.name.as_str()).collect();
        assert!(names.contains(&"helper"), "缺 function: {names:?}");
        assert!(names.contains(&"Widget"), "缺 class: {names:?}");
        assert!(names.contains(&"MAX"), "缺 const: {names:?}");
    }
}
