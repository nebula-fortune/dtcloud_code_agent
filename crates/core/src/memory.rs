//! Persistent memory: cross-session memory stored in ~/.reasonix/memory/.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Memory store: key-value pairs persisted to disk.
#[derive(Debug, Default)]
pub struct Memory {
    entries: HashMap<String, String>,
    dir: PathBuf,
}

impl Memory {
    /// Load memory from disk.
    pub fn load() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let dir = PathBuf::from(home).join(".reasonix").join("memory");
        std::fs::create_dir_all(&dir).ok();

        let mut entries = HashMap::new();
        if let Ok(files) = std::fs::read_dir(&dir) {
            for file in files.flatten() {
                let path = file.path();
                if path.extension().and_then(|e| e.to_str()) != Some("md") {
                    continue;
                }
                let key = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
                if let Ok(value) = std::fs::read_to_string(&path) {
                    entries.insert(key, value);
                }
            }
        }

        Self { entries, dir }
    }

    /// Remember a key-value pair.
    pub fn remember(&mut self, key: &str, value: &str) {
        self.entries.insert(key.to_string(), value.to_string());
        let path = self.dir.join(format!("{}.md", key));
        std::fs::write(&path, value).ok();
    }

    /// Forget a key.
    pub fn forget(&mut self, key: &str) -> bool {
        let removed = self.entries.remove(key).is_some();
        if removed {
            let path = self.dir.join(format!("{}.md", key));
            std::fs::remove_file(path).ok();
        }
        removed
    }

    /// Recall a value by key.
    pub fn recall(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|s| s.as_str())
    }

    /// Search memory by keyword (simple substring match).
    pub fn search(&self, query: &str) -> Vec<(&str, &str)> {
        let lower = query.to_lowercase();
        self.entries
            .iter()
            .filter(|(k, v)| k.to_lowercase().contains(&lower) || v.to_lowercase().contains(&lower))
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    /// List all memory entries.
    pub fn list(&self) -> Vec<(&str, &str)> {
        let mut entries: Vec<_> = self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        entries.sort_by_key(|(k, _)| *k);
        entries
    }
}
