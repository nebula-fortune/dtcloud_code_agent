//! Persistent memory: cross-session memory stored in ~/.dtcloud-code/memory/.

use std::collections::HashMap;
use std::path::PathBuf;

/// Memory store: key-value pairs persisted to disk.
#[derive(Debug, Default)]
pub struct Memory {
    entries: HashMap<String, String>,
    dir: PathBuf,
}

impl Memory {
    /// Load memory from disk.
    #[must_use]
    pub fn load() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        let dir = PathBuf::from(home).join(".dtcloud-code").join("memory");
        std::fs::create_dir_all(&dir).ok();

        let mut entries = HashMap::new();
        if let Ok(files) = std::fs::read_dir(&dir) {
            for file in files.flatten() {
                let path = file.path();
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| !e.eq_ignore_ascii_case("md"))
                {
                    continue;
                }
                let key = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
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
        let path = self.dir.join(format!("{key}.md"));
        std::fs::write(&path, value).ok();
    }

    /// Forget a key.
    pub fn forget(&mut self, key: &str) -> bool {
        let removed = self.entries.remove(key).is_some();
        if removed {
            let path = self.dir.join(format!("{key}.md"));
            std::fs::remove_file(path).ok();
        }
        removed
    }

    /// Recall a value by key.
    #[must_use]
    pub fn recall(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(std::string::String::as_str)
    }

    /// Search memory by query using BM25 scoring. Returns top-k results
    /// sorted by relevance (best first). Falls back to recent-k when query
    /// is empty or no terms match.
    #[must_use]
    pub fn search(&self, query: &str) -> Vec<(&str, &str)> {
        const K: usize = 5;
        const K1: f64 = 1.2;
        const B: f64 = 0.75;

        if self.entries.is_empty() {
            return Vec::new();
        }

        let terms: Vec<String> = tokenize(query);
        if terms.is_empty() {
            // No query terms → return most recent entries (by file mtime).
            return self.recent_k(K);
        }

        let n = self.entries.len() as f64;
        let avgdl = self
            .entries
            .values()
            .map(|v| tokenize(v).len() as f64)
            .sum::<f64>()
            / n;

        // IDF for each term: log((N - df + 0.5) / (df + 0.5) + 1)
        let mut df = HashMap::<String, usize>::new();
        for value in self.entries.values() {
            let doc_terms = tokenize(value);
            let mut seen = std::collections::HashSet::<String>::new();
            for t in doc_terms {
                if seen.insert(t.clone()) {
                    *df.entry(t).or_insert(0) += 1;
                }
            }
        }
        for key in self.entries.keys() {
            let key_terms = tokenize(key);
            let mut seen = std::collections::HashSet::<String>::new();
            for t in key_terms {
                if seen.insert(t.clone()) {
                    *df.entry(t).or_insert(0) += 1;
                }
            }
        }

        let idf: HashMap<String, f64> = df
            .into_iter()
            .map(|(term, freq)| {
                let idf_val = ((n - freq as f64 + 0.5) / (freq as f64 + 0.5) + 1.0).ln();
                (term, idf_val)
            })
            .collect();

        // Score each entry.
        let mut scored: Vec<(f64, &str, &str)> = Vec::new();
        for (key, value) in &self.entries {
            let mut score = 0.0_f64;

            // Score from value tokens.
            let doc_terms = tokenize(value);
            let dl = doc_terms.len() as f64;
            let mut tf_map: HashMap<String, usize> = HashMap::new();
            for t in &doc_terms {
                *tf_map.entry(t.clone()).or_insert(0) += 1;
            }
            for q_term in &terms {
                let tf = *tf_map.get(q_term).unwrap_or(&0) as f64;
                let idf_val = idf.get(q_term).copied().unwrap_or(0.0);
                let numerator = tf * (K1 + 1.0);
                let denominator = tf + K1 * (1.0 - B + B * dl / avgdl);
                score += idf_val * numerator / denominator;
            }

            // Also score from key tokens (boosted 2x).
            let key_terms = tokenize(key);
            let kl = key_terms.len() as f64;
            let mut ktf: HashMap<String, usize> = HashMap::new();
            for t in &key_terms {
                *ktf.entry(t.clone()).or_insert(0) += 1;
            }
            for q_term in &terms {
                let tf = *ktf.get(q_term).unwrap_or(&0) as f64;
                let idf_val = idf.get(q_term).copied().unwrap_or(0.0);
                let numerator = tf * (K1 + 1.0);
                let denominator = tf + K1 * (1.0 - B + B * kl / avgdl.max(1.0));
                score += 2.0 * idf_val * numerator / denominator;
            }

            if score > 0.0 {
                scored.push((score, key.as_str(), value.as_str()));
            }
        }

        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(K);
        scored.into_iter().map(|(_, k, v)| (k, v)).collect()
    }

    /// Return the most recent k entries (by file modification time).
    fn recent_k(&self, k: usize) -> Vec<(&str, &str)> {
        let mut entries: Vec<_> = self.entries.iter().collect();
        entries.sort_by_cached_key(|(key, _)| {
            let path = self.dir.join(format!("{key}.md"));
            std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        });
        entries.reverse();
        entries.truncate(k);
        entries
            .into_iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }

    /// List all memory entries.
    #[must_use]
    pub fn list(&self) -> Vec<(&str, &str)> {
        let mut entries: Vec<_> = self
            .entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        entries.sort_by_key(|(k, _)| *k);
        entries
    }
}

/// Simple whitespace + punctuation tokenizer, lowercased.
fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| c.is_whitespace() || c.is_ascii_punctuation())
        .filter(|s| s.len() >= 2)
        .map(std::string::ToString::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_splits_and_lowercases() {
        let tokens = tokenize("Hello, World!  foo-bar");
        assert_eq!(tokens, vec!["hello", "world", "foo", "bar"]);
    }

    #[test]
    fn bm25_ranks_relevant_higher() {
        let mut m = Memory::default();
        // Bypass disk — just populate entries directly.
        m.entries.insert(
            "rust".into(),
            "Rust is a systems programming language".into(),
        );
        m.entries
            .insert("python".into(), "Python is a scripting language".into());
        m.entries
            .insert("go".into(), "Go is a compiled language".into());
        let results = m.search("rust programming");
        assert!(!results.is_empty());
        assert_eq!(results[0].0, "rust"); // most relevant first
    }

    #[test]
    fn tokenize_filters_short_words() {
        let tokens = tokenize("a i");
        assert!(tokens.is_empty(), "single char words filtered");
    }

    #[test]
    fn tokenize_empty_string() {
        let tokens = tokenize("");
        assert!(tokens.is_empty());
    }

    #[test]
    fn tokenize_punctuation_only() {
        let tokens = tokenize("!!! ??? ...");
        assert!(tokens.is_empty());
    }

    #[test]
    fn tokenize_unicode() {
        let tokens = tokenize("Rust编程 语言");
        assert!(tokens.iter().any(|t| t == "rust编程"));
        assert!(tokens.iter().any(|t| t == "语言"));
    }

    #[test]
    fn search_empty_store() {
        let m = Memory::default();
        assert!(m.search("anything").is_empty());
    }

    #[test]
    fn search_no_match() {
        let mut m = Memory::default();
        m.entries.insert("key".into(), "unique content".into());
        let results = m.search("zzzzzzzzzz");
        assert!(results.is_empty());
    }

    #[test]
    fn list_empty() {
        let m = Memory::default();
        assert!(m.list().is_empty());
    }

    #[test]
    fn list_returns_sorted() {
        let mut m = Memory::default();
        m.entries.insert("z".into(), "last".into());
        m.entries.insert("a".into(), "first".into());
        let list = m.list();
        assert_eq!(list[0].0, "a");
        assert_eq!(list[1].0, "z");
    }
}
