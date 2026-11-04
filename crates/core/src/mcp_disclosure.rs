//! MCP 按需披露（on-demand disclosure）。
//!
//! 背景：MCP server 的全部工具 schema 在启动时注入每一轮 LLM 请求，工具
//! 一多（常见 server 动辄几十个工具）既烧 prompt token 也稀释模型对内置
//! 工具的注意力。按需披露把注册路径改为：
//!
//! 1. 启动时 MCP 工具**不进** `Registry`，改为收进 [`McpDisclosure`] 的
//!    工具目录（只暴露名字 + 一行描述，完整 schema 留在持有的 adapter 上）；
//! 2. registry 额外注册一个内置入口工具 [`McpTools`]（名字 `mcp_tools`），
//!    模型用它 `list` / `search` 目录、`enable` 选定工具；
//! 3. 启用后的工具 schema 由 agent 在构建 provider `Request` 时追加进
//!    tools 列表（`turn.rs`），dispatch 查找时同样回落到本目录；
//! 4. 调用未启用的 MCP 工具 → 返回引导错误，提示先 `mcp_tools` enable。
//!
//! 启用状态是进程内运行时状态（`Mutex<HashSet>`），不持久化——新会话重新
//! search/enable，与目录本身不入会话历史的语义一致。
//!
//! 为什么不动态 `Registry::register`：agent 持有 `Arc<Registry>` 而
//! `register` 需要 `&mut self`，运行中无法注册；且 registry version 变化
//! 会触发 stale rejection 拒掉同轮调用。独立目录 + agent 侧追加是改动面
//! 最小且与现有缓存/版本语义兼容的做法。

use crate::error::{CoreError, Result};
use crate::provider::ToolSchema;
use crate::tool::Tool;
use async_trait::async_trait;
use once_cell::sync::Lazy;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// 内置 MCP 按需披露入口工具名。与用户 server 的 `mcp__<server>__<tool>`
/// 命名空间（双下划线分隔）不重叠。
pub const MCP_TOOLS_TOOL_NAME: &str = "mcp_tools";

/// `mcp_tools` search 结果的默认条目上限。
const DEFAULT_SEARCH_LIMIT: usize = 20;

/// 目录条目描述的截断长度（字符）。目录条目通常几十个，一行的描述
/// 上限直接决定 `list` 输出的规模。
const CATALOG_DESC_MAX_CHARS: usize = 100;

/// 目录中单个 MCP 工具的条目：名字、来源 server、一行描述，加上完整
/// adapter（schema 与 execute 都在它上面，启用即用）。
#[derive(Clone)]
pub struct McpToolEntry {
    /// 完整注册名：`mcp__<server>__<tool>`（adapter 自己的名字）。
    name: String,
    /// 原始（未归一化）server 名，用于目录分组展示与引导错误。
    server: String,
    /// 工具描述（MCP `tools/list` 的 description）。
    description: String,
    /// 完整工具 adapter——启用后直接进请求/执行路径。
    tool: Arc<dyn Tool>,
}

impl McpToolEntry {
    /// 从 (server, adapter) 构造目录条目。名字取 adapter 的 `name()`，
    /// 保证与全量注册路径下模型看到的名字逐字节一致。
    pub fn new(server: &str, tool: Arc<dyn Tool>) -> Self {
        Self {
            name: tool.name().to_string(),
            server: server.to_string(),
            description: tool.description().to_string(),
            tool,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn server(&self) -> &str {
        &self.server
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    /// 完整工具 adapter——二级编排面(codemode 桥)挂载用。
    pub fn tool(&self) -> &Arc<dyn Tool> {
        &self.tool
    }
}

/// 在披露目录中按名字查找的结果。
pub enum McpLookup {
    /// 已启用——附完整 adapter，可直接进执行路径。
    Enabled(Arc<dyn Tool>),
    /// 存在但未启用——调用方应返回引导错误而非 ToolNotFound。
    /// 附一行描述（供调用方扩展引导上下文）。
    Undisclosed(String),
}

/// `Arc<dyn Tool>` 不可 derive Debug；按查找目的打印（工具名/占位），
/// 供测试断言的 panic 信息使用。
impl std::fmt::Debug for McpLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpLookup::Enabled(tool) => write!(f, "Enabled({})", tool.name()),
            McpLookup::Undisclosed(desc) => write!(f, "Undisclosed({desc})"),
        }
    }
}

/// 一次 `enable` 调用的结果分类。
#[derive(Debug, Default)]
pub struct EnableOutcome {
    /// 本次新启用的工具名。
    pub enabled: Vec<String>,
    /// 之前已启用（幂等重入）的工具名。
    pub already_enabled: Vec<String>,
    /// 目录中不存在的名字（含拼写提示的原始输入）。
    pub not_found: Vec<String>,
}

/// MCP 工具披露目录 + 启用状态。CLI 装配层构造，`Arc` 共享给 agent
/// （请求装配 / dispatch 回落）与 `mcp_tools` 入口工具（search/enable）。
pub struct McpDisclosure {
    /// `RwLock` 以支持后台迟到挂载：MCP 启动连接带整体 deadline,到期
    /// 未连上的 server 在 auto/always 模式下转后台继续连,连上后把工具
    /// 条目 `attach` 进本目录（首个 turn 不被慢 server 阻塞）。
    entries: std::sync::RwLock<Vec<McpToolEntry>>,
    enabled: Mutex<HashSet<String>>,
}

impl McpDisclosure {
    /// 从目录条目构造。条目按名字去重（首个保留），与全量注册路径的
    /// `dedupe_tools` 语义对齐——装配层已 dedupe 过，这里是防御性兜底。
    pub fn new(entries: Vec<McpToolEntry>) -> Arc<Self> {
        let mut seen = HashSet::new();
        let entries = entries
            .into_iter()
            .filter(|e| seen.insert(e.name.clone()))
            .collect();
        Arc::new(Self {
            entries: std::sync::RwLock::new(entries),
            enabled: Mutex::new(HashSet::new()),
        })
    }

    /// 目录快照(条目克隆,轻量:字符串 + Arc)。二级编排面(codemode
    /// 的 include_mcp 桥)与非注册消费者读取用。
    pub fn catalog(&self) -> Vec<McpToolEntry> {
        match self.entries.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// 后台迟到挂载：把晚连上的 server 的工具条目追加进目录（按名字
    /// 去重,首个保留）。返回实际新增条数。挂载后模型经 `mcp_tools`
    /// list/search 即可发现并启用——启用集在下一轮请求生效。
    pub fn attach(&self, new_entries: Vec<McpToolEntry>) -> usize {
        let mut entries = match self.entries.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let before = entries.len();
        let mut seen: HashSet<String> = entries.iter().map(|e| e.name.clone()).collect();
        entries.extend(
            new_entries
                .into_iter()
                .filter(|e| seen.insert(e.name.clone())),
        );
        entries.len() - before
    }

    /// 目录条目数（全部工具，不论启用与否）。
    pub fn len(&self) -> usize {
        self.entries.read().map(|e| e.len()).unwrap_or(0)
    }

    /// 目录是否为空。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// 已启用工具数。
    pub fn enabled_count(&self) -> usize {
        self.enabled.lock().map(|s| s.len()).unwrap_or(0)
    }

    /// 按完整名查找：已启用返回 adapter，存在但未启用返回 `Undisclosed`
    /// （附一行描述供引导错误引用），不存在返回 `None`。
    pub fn lookup(&self, name: &str) -> Option<McpLookup> {
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entry = entries.iter().find(|e| e.name == name)?;
        let is_enabled = self
            .enabled
            .lock()
            .map(|s| s.contains(name))
            .unwrap_or(false);
        if is_enabled {
            Some(McpLookup::Enabled(Arc::clone(&entry.tool)))
        } else {
            Some(McpLookup::Undisclosed(entry.description.clone()))
        }
    }

    /// 已启用工具的 schemas，由 agent 构建 `Request` 时追加到 registry
    /// schemas 之后。每轮调用都会重建——启用集通常很小且变更低频，重建
    /// 成本远低于为缓存引入的版本同步复杂度。
    pub fn enabled_schemas(&self) -> Vec<ToolSchema> {
        let enabled = match self.enabled.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        entries
            .iter()
            .filter(|e| enabled.contains(&e.name))
            .map(|e| ToolSchema {
                name: e.name.clone(),
                description: e.description.clone(),
                parameters: e.tool.schema(),
            })
            .collect()
    }

    /// 启用一组工具（按完整名）。幂等：重复启用归入 `already_enabled`。
    pub fn enable(&self, names: &[String]) -> EnableOutcome {
        let mut out = EnableOutcome::default();
        let mut enabled = match self.enabled.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        for name in names {
            match entries.iter().find(|e| &e.name == name) {
                Some(_) => {
                    if enabled.insert(name.clone()) {
                        out.enabled.push(name.clone());
                    } else {
                        out.already_enabled.push(name.clone());
                    }
                }
                None => out.not_found.push(name.clone()),
            }
        }
        out
    }

    /// 大小写不敏感子串匹配：名字、server 名、描述三者任一命中即算。
    /// 返回 (条目克隆, 是否已启用)，供输出标注状态。克隆而非引用：目录
    /// 改 RwLock 后引用无法跨锁存活,且 list/search 是低频工具调用。
    fn search_entries(&self, query: &str, limit: usize) -> Vec<(McpToolEntry, bool)> {
        let q = query.to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let enabled = match self.enabled.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        entries
            .iter()
            .filter(|e| {
                e.name.to_ascii_lowercase().contains(&q)
                    || e.server.to_ascii_lowercase().contains(&q)
                    || e.description.to_ascii_lowercase().contains(&q)
            })
            .take(limit)
            .map(|e| (e.clone(), enabled.contains(&e.name)))
            .collect()
    }

    /// 全量目录（按 server 分组顺序保持插入序）。
    fn all_entries(&self) -> Vec<(McpToolEntry, bool)> {
        let enabled = match self.enabled.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        entries
            .iter()
            .map(|e| (e.clone(), enabled.contains(&e.name)))
            .collect()
    }

    /// 按完整名取条目克隆（enable 输出渲染用）。
    fn entry(&self, name: &str) -> Option<McpToolEntry> {
        let entries = match self.entries.read() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        entries.iter().find(|e| e.name == name).cloned()
    }
}

/// 一行目录条目：`name — description [status]`。空描述省略破折号段；
/// 描述截断到 [`CATALOG_DESC_MAX_CHARS`] 字符（目录是给"挑哪个"用的，
/// 完整描述/schema 由 enable 之后的请求注入——不截断的话单个冗长
/// server 的目录就能吃掉按需披露省下的全部 token）。
fn render_entry(name: &str, description: &str, enabled: bool) -> String {
    let status = if enabled { " [enabled]" } else { "" };
    let desc = description.trim();
    if desc.is_empty() {
        format!("- {name}{status}")
    } else {
        let truncated: String = desc.chars().take(CATALOG_DESC_MAX_CHARS).collect();
        let ellipsis = if desc.chars().count() > CATALOG_DESC_MAX_CHARS {
            "…"
        } else {
            ""
        };
        format!("- {name} — {truncated}{ellipsis}{status}")
    }
}

/// 紧凑参数概要：属性名列表 + required 标注。enable 返回时让模型无需等
/// 下一轮请求就能规划参数。
fn compact_parameters(schema: &Value) -> String {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return "no parameters".to_string();
    };
    if props.is_empty() {
        return "no parameters".to_string();
    }
    let required: HashSet<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<HashSet<_>>())
        .unwrap_or_default();
    let parts: Vec<String> = props
        .keys()
        .map(|k| {
            if required.contains(k.as_str()) {
                format!("{k} (required)")
            } else {
                k.clone()
            }
        })
        .collect();
    format!("parameters: {}", parts.join(", "))
}

/// 内置入口工具 `mcp_tools`：模型通过它检索 MCP 工具目录并按需启用。
/// 本身注册在 registry 里（不折叠），read-only 且并行安全——search/list
/// 纯读，enable 只改披露目录的启用集，无外部副作用。
pub struct McpTools {
    disclosure: Arc<McpDisclosure>,
}

impl McpTools {
    /// 构造并装箱为 `Arc<dyn Tool>`，注册进 registry 用。
    pub fn boxed(disclosure: Arc<McpDisclosure>) -> Arc<dyn Tool> {
        Arc::new(Self { disclosure })
    }

    fn action_list(&self) -> String {
        let entries = self.disclosure.all_entries();
        if entries.is_empty() {
            return "No MCP tools available.".to_string();
        }
        let mut out = String::from("MCP tool catalog (use mcp_tools enable to activate):\n");
        let mut current_server: Option<&str> = None;
        for (e, enabled) in &entries {
            if current_server != Some(e.server()) {
                current_server = Some(e.server());
                out.push_str(&format!("\n[{}]\n", e.server()));
            }
            out.push_str(&render_entry(e.name(), e.description(), *enabled));
            out.push('\n');
        }
        out
    }

    fn action_search(&self, query: &str, limit: usize) -> String {
        if query.trim().is_empty() {
            return "Error: 'search' requires a non-empty 'query'.".to_string();
        }
        let entries = self.disclosure.search_entries(query, limit);
        if entries.is_empty() {
            return format!(
                "No MCP tools matched '{query}'. Use {{\"action\":\"list\"}} to see the full catalog."
            );
        }
        let mut out = format!("MCP tools matching '{query}':\n");
        for (e, enabled) in &entries {
            out.push_str(&render_entry(e.name(), e.description(), *enabled));
            out.push('\n');
        }
        out.push_str("\nEnable with mcp_tools {\"action\":\"enable\",\"tools\":[...]}.");
        out
    }

    fn action_enable(&self, names: &[String]) -> String {
        let outcome = self.disclosure.enable(names);
        let mut out = String::new();
        if !outcome.enabled.is_empty() {
            out.push_str("Enabled (callable from the next round):\n");
            for name in &outcome.enabled {
                if let Some(entry) = self.disclosure.entry(name) {
                    out.push_str(&render_entry(entry.name(), entry.description(), true));
                    out.push_str(&format!(
                        "\n    {}\n",
                        compact_parameters(&entry.tool.schema())
                    ));
                }
            }
        }
        if !outcome.already_enabled.is_empty() {
            out.push_str(&format!(
                "Already enabled (no change): {}\n",
                outcome.already_enabled.join(", ")
            ));
        }
        if !outcome.not_found.is_empty() {
            out.push_str(&format!(
                "Not found in the catalog: {}\nUse {{\"action\":\"list\"}} to see valid names.\n",
                outcome.not_found.join(", ")
            ));
        }
        if out.is_empty() {
            out.push_str("No tool names provided. Pass {\"action\":\"enable\",\"tools\":[\"mcp__server__tool\", ...]}.");
        }
        out
    }
}

#[async_trait]
impl Tool for McpTools {
    fn name(&self) -> &str {
        MCP_TOOLS_TOOL_NAME
    }

    fn description(&self) -> &str {
        "Search and enable MCP server tools on demand. MCP tools are NOT loaded into your tool \
         list by default; discover them here and enable the ones you need before calling them. \
         Actions: \"list\" — full catalog grouped by server; \"search\" — substring match over \
         tool name/server/description (pass \"query\", optional \"limit\"); \"enable\" — pass full \
         tool names in \"tools\" (e.g. [\"mcp__github__create_issue\"]); enabled tools become \
         callable from the next round. Workflow: search with a task-oriented query, enable the \
         best match, then call it like any other tool."
    }

    fn schema(&self) -> Value {
        static SCHEMA: Lazy<Value> = Lazy::new(|| {
            serde_json::json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "search", "enable"],
                        "description": "\"list\" = full catalog, \"search\" = match by query, \"enable\" = activate named tools"
                    },
                    "query": {
                        "type": "string",
                        "description": "Search substring (required for action=search), matched against tool name, server name, and description"
                    },
                    "tools": {
                        "type": "array",
                        "items": {"type": "string"},
                        "description": "Full tool names to enable (required for action=enable), e.g. [\"mcp__github__create_issue\"]"
                    },
                    "limit": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "description": "Max search results (default 20)"
                    }
                },
                "required": ["action"]
            })
        });
        SCHEMA.clone()
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match action {
            "list" => Ok(self.action_list()),
            "search" => {
                let query = args.get("query").and_then(Value::as_str).unwrap_or("");
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map_or(DEFAULT_SEARCH_LIMIT, |n| n.clamp(1, 100) as usize);
                Ok(self.action_search(query, limit))
            }
            "enable" => {
                let names: Vec<String> = args
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(self.action_enable(&names))
            }
            other => Err(CoreError::ToolError(format!(
                "mcp_tools: unknown action '{other}' (expected list | search | enable)"
            ))),
        }
    }
}

/// 引导错误：模型调用了目录中存在但未启用的 MCP 工具时，dispatch 侧用
/// 本函数生成可执行的下一步指令（enable 后下一轮即可调用）。
pub fn undisclosed_tool_error(tool_name: &str) -> CoreError {
    CoreError::ToolError(format!(
        "Tool '{tool_name}' is an MCP tool that is not enabled (on-demand disclosure). \
         Call the 'mcp_tools' tool with {{\"action\":\"enable\",\"tools\":[\"{tool_name}\"]}} \
         first, then retry this call on the next round."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 最小工具桩：名字/描述可控，schema 带 properties，execute 回显参数。
    struct StubTool {
        name: String,
        description: String,
    }

    #[async_trait]
    impl Tool for StubTool {
        fn name(&self) -> &str {
            &self.name
        }
        fn description(&self) -> &str {
            &self.description
        }
        fn schema(&self) -> Value {
            json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "verbose": {"type": "boolean"}
                },
                "required": ["path"]
            })
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, args: Value) -> Result<String> {
            Ok(format!("stub {} ran with {args}", self.name))
        }
    }

    fn stub(server: &str, tool: &str, description: &str) -> McpToolEntry {
        McpToolEntry::new(
            server,
            Arc::new(StubTool {
                name: format!("mcp__{server}__{tool}"),
                description: description.to_string(),
            }),
        )
    }

    fn sample_disclosure() -> Arc<McpDisclosure> {
        McpDisclosure::new(vec![
            stub("github", "create_issue", "Create a repository issue"),
            stub("github", "list_prs", "List open pull requests"),
            stub(
                "filesystem",
                "read_file",
                "Read a file from the server root",
            ),
        ])
    }

    #[test]
    fn lookup_unknown_returns_none() {
        let d = sample_disclosure();
        assert!(d.lookup("mcp__github__nope").is_none());
        assert!(d.lookup("read_file").is_none());
    }

    #[test]
    fn lookup_undisclosed_then_enabled_after_enable() {
        let d = sample_disclosure();
        match d.lookup("mcp__github__create_issue") {
            Some(McpLookup::Undisclosed(desc)) => {
                assert_eq!(desc, "Create a repository issue")
            }
            other => panic!("expected Undisclosed, got {other:?}"),
        }

        let out = d.enable(&["mcp__github__create_issue".to_string()]);
        assert_eq!(out.enabled, ["mcp__github__create_issue"]);
        assert!(out.already_enabled.is_empty());
        assert!(out.not_found.is_empty());

        match d.lookup("mcp__github__create_issue") {
            Some(McpLookup::Enabled(tool)) => assert_eq!(tool.name(), "mcp__github__create_issue"),
            other => panic!("expected Enabled, got {other:?}"),
        }
    }

    #[test]
    fn enable_is_idempotent_and_reports_unknown() {
        let d = sample_disclosure();
        let name = "mcp__github__list_prs".to_string();
        let first = d.enable(std::slice::from_ref(&name));
        assert_eq!(first.enabled.len(), 1);
        let second = d.enable(&[name, "mcp__ghost__nope".to_string()]);
        assert!(second.enabled.is_empty());
        assert_eq!(second.already_enabled, ["mcp__github__list_prs"]);
        assert_eq!(second.not_found, ["mcp__ghost__nope"]);
    }

    #[test]
    fn enabled_schemas_carry_full_schema_and_not_others() {
        let d = sample_disclosure();
        d.enable(&["mcp__filesystem__read_file".to_string()]);
        let schemas = d.enabled_schemas();
        assert_eq!(schemas.len(), 1);
        assert_eq!(schemas[0].name, "mcp__filesystem__read_file");
        // 完整 JSON schema（不是目录概要）随启用进入请求。
        assert!(schemas[0]
            .parameters
            .get("properties")
            .and_then(|p| p.get("path"))
            .is_some());
    }

    /// 后台迟到挂载:attach 追加条目,list/lookup 立即可见;重名去重
    /// （首个保留）。慢 server 连上后其工具自然进入目录。
    #[test]
    fn attach_appends_late_entries_and_dedupes() {
        use super::*;
        use crate::tool::Tool;

        struct StubTool {
            full_name: String,
        }
        #[async_trait::async_trait]
        impl Tool for StubTool {
            fn name(&self) -> &str {
                &self.full_name
            }
            fn description(&self) -> &str {
                "stub"
            }
            fn schema(&self) -> serde_json::Value {
                serde_json::json!({})
            }
            fn read_only(&self) -> bool {
                true
            }
            async fn execute(&self, _args: serde_json::Value) -> crate::error::Result<String> {
                Ok(String::new())
            }
        }
        let stub = |n: &str| {
            Arc::new(StubTool {
                full_name: n.to_string(),
            }) as Arc<dyn Tool>
        };

        let disclosure = McpDisclosure::new(vec![McpToolEntry::new("fast", stub("mcp__fast__a"))]);
        assert_eq!(disclosure.len(), 1);

        let added = disclosure.attach(vec![
            McpToolEntry::new("slow", stub("mcp__slow__b")),
            McpToolEntry::new("fast2", stub("mcp__fast__a")), // 重名:已有,跳过
        ]);
        assert_eq!(added, 1, "duplicate name must not attach twice");
        assert_eq!(disclosure.len(), 2);
        assert!(matches!(
            disclosure.lookup("mcp__slow__b"),
            Some(McpLookup::Undisclosed(_))
        ));
    }

    #[test]
    fn duplicate_entries_are_deduped_first_wins() {
        let d = McpDisclosure::new(vec![
            stub("github", "create_issue", "first"),
            stub("github", "create_issue", "second"),
        ]);
        assert_eq!(d.len(), 1);
        match d.lookup("mcp__github__create_issue") {
            Some(McpLookup::Undisclosed(desc)) => assert_eq!(desc, "first"),
            other => panic!("expected Undisclosed, got {other:?}"),
        }
    }

    // ── mcp_tools 工具行为 ──

    fn mcp_tools() -> Arc<McpTools> {
        let disclosure = sample_disclosure();
        // McpTools::boxed 装箱为 Arc<dyn Tool>，测试要拿具体类型断言，
        // 这里直接构造（字段私有，同模块可见）。
        Arc::new(McpTools { disclosure })
    }

    #[tokio::test]
    async fn list_renders_grouped_catalog() {
        let tools = mcp_tools();
        let out = tools.execute(json!({"action": "list"})).await.unwrap();
        assert!(out.contains("[github]"), "got: {out}");
        assert!(out.contains("[filesystem]"), "got: {out}");
        assert!(out.contains("mcp__github__create_issue — Create a repository issue"));
        assert!(out.contains("mcp_tools enable"));
    }

    #[tokio::test]
    async fn search_matches_name_server_and_description() {
        let tools = mcp_tools();
        // 名字命中
        let by_name = tools
            .execute(json!({"action": "search", "query": "create_issue"}))
            .await
            .unwrap();
        assert!(
            by_name.contains("mcp__github__create_issue"),
            "got: {by_name}"
        );
        // 描述命中（大小写不敏感）
        let by_desc = tools
            .execute(json!({"action": "search", "query": "PULL REQUESTS"}))
            .await
            .unwrap();
        assert!(by_desc.contains("mcp__github__list_prs"), "got: {by_desc}");
        // server 命中
        let by_server = tools
            .execute(json!({"action": "search", "query": "filesystem"}))
            .await
            .unwrap();
        assert!(
            by_server.contains("mcp__filesystem__read_file"),
            "got: {by_server}"
        );
        // 无命中给 list 指引
        let none = tools
            .execute(json!({"action": "search", "query": "zzz-nothing"}))
            .await
            .unwrap();
        assert!(none.contains("No MCP tools matched"), "got: {none}");
    }

    #[tokio::test]
    async fn search_requires_query() {
        let tools = mcp_tools();
        let out = tools.execute(json!({"action": "search"})).await.unwrap();
        assert!(out.contains("requires a non-empty 'query'"), "got: {out}");
    }

    #[tokio::test]
    async fn enable_returns_compact_parameter_summary() {
        let tools = mcp_tools();
        let out = tools
            .execute(json!({"action": "enable", "tools": ["mcp__github__create_issue"]}))
            .await
            .unwrap();
        assert!(
            out.contains("Enabled (callable from the next round)"),
            "got: {out}"
        );
        assert!(out.contains("path (required)"), "got: {out}");
        assert!(out.contains("verbose"), "got: {out}");
        // 启用真实生效
        assert!(matches!(
            tools.disclosure.lookup("mcp__github__create_issue"),
            Some(McpLookup::Enabled(_))
        ));
    }

    #[tokio::test]
    async fn enable_without_tools_gives_usage() {
        let tools = mcp_tools();
        let out = tools.execute(json!({"action": "enable"})).await.unwrap();
        assert!(out.contains("No tool names provided"), "got: {out}");
    }

    #[tokio::test]
    async fn unknown_action_errors() {
        let tools = mcp_tools();
        let err = tools
            .execute(json!({"action": "destroy"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("unknown action"), "got: {err}");
    }

    #[test]
    fn catalog_truncates_long_descriptions() {
        let long_desc = "x".repeat(300);
        let line = render_entry("mcp__srv__tool", &long_desc, false);
        // 名字 + 归一空格 + 100 字符 + 省略号，绝无 300 字符原文。
        assert!(
            line.chars().count() < 130,
            "got {} chars",
            line.chars().count()
        );
        assert!(line.ends_with('…'), "must mark truncation, got: {line}");
        // 短描述不截断、不加省略号
        let short = render_entry("mcp__srv__tool", "short desc", false);
        assert!(short.contains("short desc") && !short.contains('…'));
    }

    #[test]
    fn tool_metadata_is_readonly_and_parallel_safe() {
        let tools = McpTools::boxed(sample_disclosure());
        assert_eq!(tools.name(), "mcp_tools");
        assert!(tools.read_only());
        assert!(tools.parallel_safe());
        assert!(tools.schema().get("properties").is_some());
    }

    #[test]
    fn guidance_error_names_tool_and_next_step() {
        let err = undisclosed_tool_error("mcp__github__create_issue");
        let msg = err.to_string();
        assert!(msg.contains("mcp__github__create_issue"), "got: {msg}");
        assert!(msg.contains("\"action\":\"enable\""), "got: {msg}");
    }
}
