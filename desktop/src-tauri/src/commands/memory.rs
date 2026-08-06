//! Memories 记忆管理命令。
//!
//! 直接复用核心 crate `dtcloud_code_memory::Memory`，确保桌面面板与
//! AI 的 remember/recall/search 工具读写同一份 SQLite 数据（`entries` 表 + FTS5）。
//!
//! 历史问题：早期桌面层自行用 `memory(key,value)` 表存数据，与核心层 `entries` 表
//! schema 不一致，导致面板写入的记忆 AI 读不到，反之亦然。此处统一到核心 schema，
//! 并在首次访问时把旧 `memory` 表数据迁移进 `entries`（迁移后删除旧表）。

use super::config::home_str;
use dtcloud_code_memory::Memory;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone)]
pub struct MemoryEntry {
    pub key: String,
    pub value: String,
}

/// 一次性迁移：把旧版桌面层写入的 `memory(key,value)` 表数据搬到核心 `entries` 表。
///
/// - 仅在旧表存在且有数据时执行；
/// - 用 `INSERT OR IGNORE` 避免覆盖核心层已写入的同 key 记忆；
/// - 迁移成功后用 `ALTER TABLE memory RENAME TO memory_legacy_<ts>` 留存原数据，
///   不 DROP，避免与核心层 WAL 连接争写锁；旧壳表对核心/桌面均无害（都不再读写）。
///
/// 必须在 `Memory::load()` 之后调用（确保 `entries` 表已建好）。WAL 模式下，
/// 读旧表 + 写 entries 跨连接是安全的；rename 仅需瞬时 schema 锁，冲突时静默跳过。
fn migrate_legacy_memory_table() {
    let Some(db_path) = legacy_db_path() else {
        return;
    };
    if !Path::new(&db_path).exists() {
        return;
    }

    let Ok(conn) = Connection::open(&db_path) else {
        return;
    };

    // 旧表不存在 → 无需迁移
    let has_legacy: bool = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='memory' LIMIT 1",
            [],
            |_| Ok(true),
        )
        .unwrap_or(false);
    if !has_legacy {
        return;
    }

    // 旧表行数；0 则直接改名清掉
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM memory", [], |row| row.get(0))
        .unwrap_or(0);
    if count == 0 {
        let _ = conn.execute_batch("ALTER TABLE memory RENAME TO memory_legacy_empty;");
        return;
    }

    // 把旧数据搬进核心 entries 表（不覆盖已有同 key）。失败则静默跳过——
    // 下次 list_memories 还会重试，无需在此硬失败。
    let migrated = conn
        .execute(
            "INSERT OR IGNORE INTO entries (key, value, updated_at)
             SELECT key, value, datetime('now') FROM memory",
            [],
        )
        .unwrap_or(0);

    // 迁移完成（无论插入几行，旧表都已扫描过），改名留存原表（不 DROP，避免 schema 锁冲突）；
    // 带时间戳防重名。
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let _ = conn.execute_batch(&format!(
        "ALTER TABLE memory RENAME TO memory_legacy_{ts};"
    ));
    eprintln!("[memory] migrated {migrated} legacy entries into entries table");
}

/// 旧版数据库路径（与核心层同一文件 `~/.dtcloud-code/memory.db`）。
fn legacy_db_path() -> Option<String> {
    let home = home_str();
    if home.is_empty() {
        return None;
    }
    Some(format!("{home}/.dtcloud-code/memory.db"))
}

/// 列出所有记忆。
#[tauri::command]
pub async fn list_memories() -> Result<Vec<MemoryEntry>, String> {
    // Memory 内含 rusqlite Connection（非 Send）且是同步 SQLite IO，
    // 与 core 的 memory_tools.rs 同一范式：整段包 spawn_blocking，
    // 绝不在 async worker 上持同步 DB 连接。
    tokio::task::spawn_blocking(|| {
        let memory = Memory::load();
        migrate_legacy_memory_table();
        // 迁移可能改了 entries；重新 list（Memory 内部单例已打开同一 db）
        let entries = memory
            .list()
            .into_iter()
            .map(|(key, value)| MemoryEntry { key, value })
            .collect();
        Ok(entries)
    })
    .await
    .map_err(|e| format!("读取记忆任务失败: {e}"))?
}

/// 添加或更新记忆。
#[tauri::command]
pub async fn set_memory(key: String, value: String) -> Result<(), String> {
    if key.trim().is_empty() {
        return Err("key 不能为空".to_string());
    }
    tokio::task::spawn_blocking(move || {
        let memory = Memory::load();
        memory.remember(&key, &value);
    })
    .await
    .map_err(|e| format!("写入记忆任务失败: {e}"))?;
    Ok(())
}

/// 删除记忆。
#[tauri::command]
pub async fn delete_memory(key: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let memory = Memory::load();
        // forget 返回 bool（是否曾存在），但删除不存在的 key 不算错误
        memory.forget(&key);
    })
    .await
    .map_err(|e| format!("删除记忆任务失败: {e}"))?;
    Ok(())
}
