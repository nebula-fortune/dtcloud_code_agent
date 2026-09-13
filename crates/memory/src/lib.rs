//! Memory store: SQLite-backed key-value store with FTS5 full-text search.
//!
//! Database: `$HOME/.dtcloud-code/memory.db`
//! Table: `entries` (key TEXT PRIMARY KEY, value TEXT)
//! Virtual table: `entries_fts` (FTS5 on key + value)

use dtcloud_code_core::util::dtcloud_data_dir;

pub mod consolidate;
use rusqlite::{params, Connection};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

type SharedDb = Arc<Mutex<Connection>>;

static DB: OnceLock<Option<SharedDb>> = OnceLock::new();
const MEMORY_MAX_ENTRIES: usize = 5000;

fn purge_entries(db: &Connection) {
    let _ = db.execute(
        "DELETE FROM entries
         WHERE key NOT IN (
             SELECT key FROM entries
             ORDER BY updated_at DESC, rowid DESC
             LIMIT ?1
         )",
        params![MEMORY_MAX_ENTRIES as i64],
    );
}

/// Memory store: key-value pairs persisted to SQLite with FTS5 full-text search.
#[derive(Debug)]
pub struct Memory {
    /// `None` 表示记忆不可用（DB 打开失败），此时所有方法静默 no-op，
    /// 绝不让 agent 因记忆子系统崩溃而 panic。
    db: Option<SharedDb>,
}

impl Default for Memory {
    fn default() -> Self {
        Self::load()
    }
}

impl Memory {
    /// Load (or create) the memory database.
    #[must_use]
    pub fn load() -> Self {
        let db = DB
            .get_or_init(|| {
                let path = match db_path() {
                    Some(p) => p,
                    None => {
                        tracing::warn!("$HOME unset; memory subsystem disabled (no-op)");
                        return None;
                    }
                };
                Self::open_at(&path)
            })
            .clone();

        Self { db }
    }

    /// Open the memory database at an explicit path, bypassing the
    /// process-wide cached default ([`Memory::load`]).
    ///
    /// 供 serve HTTP 端点注入 home（测试隔离）使用；生产路径仍走 `load()`
    /// 的缓存单例。同一文件可被多条 WAL 连接并发读写，与缓存连接共存安全。
    #[must_use]
    pub fn load_from(path: &std::path::Path) -> Self {
        Self {
            db: Self::open_at(path),
        }
    }

    fn open_at(path: &std::path::Path) -> Option<SharedDb> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }

        let db = Connection::open(path).or_else(|e| {
            tracing::warn!(error = %e, "failed to open memory db, using in-memory fallback");
            Connection::open_in_memory()
        });
        match db {
            Ok(db) => {
                // 记忆写入是高频小事务；WAL + NORMAL 避免每次 remember
                // 都触发完整日志同步，同时保持进程崩溃后的数据库一致性。
                if let Err(e) = db.execute_batch(
                    "PRAGMA journal_mode = WAL;
                     PRAGMA synchronous = NORMAL;",
                ) {
                    tracing::warn!(error = %e, "failed to configure memory database pragmas");
                }
                match db.execute_batch(
                    "CREATE TABLE IF NOT EXISTS entries (
                        key TEXT PRIMARY KEY,
                        value TEXT NOT NULL,
                        updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                    );
                    CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
                        key, value, content='entries', content_rowid='rowid'
                    );
                    CREATE TRIGGER IF NOT EXISTS entries_ai AFTER INSERT ON entries BEGIN
                        INSERT INTO entries_fts(rowid, key, value) VALUES (new.rowid, new.key, new.value);
                    END;
                    CREATE TRIGGER IF NOT EXISTS entries_ad AFTER DELETE ON entries BEGIN
                        INSERT INTO entries_fts(entries_fts, rowid, key, value) VALUES('delete', old.rowid, old.key, old.value);
                    END;
                    CREATE TRIGGER IF NOT EXISTS entries_au AFTER UPDATE ON entries BEGIN
                        INSERT INTO entries_fts(entries_fts, rowid, key, value) VALUES('delete', old.rowid, old.key, old.value);
                        INSERT INTO entries_fts(rowid, key, value) VALUES (new.rowid, new.key, new.value);
                    END;",
                ) {
                    Ok(()) => {
                        Self::migrate_legacy(&db, path);
                        purge_entries(&db);
                        Some(Arc::new(Mutex::new(db)))
                    }
                    Err(e) => {
                        tracing::warn!(
                            error = %e,
                            "failed to create memory schema; memory disabled (no-op)"
                        );
                        None
                    }
                }
            }
            Err(e) => {
                tracing::error!(
                    error = %e,
                    "failed to open any memory db; memory disabled (no-op)"
                );
                None
            }
        }
    }

    fn locked_db(&self) -> Option<MutexGuard<'_, Connection>> {
        let db = self.db.as_ref()?;
        match db.lock() {
            Ok(guard) => Some(guard),
            Err(e) => {
                tracing::warn!(error = %e, "memory database mutex poisoned");
                None
            }
        }
    }

    /// Migrate legacy .md files into SQLite.
    ///
    /// 旧版目录是数据库旁的文件树（`<db 所在目录>/memory`）；`db_path` 即
    /// 本连接的目标库路径（`load()` 时即 `~/.dtcloud-code/memory.db`）。
    fn migrate_legacy(db: &Connection, db_path: &std::path::Path) {
        let Some(data_dir) = db_path.parent() else {
            return;
        };
        let legacy_dir = data_dir.join("memory");
        if !legacy_dir.exists() {
            return;
        }

        if let Ok(entries) = std::fs::read_dir(&legacy_dir) {
            for file in entries.flatten() {
                let path = file.path();
                if path.extension().and_then(|e| e.to_str()) != Some("md") {
                    continue;
                }
                let key = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                if key.is_empty() {
                    continue;
                }
                // Check if already migrated.
                let exists: bool = db
                    .query_row(
                        "SELECT COUNT(*) > 0 FROM entries WHERE key = ?1",
                        params![key],
                        |row| row.get(0),
                    )
                    .unwrap_or(false);
                if !exists {
                    if let Ok(value) = std::fs::read_to_string(&path) {
                        if !value.trim().is_empty() {
                            let _ = db.execute(
                                "INSERT OR REPLACE INTO entries (key, value) VALUES (?1, ?2)",
                                params![key, value],
                            );
                        }
                    }
                }
            }
        }
    }

    /// Remember a key-value pair.
    pub fn remember(&self, key: &str, value: &str) {
        let Some(db) = self.locked_db() else { return };
        if let Err(e) = db
            .execute(
                "INSERT OR REPLACE INTO entries (key, value, updated_at) VALUES (?1, ?2, datetime('now'))",
                params![key, value],
            )
        {
            tracing::warn!(error = %e, "failed to remember {key}");
        }
    }

    /// Forget a key.
    /// Returns true if the key existed and was removed.
    pub fn forget(&self, key: &str) -> bool {
        let Some(db) = self.locked_db() else {
            return false;
        };
        db.execute("DELETE FROM entries WHERE key = ?1", params![key])
            .unwrap_or(0)
            > 0
    }

    /// Recall a value by key.
    #[must_use]
    pub fn recall(&self, key: &str) -> Option<String> {
        let db = self.locked_db()?;
        db.query_row(
            "SELECT value FROM entries WHERE key = ?1",
            params![key],
            |row| row.get::<_, String>(0),
        )
        .ok()
    }

    /// Search memory by query using FTS5 full-text search.
    /// Returns top-k results sorted by relevance (best first).
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<(String, String)> {
        const K: usize = 5;

        if query.trim().is_empty() {
            // No query → return most recent entries.
            return self.recent_k(K);
        }

        // Sanitize query for FTS5: escape special chars, use prefix matching.
        let sanitized: String = query
            .chars()
            .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-' || *c == '_')
            .collect();

        if sanitized.trim().is_empty() {
            return self.recent_k(K);
        }

        // Use FTS5 with prefix matching for partial-word search.
        let fts_query = sanitized
            .split_whitespace()
            .map(|term| format!("{term}*"))
            .collect::<Vec<_>>()
            .join(" AND ");

        let Some(db) = self.locked_db() else {
            return Vec::new();
        };
        let mut stmt = match db.prepare(
            "SELECT e.key, e.value
             FROM entries e
             JOIN entries_fts f ON e.rowid = f.rowid
             WHERE entries_fts MATCH ?1
             ORDER BY rank
             LIMIT ?2",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        stmt.query_map(params![fts_query, K as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|r| r.ok())
        .collect()
    }

    /// Return the most recent k entries (by updated_at).
    fn recent_k(&self, k: usize) -> Vec<(String, String)> {
        let Some(db) = self.locked_db() else {
            return Vec::new();
        };
        let mut stmt =
            match db.prepare("SELECT key, value FROM entries ORDER BY updated_at DESC LIMIT ?1") {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };

        stmt.query_map(params![k as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|r| r.ok())
        .collect()
    }

    /// List all memory entries, sorted by key.
    #[must_use]
    pub fn list(&self) -> Vec<(String, String)> {
        let Some(db) = self.locked_db() else {
            return Vec::new();
        };
        let mut stmt = match db.prepare("SELECT key, value FROM entries ORDER BY key") {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };

        stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|r| r.ok())
        .collect()
    }
}

/// Get the database path.
///
/// Resolves via [`dtcloud_data_dir`] — returns `None` when `$HOME` is
/// unset (caller treats it as "memory disabled"; the `Memory::load`
/// function already has a "no-op" path that handles a missing DB).
fn db_path() -> Option<PathBuf> {
    Some(dtcloud_data_dir()?.join("memory.db"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_memory() -> Memory {
        // Use an in-memory database for testing.
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS entries (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
                key, value, content='entries', content_rowid='rowid'
            );
            CREATE TRIGGER IF NOT EXISTS entries_ai AFTER INSERT ON entries BEGIN
                INSERT INTO entries_fts(rowid, key, value) VALUES (new.rowid, new.key, new.value);
            END;
            CREATE TRIGGER IF NOT EXISTS entries_ad AFTER DELETE ON entries BEGIN
                INSERT INTO entries_fts(entries_fts, rowid, key, value) VALUES('delete', old.rowid, old.key, old.value);
            END;
            CREATE TRIGGER IF NOT EXISTS entries_au AFTER UPDATE ON entries BEGIN
                INSERT INTO entries_fts(entries_fts, rowid, key, value) VALUES('delete', old.rowid, old.key, old.value);
                INSERT INTO entries_fts(rowid, key, value) VALUES (new.rowid, new.key, new.value);
            END;",
        )
        .unwrap();
        Memory {
            db: Some(Arc::new(Mutex::new(db))),
        }
    }

    #[test]
    fn test_remember_and_recall() {
        let m = test_memory();
        m.remember("rust", "Rust is a systems programming language");
        assert_eq!(
            m.recall("rust"),
            Some("Rust is a systems programming language".to_string())
        );
        assert_eq!(m.recall("nonexistent"), None);
    }

    #[test]
    fn test_forget() {
        let m = test_memory();
        m.remember("key1", "value1");
        assert!(m.forget("key1"));
        assert!(!m.forget("key1"));
        assert_eq!(m.recall("key1"), None);
    }

    #[test]
    fn test_search_fts() {
        let m = test_memory();
        m.remember("rust", "Rust is a systems programming language");
        m.remember("python", "Python is a scripting language");
        m.remember("go", "Go is a compiled language");
        let results = m.search("rust programming");
        assert!(!results.is_empty());
        assert_eq!(results[0].0, "rust");
    }

    #[test]
    fn test_search_empty_store() {
        let m = test_memory();
        assert!(m.search("anything").is_empty());
    }

    #[test]
    fn test_search_no_match() {
        let m = test_memory();
        m.remember("key", "unique content");
        let results = m.search("zzzzzzzzzzz");
        assert!(results.is_empty());
    }

    #[test]
    fn test_list_empty() {
        let m = test_memory();
        assert!(m.list().is_empty());
    }

    #[test]
    fn test_list_returns_sorted() {
        let m = test_memory();
        m.remember("z", "last");
        m.remember("a", "first");
        let list = m.list();
        assert_eq!(list[0].0, "a");
        assert_eq!(list[1].0, "z");
    }

    #[test]
    fn test_update_existing_key() {
        let m = test_memory();
        m.remember("key", "original");
        m.remember("key", "updated");
        assert_eq!(m.recall("key"), Some("updated".to_string()));
    }

    #[test]
    fn test_chinese_text_storage() {
        let m = test_memory();
        let text = "Rust 是一门系统编程语言，注重安全和性能。";
        m.remember("zh", text);
        // Verify storage and retrieval work for Chinese text
        assert_eq!(m.recall("zh"), Some(text.to_string()));
        // FTS5 default tokenizer doesn't segment CJK, but the key lookup works
        assert!(m.recall("zh").unwrap().contains("编程语言"));
    }

    #[test]
    fn test_empty_key_remember() {
        let m = test_memory();
        m.remember("", "empty key value");
        assert_eq!(m.recall(""), Some("empty key value".to_string()));
    }

    #[test]
    fn test_empty_value_remember() {
        let m = test_memory();
        m.remember("empty-val", "");
        assert_eq!(m.recall("empty-val"), Some("".to_string()));
    }

    #[test]
    fn test_special_characters_in_key() {
        let m = test_memory();
        m.remember("key-with-dashes", "value1");
        m.remember("key.with.dots", "value2");
        m.remember("key/with/slashes", "value3");
        assert_eq!(m.recall("key-with-dashes"), Some("value1".to_string()));
        assert_eq!(m.recall("key.with.dots"), Some("value2".to_string()));
        assert_eq!(m.recall("key/with/slashes"), Some("value3".to_string()));
    }

    #[test]
    fn test_large_value_storage() {
        let m = test_memory();
        let large = "A".repeat(10000);
        m.remember("large", &large);
        let stored = m.recall("large").unwrap();
        assert_eq!(stored.len(), 10000);
        assert_eq!(stored, large);
    }

    #[test]
    fn test_multiple_entries_and_search_ranking() {
        let m = test_memory();
        m.remember("k1", "Rust async programming with tokio");
        m.remember("k2", "Rust systems programming");
        m.remember("k3", "Python async programming");
        // Search for "rust" should find k1 and k2 but not k3
        let results = m.search("rust");
        let keys: Vec<&str> = results.iter().map(|(k, _)| k.as_str()).collect();
        assert!(keys.contains(&"k1"), "k1 should match");
        assert!(keys.contains(&"k2"), "k2 should match");
        assert!(!keys.contains(&"k3"), "k3 should not match");
    }

    #[test]
    fn test_forget_nonexistent_key() {
        let m = test_memory();
        assert!(!m.forget("i-dont-exist"));
    }

    #[test]
    fn test_remember_overwrite_updates_fts() {
        let m = test_memory();
        m.remember("key", "original content");
        // Search should find it
        assert!(!m.search("original").is_empty());
        // Overwrite
        m.remember("key", "completely different");
        // Old content should no longer be searchable
        assert!(
            m.search("original").is_empty(),
            "FTS should reflect new content"
        );
        // New content should be searchable
        assert!(
            !m.search("different").is_empty(),
            "FTS should find new content"
        );
    }

    #[test]
    fn memory_purge_keeps_most_recent_n() {
        let memory = test_memory();
        {
            let db = memory.locked_db().unwrap();
            for i in 0..(MEMORY_MAX_ENTRIES + 10) {
                db.execute(
                    "INSERT INTO entries (key, value, updated_at) VALUES (?1, ?2, ?3)",
                    params![format!("key-{i}"), format!("value-{i}"), format!("{i:020}"),],
                )
                .unwrap();
            }
            purge_entries(&db);
        }

        assert_eq!(memory.list().len(), MEMORY_MAX_ENTRIES);
        assert_eq!(memory.recall("key-9"), None);
        assert_eq!(memory.recall("key-10"), Some("value-10".to_string()));
        assert_eq!(
            memory.recall(&format!("key-{}", MEMORY_MAX_ENTRIES + 9)),
            Some(format!("value-{}", MEMORY_MAX_ENTRIES + 9))
        );
    }

    #[test]
    #[serial_test::serial]
    fn remember_100_times_with_cached_load_is_fast() {
        let mut home = std::env::temp_dir();
        home.push(format!(
            "dtcloud-memory-perf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&home).unwrap();
        let previous_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &home);

        // 首次加载包含建库、建表和 PRAGMA 初始化；本测试只衡量缓存连接路径。
        let _ = Memory::load();
        let started = std::time::Instant::now();
        for i in 0..100 {
            let memory = Memory::load();
            memory.remember(&format!("perf-{i}"), "cached connection");
        }
        let elapsed = started.elapsed();

        match previous_home {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(home);

        assert!(
            elapsed < std::time::Duration::from_millis(100),
            "100 cached remember calls took {elapsed:?}"
        );
    }

    #[test]
    fn load_from_uses_explicit_path_without_touching_home() {
        // 不碰真实 $HOME：显式路径库与进程级缓存单例互不影响。
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("memory.db");
        let m = Memory::load_from(&db);
        m.remember("k", "v");
        assert_eq!(m.recall("k"), Some("v".to_string()));
        assert!(db.exists());
        // 重开同一路径（新连接）仍读到数据 → 确实落盘。
        let m2 = Memory::load_from(&db);
        assert_eq!(m2.recall("k"), Some("v".to_string()));
    }

    #[test]
    fn load_from_migrates_legacy_md_dir_next_to_db() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("memory");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("note.md"), "legacy value").unwrap();

        let m = Memory::load_from(&tmp.path().join("memory.db"));
        assert_eq!(m.recall("note"), Some("legacy value".to_string()));
    }

    #[test]
    fn injection_summary_combines_summary_and_recent_entries() {
        let m = test_memory();
        // 空库：None。
        assert!(consolidate::injection_summary(&m).is_none());
        // 写入摘要 + 普通条目。
        m.remember("__memory_summary__", "## 决策\n- 用 SQLite 存记忆");
        m.remember("rust", "Rust 是系统语言");
        m.remember("editor", "用户偏好 VSCode");
        let inj = consolidate::injection_summary(&m).expect("有摘要必返回");
        assert!(inj.contains("# Memory"));
        assert!(inj.contains("用 SQLite 存记忆"));
        assert!(inj.contains("# Recent entries"));
        assert!(inj.contains("rust: Rust 是系统语言"));
        // 摘要条目自身不进 Recent。
        let recent_section = inj.split("# Recent entries").nth(1).unwrap_or("");
        assert!(!recent_section.contains("__memory_summary__"));
    }
}
