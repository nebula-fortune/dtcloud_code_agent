//! 文件操作命令。

use crate::commands::state::FileNode;
use std::path::Path;

#[tauri::command]
pub async fn list_directory(path: String) -> Result<Vec<FileNode>, String> {
    let path = Path::new(&path);
    let is_dir = tokio::fs::metadata(path)
        .await
        .map(|m| m.is_dir())
        .unwrap_or(false);
    if !is_dir {
        return Err(format!("不是目录: {}", path.display()));
    }

    let mut nodes: Vec<FileNode> = Vec::new();
    let mut entries = tokio::fs::read_dir(path)
        .await
        .map_err(|e| format!("读取目录失败: {e}"))?;

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| format!("读取目录项失败: {e}"))?
    {
        let file_type = entry.file_type().await.ok();
        let name = entry.file_name().to_string_lossy().to_string();

        if name.starts_with('.') {
            continue;
        }
        if file_type.map(|t| t.is_dir()).unwrap_or(false) {
            if matches!(
                name.as_str(),
                "node_modules" | "target" | "__pycache__" | ".git" | "dist" | "build"
            ) {
                continue;
            }
        }

        nodes.push(FileNode {
            name,
            path: entry.path().to_string_lossy().to_string(),
            is_dir: file_type.map(|t| t.is_dir()).unwrap_or(false),
        });
    }

    nodes.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(nodes)
}

#[tauri::command]
pub async fn read_file(path: String) -> Result<String, String> {
    tokio::fs::read_to_string(&path)
        .await
        .map_err(|e| format!("读取文件失败: {e}"))
}

/// 删除文件或目录。
#[tauri::command]
pub async fn delete_file(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if p.is_dir() {
        tokio::fs::remove_dir_all(p)
            .await
            .map_err(|e| format!("删除目录失败: {e}"))
    } else {
        tokio::fs::remove_file(p)
            .await
            .map_err(|e| format!("删除文件失败: {e}"))
    }
}

/// 重命名/移动文件。
#[tauri::command]
pub async fn rename_file(old_path: String, new_path: String) -> Result<(), String> {
    tokio::fs::rename(&old_path, &new_path)
        .await
        .map_err(|e| format!("重命名失败: {e}"))
}

#[tauri::command]
pub async fn write_file(path: String, content: String) -> Result<(), String> {
    if let Some(parent) = Path::new(&path).parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("创建目录失败: {e}"))?;
    }
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| format!("写入文件失败: {e}"))
}
