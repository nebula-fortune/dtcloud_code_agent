//! Memory tools: remember, recall, forget.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

// --- remember ---

pub struct Remember;

#[derive(Deserialize)]
struct RememberArgs {
    key: String,
    value: String,
}

#[async_trait]
impl Tool for Remember {
    fn name(&self) -> &'static str {
        "remember"
    }
    fn description(&self) -> &'static str {
        "Save a key-value pair to persistent memory (survives across sessions). Stored in ~/.dtcloud-code/memory/."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "key": { "type": "string", "description": "Memory key" },
                "value": { "type": "string", "description": "Value to remember" }
            },
            "required": ["key", "value"]
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: RememberArgs = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;
        let key = args.key.clone();
        let value = args.value.clone();
        // Memory::load opens a synchronous rusqlite connection (Connection is
        // !Send) — run load + op on a blocking thread so we never hold it
        // across an await or block the async runtime.
        tokio::task::spawn_blocking(move || {
            let mem = dtcloud_code_memory::Memory::load();
            mem.remember(&args.key, &args.value);
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("memory task failed: {e}"))
        })?;
        Ok(format!("Remembered: {key} = {value}"))
    }
}

// --- recall ---

pub struct Recall;

#[derive(Deserialize)]
struct RecallArgs {
    key: String,
}

#[async_trait]
impl Tool for Recall {
    fn name(&self) -> &'static str {
        "recall"
    }
    fn description(&self) -> &'static str {
        "Recall a value from persistent memory by key. Search across sessions."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "key": { "type": "string", "description": "Memory key to recall" }
            },
            "required": ["key"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }
    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: RecallArgs = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;
        // rusqlite is synchronous + !Send → run on a blocking thread.
        tokio::task::spawn_blocking(move || {
            let mem = dtcloud_code_memory::Memory::load();
            if let Some(value) = mem.recall(&args.key) {
                value
            } else {
                let results = mem.search(&args.key);
                if results.is_empty() {
                    format!("No memory found for '{}'", args.key)
                } else {
                    let lines: Vec<String> =
                        results.iter().map(|(k, v)| format!("{k}: {v}")).collect();
                    format!("Search results:\n{}", lines.join("\n"))
                }
            }
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("memory task failed: {e}"))
        })
    }
}

// --- forget ---

pub struct Forget;

#[derive(Deserialize)]
struct ForgetArgs {
    key: String,
}

#[async_trait]
impl Tool for Forget {
    fn name(&self) -> &'static str {
        "forget"
    }
    fn description(&self) -> &'static str {
        "Delete a key from persistent memory."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "key": { "type": "string", "description": "Memory key to forget" }
            },
            "required": ["key"]
        })
    }
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: ForgetArgs = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;
        // rusqlite is synchronous + !Send → run on a blocking thread.
        tokio::task::spawn_blocking(move || {
            let mem = dtcloud_code_memory::Memory::load();
            if mem.forget(&args.key) {
                format!("Forgot: {}", args.key)
            } else {
                format!("Key '{}' not found in memory", args.key)
            }
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("memory task failed: {e}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Global mutex serializing memory tests so HOME override + memory.db
    /// mutations don't race across parallel test threads.
    static HOME_LOCK: Mutex<()> = Mutex::new(());

    /// RAII helper: snapshot $HOME, swap to a unique temp dir for the duration
    /// of the test, and restore on drop.
    struct ScopedHome {
        prev: Option<String>,
        _guard: std::sync::MutexGuard<'static, ()>,
        path: std::path::PathBuf,
    }

    impl ScopedHome {
        fn new(label: &str) -> Self {
            let guard = HOME_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut p = std::env::temp_dir();
            p.push(format!(
                "dtcloud-mem-{}-{}-{}-{}",
                std::process::id(),
                label,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                rand_suffix(),
            ));
            std::fs::write(&p, []).unwrap();
            let prev = std::env::var("HOME").ok();
            std::env::set_var("HOME", &p);
            Self {
                prev,
                _guard: guard,
                path: p,
            }
        }
    }

    impl Drop for ScopedHome {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn rand_suffix() -> u64 {
        use std::hash::{BuildHasher, Hasher, RandomState};
        let mut h = RandomState::new().build_hasher();
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        );
        h.finish()
    }

    #[tokio::test]
    async fn remember_then_recall_round_trip() {
        let _h = ScopedHome::new("round");
        Remember
            .execute(serde_json::json!({
                "key": "fav_color",
                "value": "blue",
            }))
            .await
            .unwrap();
        let got = Recall
            .execute(serde_json::json!({ "key": "fav_color" }))
            .await
            .unwrap();
        assert_eq!(got, "blue");
    }

    #[tokio::test]
    async fn recall_missing_key_returns_message() {
        let _h = ScopedHome::new("missing");
        let got = Recall
            .execute(serde_json::json!({ "key": "definitely-absent-zzz" }))
            .await
            .unwrap();
        assert!(got.starts_with("No memory found"), "got: {got}");
    }

    #[tokio::test]
    async fn forget_existing_key_succeeds() {
        let _h = ScopedHome::new("forget");
        Remember
            .execute(serde_json::json!({ "key": "tmp", "value": "v" }))
            .await
            .unwrap();
        let out = Forget
            .execute(serde_json::json!({ "key": "tmp" }))
            .await
            .unwrap();
        assert!(out.contains("Forgot"), "got: {out}");
    }

    #[tokio::test]
    async fn forget_missing_key_is_graceful() {
        let _h = ScopedHome::new("forget-miss");
        let out = Forget
            .execute(serde_json::json!({ "key": "no-such-key-zzz" }))
            .await
            .unwrap();
        assert!(out.contains("not found"), "got: {out}");
    }

    #[tokio::test]
    async fn remember_invalid_args_errors() {
        let err = Remember
            .execute(serde_json::json!({ "key": "x" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }
}
