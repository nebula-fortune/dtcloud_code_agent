//! Tool trait and registry.

use crate::error::Result;
use async_trait::async_trait;
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// A tool that the agent can invoke.
#[async_trait]
pub trait Tool: Send + Sync {
    /// The tool name (e.g. "`read_file`").
    fn name(&self) -> &str;

    /// Human-readable description for the model.
    fn description(&self) -> &str;

    /// JSON Schema for the tool's parameters.
    fn schema(&self) -> serde_json::Value;

    /// Whether this tool only reads (no side effects).
    fn read_only(&self) -> bool {
        false
    }

    /// Execute the tool with JSON-encoded arguments.
    async fn execute(&self, args: serde_json::Value) -> Result<String>;
}

/// Runtime registry of available tools.
#[derive(Default)]
pub struct Registry {
    tools: HashMap<String, Arc<dyn Tool>>,
    // 惰性构建并缓存的 schema 快照。仅在 `register` 改变工具集时失效，
    // 下次 `schemas()` 调用时重建。以 `Arc` 缓存，使得每个 LLM round 仅做
    // 一次原子引用计数自增，而不必重新执行每个工具的 `schema()`（会重建
    // 一棵新的 `serde_json::Value`）以及对 name/description 的 `to_string`。
    schemas_cache: OnceCell<Arc<Vec<crate::provider::ToolSchema>>>,
}

impl Registry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a tool.
    pub fn register(&mut self, tool: Arc<dyn Tool>) {
        self.tools.insert(tool.name().to_string(), tool);
        // 工具集已变，令缓存失效，下次 `schemas()` 重建。
        self.schemas_cache = OnceCell::new();
    }

    /// Look up a tool by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.get(name)
    }

    /// List all registered tools.
    #[must_use]
    pub fn list(&self) -> Vec<&Arc<dyn Tool>> {
        self.tools.values().collect()
    }

    /// Build a new registry excluding any tool whose `name()` matches one of
    /// `excluded`. Used by the TUI's Plan mode to hide write-capable tools
    /// (write_file / edit_file / move_file / bash) from the agent's view, so
    /// the model never sees them and cannot plan around them. The returned
    /// registry shares the underlying `Arc<dyn Tool>` instances with `self`.
    #[must_use]
    pub fn excluding(&self, excluded: &[&str]) -> Self {
        let mut out = Registry::new();
        for tool in self.tools.values() {
            if !excluded.iter().any(|n| *n == tool.name()) {
                out.register(Arc::clone(tool));
            }
        }
        out
    }

    /// Build tool schemas for inclusion in a provider request.
    ///
    /// Returns a cheaply-clonable [`Arc`] handle into a cached snapshot.
    /// The snapshot is built once (lazily, on first call after a `register`)
    /// and reused across every LLM round, so the per-tool `schema()` rebuild
    /// and `name`/`description` allocations happen at most once per tool set
    /// change instead of every round.
    #[must_use]
    pub fn schemas(&self) -> Arc<Vec<crate::provider::ToolSchema>> {
        self.schemas_cache
            .get_or_init(|| {
                Arc::new(
                    self.tools
                        .values()
                        .map(|t| crate::provider::ToolSchema {
                            name: t.name().to_string(),
                            description: t.description().to_string(),
                            parameters: t.schema(),
                        })
                        .collect(),
                )
            })
            .clone()
    }

    /// Number of registered tools.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether the registry is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

/// A descriptor for a built-in tool (used in the explicit registration array).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDescriptor {
    pub name: String,
    pub description: String,
    pub read_only: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Result;
    use async_trait::async_trait;

    struct TestTool;

    #[async_trait]
    impl Tool for TestTool {
        fn name(&self) -> &'static str {
            "test_tool"
        }
        fn description(&self) -> &'static str {
            "A test tool"
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            Ok("done".to_string())
        }
    }

    struct ReadOnlyTool;

    #[async_trait]
    impl Tool for ReadOnlyTool {
        fn name(&self) -> &'static str {
            "read_tool"
        }
        fn description(&self) -> &'static str {
            "Read only"
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            Ok("read".to_string())
        }
    }

    #[test]
    fn test_registry_new_is_empty() {
        let r = Registry::new();
        assert!(r.is_empty());
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn test_registry_register_and_get() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        assert!(!r.is_empty());
        assert_eq!(r.len(), 1);
        assert!(r.get("test_tool").is_some());
        assert!(r.get("nonexistent").is_none());
    }

    #[test]
    fn test_registry_list() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        r.register(Arc::new(ReadOnlyTool));
        assert_eq!(r.list().len(), 2);
    }

    #[test]
    fn test_registry_excluding() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        r.register(Arc::new(ReadOnlyTool));
        let filtered = r.excluding(&["test_tool"]);
        assert_eq!(filtered.len(), 1);
        assert!(filtered.get("read_tool").is_some());
        assert!(filtered.get("test_tool").is_none());
        // Original unchanged.
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn test_registry_schemas() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        let schemas = r.schemas();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].name, "test_tool");
        assert_eq!(schemas[0].description, "A test tool");
    }

    #[test]
    fn test_tool_read_only_default() {
        assert!(!TestTool.read_only());
        assert!(ReadOnlyTool.read_only());
    }

    #[test]
    fn test_tool_descriptor_serde() {
        let d = ToolDescriptor {
            name: "bash".into(),
            description: "Run shell commands".into(),
            read_only: false,
        };
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains("bash"));
        let back: ToolDescriptor = serde_json::from_str(&json).unwrap();
        assert_eq!(back.name, "bash");
    }
}
