//! Memories 记忆管理命令。

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
}

/// 列出所有记忆。
#[tauri::command]
pub async fn list_memories() -> Result<Vec<MemoryEntry>, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let db_path = format!("{home}/.dtcloud-code/memory.db");

    if !Path::new(&db_path).exists() {
        return Ok(Vec::new());
    }

    // 用 SQLite 读取记忆
    let conn = rusqlite::Connection::open(&db_path).map_err(|e| format!("打开数据库失败: {e}"))?;

    let mut stmt = conn
        .prepare("SELECT key, value FROM memory ORDER BY key")
        .map_err(|e| format!("查询失败: {e}"))?;

    let entries = stmt
        .query_map([], |row| {
            Ok(MemoryEntry {
                key: row.get(0)?,
                value: row.get(1)?,
            })
        })
        .map_err(|e| format!("查询失败: {e}"))?
        .filter_map(|r| r.ok())
        .collect();

    Ok(entries)
}

/// 添加或更新记忆。
#[tauri::command]
pub async fn set_memory(key: String, value: String) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let dir = format!("{home}/.dtcloud-code");
    std::fs::create_dir_all(&dir).ok();
    let db_path = format!("{dir}/memory.db");

    let conn = rusqlite::Connection::open(&db_path).map_err(|e| format!("打开数据库失败: {e}"))?;

    conn.execute(
        "CREATE TABLE IF NOT EXISTS memory (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
        [],
    )
    .map_err(|e| format!("建表失败: {e}"))?;

    conn.execute(
        "INSERT OR REPLACE INTO memory (key, value) VALUES (?1, ?2)",
        rusqlite::params![key, value],
    )
    .map_err(|e| format!("写入失败: {e}"))?;

    Ok(())
}

/// 删除记忆。
#[tauri::command]
pub async fn delete_memory(key: String) -> Result<(), String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let db_path = format!("{home}/.dtcloud-code/memory.db");

    if !Path::new(&db_path).exists() {
        return Ok(());
    }

    let conn = rusqlite::Connection::open(&db_path).map_err(|e| format!("打开数据库失败: {e}"))?;

    conn.execute("DELETE FROM memory WHERE key = ?1", rusqlite::params![key])
        .map_err(|e| format!("删除失败: {e}"))?;

    Ok(())
}
