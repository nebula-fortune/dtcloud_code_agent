//! Tool trait and registry.

use crate::error::Result;
use async_trait::async_trait;
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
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

    /// Whether this tool may execute concurrently with other parallel-safe
    /// tools in the same batch. Opt-in (default `false`): independent of
    /// `read_only`, which describes the *permission* axis — interactive
    /// (`ask_user`), stateful (`browser_tool`, `use_skill`) and spawn-style
    /// (`subagent`) tools can be `read_only` yet must stay sequential.
    fn parallel_safe(&self) -> bool {
        false
    }

    /// Execute the tool with JSON-encoded arguments.
    async fn execute(&self, args: serde_json::Value) -> Result<String>;

    /// Project the domain output into model-facing content.
    ///
    /// By default returns output unchanged. Tools may override to add structured
    /// annotations, trim verbose details, or wrap the domain output in a
    /// presentation format better suited to the LLM.
    ///
    /// `input` is the decoded tool arguments that produced this output, so the
    /// projection can vary by caller intent (e.g. a path-aware summary).
    fn to_model_output(&self, _input: &serde_json::Value, output: &str) -> String {
        output.to_string()
    }
}

/// Opaque scope token returned by [`Registry::push_scope`]. Pass it to
/// [`Registry::pop_scope`] to remove tools registered within this scope.
///
/// Scopes nest: each `push_scope` returns a new token. Popping an inner
/// scope removes only tools registered in that scope; outer scopes are
/// unaffected.
#[derive(Debug, Clone)]
pub struct RegistryScope {
    scope_index: usize,
}

/// A snapshot of the registry version, captured for staleness checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistryVersion(pub(crate) u64);

/// Runtime registry of available tools.
pub struct Registry {
    tools: HashMap<String, Arc<dyn Tool>>,
    schemas_cache: OnceCell<Arc<Vec<crate::provider::ToolSchema>>>,
    version: AtomicU64,
    /// Stack of scope state: each entry records the tool names that existed
    /// before that scope was opened. On pop, we diff: remove any tool whose
    /// name isn't in the saved snapshot AND isn't in an outer scope snapshot.
    scopes: Vec<Vec<String>>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            tools: HashMap::default(),
            schemas_cache: OnceCell::new(),
            version: AtomicU64::new(0),
            scopes: Vec::new(),
        }
    }
}

impl Registry {
    /// Create an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a tool. Returns the new registry version after insertion.
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> RegistryVersion {
        self.tools.insert(tool.name().to_string(), tool);
        // 工具集已变，令缓存失效，下次 `schemas()` 重建。
        self.schemas_cache = OnceCell::new();
        self.bump_version()
    }

    /// Remove a tool by name. Returns whether a tool was removed.
    pub fn unregister(&mut self, name: &str) -> bool {
        let removed = self.tools.remove(name).is_some();
        if removed {
            self.schemas_cache = OnceCell::new();
            self.bump_version();
        }
        removed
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

    // ── Versioning & stale rejection ──

    /// Current registry version (monotonically increasing).
    #[must_use]
    pub fn version(&self) -> RegistryVersion {
        RegistryVersion(self.version.load(Ordering::Relaxed))
    }

    /// Check whether `captured` matches the current version.
    ///
    /// When this returns `false`, the tool schemas the model received during
    /// its turn no longer match the registry — at least one tool was
    /// registered or removed since the LLM request was built. The caller
    /// should reject the call as stale (对标 OpenCode V2 stale rejection).
    #[must_use]
    pub fn is_stale(&self, captured: RegistryVersion) -> bool {
        self.version() != captured
    }

    fn bump_version(&mut self) -> RegistryVersion {
        let v = self.version.fetch_add(1, Ordering::Relaxed) + 1;
        RegistryVersion(v)
    }

    // ── Scoped registration ──

    /// Open a new registration scope. Tools registered after this call (and
    /// before [`pop_scope`](Self::pop_scope) is called with the returned token)
    /// will be removed when the scope is popped.
    ///
    /// Scopes nest: each `push_scope` returns a new token. Popping an inner
    /// scope removes only tools registered in that scope; outer scopes are
    /// unaffected.
    #[must_use = "scope token unused; pass to pop_scope to remove scoped tools"]
    pub fn push_scope(&mut self) -> RegistryScope {
        let snapshot: Vec<String> = self.tools.keys().cloned().collect();
        self.scopes.push(snapshot);
        let idx = self.scopes.len() - 1;
        self.bump_version();
        RegistryScope { scope_index: idx }
    }

    /// Pop the innermost scope, removing all tools registered since it was
    /// opened. Callers normally use the [`RegistryScope`] guard's `Drop` impl
    /// instead of calling this directly.
    pub fn pop_scope(&mut self, scope: RegistryScope) -> bool {
        let idx = scope.scope_index;
        if idx >= self.scopes.len() {
            return false;
        }
        // Pop scopes from back to front. For each popped scope, diff the
        // current tool set against its snapshot: tools whose names weren't
        // in the snapshot were registered while this scope was active, so
        // they get removed.
        while self.scopes.len() > idx {
            let snapshot = self.scopes.pop().unwrap();
            let snapshot_set: std::collections::HashSet<&str> =
                snapshot.iter().map(String::as_str).collect();
            let to_remove: Vec<String> = self
                .tools
                .keys()
                .filter(|k| !snapshot_set.contains(k.as_str()))
                .cloned()
                .collect();
            for name in to_remove {
                self.tools.remove(&name);
            }
        }
        self.schemas_cache = OnceCell::new();
        self.bump_version();
        true
    }
}

/// A descriptor for a built-in tool (used in the explicit registration array).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDescriptor {
    pub name: String,
    pub description: String,
    pub read_only: bool,
}

// ── Managed output ──

/// Result of the managed-output decision.
#[derive(Debug, Clone)]
pub enum ManagedResult {
    /// Output under threshold — return inline unchanged.
    Inline(String),
    /// Output exceeded threshold — saved to file. `summary` is what the LLM
    /// should see; `file_path` is the absolute path for `read_file`.
    Stored { summary: String, file_path: String },
}

/// Configuration for managed output (passed from config to agent).
#[derive(Debug, Clone)]
pub struct ManagedOutputConfig {
    pub threshold_bytes: usize,
    pub output_dir: std::path::PathBuf,
}

/// Process a tool result through the managed-output pipeline. When `output`
/// exceeds config threshold (and threshold > 0), write the full content to
/// `<output_dir>/<session_id>/<call_id>.txt` and return a summary (head 120
/// chars + line/char stats + file path). Otherwise return inline unchanged.
pub fn manage_output(
    output: &str,
    call_id: &str,
    session_id: &str,
    config: &ManagedOutputConfig,
) -> ManagedResult {
    if config.threshold_bytes == 0 || output.len() <= config.threshold_bytes {
        return ManagedResult::Inline(output.to_string());
    }

    let base = resolve_managed_output_base(&config.output_dir);
    let dir = base.join(session_id);

    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("managed_output: failed to create {dir:?}: {e}; falling back to inline");
        return ManagedResult::Inline(format!(
            "[Managed output storage unavailable — full output follows]\n\n{output}"
        ));
    }

    let safe_id: String = call_id
        .chars()
        .map(|c| if c == '/' || c == '\0' { '_' } else { c })
        .collect();
    let file_path = dir.join(format!("{safe_id}.txt"));

    if let Err(e) = std::fs::write(&file_path, output) {
        tracing::warn!(
            "managed_output: failed to write {file_path:?}: {e}; falling back to inline"
        );
        return ManagedResult::Inline(format!(
            "[Managed output storage unavailable — full output follows]\n\n{output}"
        ));
    }

    let line_count = output.lines().count();
    let char_count = output.len();
    let head: String = output.chars().take(120).collect();
    let ellipsis = if output.len() > 120 { "…" } else { "" };

    let summary = format!(
        "Tool output saved to managed file ({char_count} chars, {line_count} lines):\n\
         {head}{ellipsis}\n\n\
         [Full output at: {path}]\n\
         Use read_file to read the full content.",
        path = file_path.display(),
    );

    ManagedResult::Stored {
        summary,
        file_path: file_path.display().to_string(),
    }
}

/// 公开包装：truncate artifact 落盘也用同一基底（outputs/ 下 truncated/ 子目录）。
pub fn resolve_managed_output_base_pub(relative: &std::path::Path) -> std::path::PathBuf {
    resolve_managed_output_base(relative)
}

fn resolve_managed_output_base(relative: &std::path::Path) -> std::path::PathBuf {
    if relative.is_absolute() {
        return relative.to_path_buf();
    }
    // 优先落 `~/.dtcloud-code`；HOME 不可解析时退到带用户名隔离的临时目录
    // （`$TMPDIR/dtcloud-code-<user>`）——此前回退到可预测的共享路径
    // `/tmp/dtcloud-code`，多用户主机上其他用户可预先创建/符号链接抢占。
    crate::util::dtcloud_data_dir_or_temp().join(relative)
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

    // ── Versioning & stale rejection ──

    #[test]
    fn test_registry_version_monotonic() {
        let mut r = Registry::new();
        let v0 = r.version();
        r.register(Arc::new(TestTool));
        let v1 = r.version();
        assert!(v1 != v0, "version should increment on register");
        r.register(Arc::new(ReadOnlyTool));
        let v2 = r.version();
        assert!(v2 != v1, "version should increment again");
    }

    #[test]
    fn test_stale_rejection_after_register() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        let captured = r.version();
        // Insert another tool → captured version is now stale
        r.register(Arc::new(ReadOnlyTool));
        assert!(r.is_stale(captured));
    }

    #[test]
    fn test_stale_not_stale_without_change() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        let captured = r.version();
        // No change → not stale
        assert!(!r.is_stale(captured));
    }

    #[test]
    fn test_unregister_increments_version() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool));
        let before = r.version();
        r.unregister("test_tool");
        assert!(r.get("test_tool").is_none());
        assert!(r.version() != before, "unregister should bump version");
    }

    #[test]
    fn test_unregister_nonexistent_unchanged() {
        let mut r = Registry::new();
        let v = r.version();
        assert!(!r.unregister("no_such_tool"));
        assert_eq!(r.version(), v, "version unchanged for no-op unregister");
    }

    // ── Scoped registration ──

    #[test]
    fn test_scope_removes_registered_tools_on_pop() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool)); // baseline tool
        let scope = r.push_scope();
        r.register(Arc::new(ReadOnlyTool)); // scoped tool
        assert_eq!(r.len(), 2);
        assert!(r.pop_scope(scope));
        assert_eq!(r.len(), 1);
        assert!(r.get("test_tool").is_some(), "baseline tool survives");
        assert!(r.get("read_tool").is_none(), "scoped tool removed");
    }

    #[test]
    fn test_nested_scopes() {
        let mut r = Registry::new();
        r.register(Arc::new(TestTool)); // baseline
        let outer = r.push_scope();
        r.register(Arc::new(ReadOnlyTool)); // outer-scoped
        let inner = r.push_scope();
        // inner scoped tool
        let inner_tool = Arc::new({
            struct InnerTool;
            #[async_trait]
            impl Tool for InnerTool {
                fn name(&self) -> &str {
                    "inner_tool"
                }
                fn description(&self) -> &str {
                    "inner"
                }
                fn schema(&self) -> serde_json::Value {
                    serde_json::json!({})
                }
                async fn execute(&self, _: serde_json::Value) -> Result<String> {
                    Ok("ok".into())
                }
            }
            InnerTool
        });
        r.register(inner_tool);
        assert_eq!(r.len(), 3);
        // Pop inner first → only inner_tool removed
        assert!(r.pop_scope(inner));
        assert_eq!(r.len(), 2);
        assert!(
            r.get("read_tool").is_some(),
            "outer-scoped tool survives inner pop"
        );
        assert!(r.get("inner_tool").is_none());
        // Pop outer → read_tool removed
        assert!(r.pop_scope(outer));
        assert_eq!(r.len(), 1);
        assert!(r.get("test_tool").is_some(), "baseline survives all pops");
    }

    // ── to_model_output default ──

    #[test]
    fn test_to_model_output_default_is_identity() {
        let input = serde_json::json!({"path": "/tmp/test"});
        let output = "raw domain output";
        assert_eq!(TestTool.to_model_output(&input, output), output);
    }
}
