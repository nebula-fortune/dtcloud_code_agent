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

/// read_file 的大小上限：FileExplorer 双击即全量读入内存，超大文件会撑爆内存。
const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// 二进制嗅探的抽样长度（含 NUL 字节即视为二进制）。
const BINARY_SNIFF_BYTES: usize = 8 * 1024;

#[tauri::command]
pub async fn read_file(path: String) -> Result<String, String> {
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("读取文件失败: {e}"))?;
    if meta.len() > MAX_READ_FILE_BYTES {
        return Err(format!(
            "文件过大（{:.1} MB），超过 2 MB 上限，无法预览",
            meta.len() as f64 / 1024.0 / 1024.0
        ));
    }
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| format!("读取文件失败: {e}"))?;
    let sniff = &bytes[..bytes.len().min(BINARY_SNIFF_BYTES)];
    if sniff.contains(&0) {
        return Err("检测到二进制内容，无法作为文本打开".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "文件不是有效的 UTF-8 文本，无法预览".to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_file_rejects_binary_content() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("a.bin");
        // 前 8KB 内含 NUL 字节即判定为二进制。
        std::fs::write(&file, b"PK\x03\x04\x00\x00binary-content").unwrap();
        let err = read_file(file.to_string_lossy().to_string())
            .await
            .unwrap_err();
        assert!(err.contains("二进制"), "错误信息不符: {err}");
    }

    #[tokio::test]
    async fn read_file_rejects_oversized_file() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("big.txt");
        std::fs::write(&file, vec![b'a'; (MAX_READ_FILE_BYTES + 1) as usize]).unwrap();
        let err = read_file(file.to_string_lossy().to_string())
            .await
            .unwrap_err();
        assert!(err.contains("文件过大"), "错误信息不符: {err}");
    }

    #[tokio::test]
    async fn read_file_rejects_non_utf8_text() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("latin1.txt");
        // 无 NUL 字节但非 UTF-8（GBK/Latin-1 常见情况）。
        std::fs::write(&file, b"caf\xe9").unwrap();
        let err = read_file(file.to_string_lossy().to_string())
            .await
            .unwrap_err();
        assert!(err.contains("UTF-8"), "错误信息不符: {err}");
    }

    #[tokio::test]
    async fn read_file_reads_normal_text() {
        let tmp = tempfile::TempDir::new().unwrap();
        let file = tmp.path().join("ok.txt");
        std::fs::write(&file, "你好，世界").unwrap();
        let content = read_file(file.to_string_lossy().to_string())
            .await
            .unwrap();
        assert_eq!(content, "你好，世界");
    }
}
