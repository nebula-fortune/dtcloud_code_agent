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
        let mut mem = dtcloud_code_core::memory::Memory::load();
        mem.remember(&args.key, &args.value);
        Ok(format!("Remembered: {} = {}", args.key, args.value))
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

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: RecallArgs = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;
        let mem = dtcloud_code_core::memory::Memory::load();
        if let Some(value) = mem.recall(&args.key) { Ok(value.to_string()) } else {
            let results = mem.search(&args.key);
            if results.is_empty() {
                Ok(format!("No memory found for '{}'", args.key))
            } else {
                let lines: Vec<String> = results
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect();
                Ok(format!("Search results:\n{}", lines.join("\n")))
            }
        }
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
        let mut mem = dtcloud_code_core::memory::Memory::load();
        if mem.forget(&args.key) {
            Ok(format!("Forgot: {}", args.key))
        } else {
            Ok(format!("Key '{}' not found in memory", args.key))
        }
    }
}
