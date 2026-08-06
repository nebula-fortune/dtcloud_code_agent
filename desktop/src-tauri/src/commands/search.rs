//! 文件搜索命令。

use crate::commands::state::FileNode;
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

    let query_lower = query.to_lowercase();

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
                let matches = query_lower.is_empty()
                    || name.to_lowercase().contains(&query_lower)
                    || path.to_string_lossy().to_lowercase().contains(&query_lower);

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
    results.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

    Ok(results)
}
