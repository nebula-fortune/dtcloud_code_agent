//! 文件搜索命令。

use crate::commands::state::FileNode;
use regex::RegexBuilder;
use std::collections::VecDeque;
use std::path::Path;

/// 搜索项目文件（用于 # 上下文引用）。
///
/// 递归扫描目录，返回匹配的文件（排除 .git/node_modules/target 等）。
#[tauri::command]
pub async fn search_files(root_path: String, query: String) -> Result<Vec<FileNode>, String> {
    // 全项目递归扫描在大仓库下可达数百 ms，包 spawn_blocking 避免阻塞 async worker。
    tokio::task::spawn_blocking(move || search_files_blocking(&root_path, &query))
        .await
        .map_err(|e| format!("搜索任务失败: {e}"))?
}

fn search_files_blocking(root_path: &str, query: &str) -> Result<Vec<FileNode>, String> {
    let root = Path::new(root_path);
    if !root.is_dir() {
        return Err(format!("不是目录: {root_path}"));
    }

    let max_results = 100;
    let mut results: Vec<FileNode> = Vec::new();
    let mut queue: VecDeque<std::path::PathBuf> = VecDeque::new();
    queue.push_back(root.to_path_buf());

    let matcher = if query.is_empty() {
        None
    } else {
        Some(
            RegexBuilder::new(&regex::escape(query))
                .case_insensitive(true)
                .build()
                .map_err(|e| format!("搜索表达式无效: {e}"))?,
        )
    };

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
            let path = entry.path();

            // 跳过隐藏和忽略目录
            if name.starts_with('.') {
                continue;
            }

            let file_type = entry.file_type().ok();
            let is_dir = file_type.map(|t| t.is_dir()).unwrap_or(false);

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
                // 过滤：query 为空时返回所有，否则按名称/路径匹配
                let path_text = path.to_string_lossy();
                let matches = matcher
                    .as_ref()
                    .map(|re| re.is_match(&name) || re.is_match(path_text.as_ref()))
                    .unwrap_or(true);

                if matches {
                    results.push(FileNode {
                        name,
                        path: path.to_string_lossy().to_string(),
                        is_dir: false,
                    });
                }
            }
        }
    }

    // 按名称排序
    results.sort_by_cached_key(|node| node.name.to_lowercase());

    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_files_matches_case_insensitively() {
        let tmp = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(tmp.path().join("src")).unwrap();
        std::fs::write(tmp.path().join("src").join("MyFile.ts"), "export {}\n").unwrap();

        let out = search_files_blocking(tmp.path().to_str().unwrap(), "myfile").unwrap();
        assert_eq!(out.len(), 1);
        // 分隔符平台无关：Windows 路径为反斜杠。
        let expected = format!("src{}MyFile.ts", std::path::MAIN_SEPARATOR);
        assert!(out[0].path.ends_with(&expected), "got {}", out[0].path);
    }
}
