//! `codemode` 工具:模型写 JavaScript 编排其他工具(竞品收敛方向,
//! 对标 pi codemode / OpenCode v2 `execute`)。
//!
//! 设计要点(reports/codemode-research-2026-10-05.md 切片 1-2):
//! - QuickJS 沙箱(rquickjs):无宿主函数即无 I/O,唯一出口是白名单
//!   工具桥;内存 256MB / 栈 1MB / deadline(默认 60s)三重防护,
//!   死循环被 interrupt handler 打断;
//! - **每个嵌套调用逐个过 permission gate**(安全红线,OpenCode 同款),
//!   gate 由装配层经 [`CodeModeHandle::set_gate`] 注入;
//! - 切片 1 为串行桥(`Promise.all` 语义保持、顺序执行),并行化与
//!   命名空间分组/MCP deferred 属后续切片;
//! - 输出防护:单工具结果 1 MiB,最终输出 64 KiB 头尾截断;
//! - `[codemode].enabled = true` 显式开启(灰度 opt-in,默认关)。

mod engine;

use dtcloud_code_config::CodemodeConfig;
use dtcloud_code_core::agent::PermissionGate;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::{Registry, Tool};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

/// 最终输出上限(头 48 KiB + 尾 16 KiB):脚本返回值 + console 块。
const FINAL_HEAD_CHARS: usize = 48 * 1024;
const FINAL_TAIL_CHARS: usize = 16 * 1024;

/// 默认与最大执行时限。
const DEFAULT_TIMEOUT_MS: u64 = 60_000;
const MAX_TIMEOUT_MS: u64 = 600_000;

#[derive(Clone)]
struct BridgedTool {
    name: String,
    /// 来源 MCP server 名(builtin 工具为 None)——目录分组展示用。
    server: Option<String>,
    description: String,
    tool: Arc<dyn Tool>,
    read_only: bool,
}

struct Inner {
    /// RwLock 以支持 MCP 目录的迟到挂载(后台连上的 server 经
    /// `attach_mcp` 追加,与披露目录同一模式)。
    tools: RwLock<Vec<BridgedTool>>,
    gate: RwLock<Option<Arc<dyn PermissionGate>>>,
    /// Batch 7.1 切片 3a：宿主侧防线(file/network sandbox precheck +
    /// approval_lock 串行化槽)，由装配层与 set_gate 一同注入；缺省 None
    /// 时保持切片 1-2 行为(仅 gate)。
    nested_guard:
        RwLock<Option<std::sync::Arc<dyn dtcloud_code_core::nested_guard::NestedCallGuard>>>,
    default_timeout_ms: u64,
    /// 切片 3c：目录预算与 search 上限 config 化(默认 12000/20)。
    catalog_budget_chars: usize,
    search_limit: usize,
    /// 嵌套调用并发准入(Semaphore,默认 2,对标 Pi worker admission)与
    /// 单调用执行 deadline(毫秒,默认 30000;0 = 不限时)。
    nested_permits: Arc<tokio::sync::Semaphore>,
    nested_deadline_ms: u64,
    /// 最近成功调用的工具名(容量 16,尾插去重)——searchTools usage 提权。
    recent_success: Mutex<Vec<String>>,
}

/// `codemode` 工具本体。`Arc` 句柄供装配层注入 gate(工具注册进
/// registry 后宿主仍可经 [`CodeModeHandle`] 更新闸门)。
pub struct CodeModeTool {
    inner: Arc<Inner>,
}

/// 工具注册后的控制句柄(`Clone` 廉价)。宿主构建好 permission gate 后
/// 注入;TUI `/mode` 热切的闸门变更暂不回灌(已知限制,见 PR 说明)。
#[derive(Clone)]
pub struct CodeModeHandle {
    inner: Arc<Inner>,
}

impl CodeModeHandle {
    /// 注入/更新嵌套调用的权限闸。`None` = 不过闸(与 agent 无 gate 的
    /// 语义一致——serve yolo / 未配置 gate 的路径)。
    pub fn set_gate(&self, gate: Option<Arc<dyn PermissionGate>>) {
        if let Ok(mut slot) = self.inner.gate.write() {
            *slot = gate;
        }
    }

    /// 注入宿主侧防线(Batch 7.1 切片 3a)：file/network sandbox precheck +
    /// approval_lock 串行化槽。缺省 None 时保持切片 1-2 行为(仅 gate)。
    pub fn set_nested_guard(
        &self,
        guard: Option<std::sync::Arc<dyn dtcloud_code_core::nested_guard::NestedCallGuard>>,
    ) {
        if let Ok(mut slot) = self.inner.nested_guard.write() {
            *slot = guard;
        }
    }

    /// 桥接的工具数(装配日志用)。
    pub fn bridged_count(&self) -> usize {
        self.inner.tools.read().map(|t| t.len()).unwrap_or(0)
    }

    /// 桥接的工具名(测试与诊断用)。
    pub fn bridged_names(&self) -> Vec<String> {
        self.inner
            .tools
            .read()
            .map(|ts| ts.iter().map(|t| t.name.clone()).collect())
            .unwrap_or_default()
    }

    /// 挂载 MCP 披露目录条目(`[codemode].include_mcp`):按名去重追加,
    /// 返回实际新增数。工具的 read_only 取各自 adapter 声明——挂入非
    /// 只读工具后 codemode 本体 read_only() 联动翻 false(见 Tool impl)。
    pub fn attach_mcp(
        &self,
        entries: Vec<dtcloud_code_core::mcp_disclosure::McpToolEntry>,
    ) -> usize {
        let mut tools = match self.inner.tools.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let before = tools.len();
        let mut seen: std::collections::HashSet<String> =
            tools.iter().map(|t| t.name.clone()).collect();
        tools.extend(entries.into_iter().filter_map(|e| {
            if !seen.insert(e.name().to_string()) {
                return None;
            }
            Some(BridgedTool {
                name: e.name().to_string(),
                server: Some(e.server().to_string()),
                description: e.description().to_string(),
                tool: Arc::clone(e.tool()),
                read_only: e.tool().read_only(),
            })
        }));
        tools.len() - before
    }

    /// 工具检索(searchTools 的 Rust 侧):打分排序(精确同名 > 名字前缀 >
    /// 名字分段命中 > 描述词命中 > server 命中),最近成功调用 usage
    /// 提权;返回上限 config 化(默认 20)。目录被预算截断(PARTIAL)后,
    /// 这是模型发现未列出工具的兜底通道(pi 的 searchTools 等价物)。
    pub fn search(&self, query: &str) -> String {
        search_on(&self.inner, query)
    }

    /// 工具详情(describeTool 的 Rust 侧):按精确名返回完整 schema,
    /// 未命中返回 "null"。
    pub fn describe(&self, name: &str) -> String {
        describe_on(&self.inner, name)
    }
}

/// searchTools 打分:分段为名字按下划线/连字符拆分的词段。
/// 空 query 得基础分 1(全目录返回,usage 提权决定顺序)。
fn score_tool(t: &BridgedTool, q: &str, segments: &[String]) -> i32 {
    if q.is_empty() {
        return 1;
    }
    let name_lc = t.name.to_ascii_lowercase();
    if name_lc == q {
        return 100;
    }
    if name_lc.starts_with(q) {
        return 80;
    }
    if segments.iter().any(|s| s.starts_with(q)) {
        return 60;
    }
    if segments.iter().any(|s| s.contains(q)) {
        return 50;
    }
    if name_lc.contains(q) {
        return 40;
    }
    // 描述词命中(BM25-lite 简化:多词 query 按命中比例给分)。
    let desc_lc = t.description.to_ascii_lowercase();
    let words: Vec<&str> = q.split_whitespace().collect();
    let hits = words.iter().filter(|w| desc_lc.contains(**w)).count();
    if hits > 0 {
        return 20 + (10 * hits / words.len().max(1)) as i32;
    }
    if t.server
        .as_deref()
        .is_some_and(|s| s.to_ascii_lowercase().contains(q))
    {
        return 10;
    }
    0
}

/// searchTools 的实现主体(句柄方法与 execute 中继共用)。同分按桥接
/// 序稳定排序;结果带 score 便于模型/测试理解排序依据。
fn search_on(inner: &Inner, query: &str) -> String {
    let q = query.trim().to_ascii_lowercase();
    let tools = match inner.tools.read() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    let recent = match inner.recent_success.lock() {
        Ok(g) => g.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    };
    let mut scored: Vec<(i32, usize, &BridgedTool)> = tools
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let segments: Vec<String> = t
                .name
                .split(['_', '-'])
                .map(|s| s.to_ascii_lowercase())
                .collect();
            let mut s = score_tool(t, &q, &segments);
            if recent.iter().any(|n| n == &t.name) {
                s += 10;
            }
            (s > 0).then_some((s, i, t))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let limit = inner.search_limit.max(1);
    let results: Vec<serde_json::Value> = scored
        .into_iter()
        .take(limit)
        .map(|(s, _, t)| {
            serde_json::json!({
                "name": t.name,
                "description": t.description,
                "score": s,
            })
        })
        .collect();
    serde_json::to_string(&results).unwrap_or_else(|_| "[]".to_string())
}

/// describeTool 的实现主体:按精确名返回完整 schema(含原始工具的
/// 参数 schema 与来源 server);未命中返回 "null"。
fn describe_on(inner: &Inner, name: &str) -> String {
    let tools = match inner.tools.read() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    match tools.iter().find(|t| t.name == name) {
        Some(t) => serde_json::to_string(&serde_json::json!({
            "name": t.name,
            "description": t.description,
            "schema": t.tool.schema(),
            "server": t.server,
        }))
        .unwrap_or_else(|_| "null".to_string()),
        None => "null".to_string(),
    }
}

impl CodeModeTool {
    /// 从 registry 按白名单挑选工具构建。**白名单即授权**（RFC batch7
    /// 切片 3b）：显式配置写工具即允许其进入桥接表——脚本内每个嵌套
    /// 调用仍逐个过 permission gate（allow/ask/deny），本体 read_only()
    /// 按桥接表动态聚合（含写工具即翻 false，顶层调用先按写轴裁决）。
    /// 找不到的名字跳过并告警；全部落空返回 `None`(装配层不注册)。
    pub fn build(
        registry: &Registry,
        config: &CodemodeConfig,
    ) -> Option<(Arc<dyn Tool>, CodeModeHandle)> {
        let mut tools = Vec::new();
        for name in &config.tools {
            match registry.get(name) {
                Some(tool) => tools.push(BridgedTool {
                    name: name.clone(),
                    server: None,
                    description: tool.description().to_string(),
                    tool: Arc::clone(tool),
                    read_only: tool.read_only(),
                }),
                None => {
                    tracing::warn!(tool = %name, "codemode whitelist name not found in registry");
                }
            }
        }
        if tools.is_empty() {
            return None;
        }
        let inner = Arc::new(Inner {
            tools: RwLock::new(tools),
            gate: RwLock::new(None),
            nested_guard: RwLock::new(None),
            default_timeout_ms: DEFAULT_TIMEOUT_MS,
            catalog_budget_chars: config.catalog_budget_chars,
            search_limit: config.search_limit,
            nested_permits: Arc::new(tokio::sync::Semaphore::new(
                config.nested_concurrency.max(1),
            )),
            nested_deadline_ms: config.nested_deadline_ms,
            recent_success: Mutex::new(Vec::new()),
        });
        let handle = CodeModeHandle {
            inner: Arc::clone(&inner),
        };
        let tool: Arc<dyn Tool> = Arc::new(CodeModeTool { inner });
        Some((tool, handle))
    }

    /// 嵌套调用执行:权限过闸 → 真实工具 → 结果不落模型上下文(只有
    /// 脚本返回值进入),此处无 output pipeline,仅 1 MiB 上限。
    async fn run_nested(inner: &Inner, name: &str, args_json: &str) -> engine::ToolResponse {
        // 读锁限制在块内:提升出执行所需的所有权(守卫不跨 await,亦不
        /// 进 async fn 的状态机)。
        enum Lookup {
            Found(Arc<dyn Tool>, String, bool),
            Missing(Vec<String>),
        }
        let lookup = {
            let tools = match inner.tools.read() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            match tools.iter().find(|t| t.name == name) {
                Some(b) => Lookup::Found(Arc::clone(&b.tool), b.name.clone(), b.read_only),
                None => Lookup::Missing(tools.iter().map(|t| t.name.clone()).collect()),
            }
        };
        let (tool, tool_name, read_only) = match lookup {
            Lookup::Found(tool, tool_name, read_only) => (tool, tool_name, read_only),
            Lookup::Missing(names) => {
                // pi 同款错误恢复:不存在的工具名给出近名提示,一次改对。
                let mut hint = String::new();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let close = suggest_close(name, refs.as_slice());
                if !close.is_empty() {
                    hint = format!(" Closest: {}", close.join(", "));
                }
                return Err(format!(
                    "codemode: tool '{name}' is not in the whitelist.{hint}"
                ));
            }
        };
        let args: serde_json::Value = match serde_json::from_str(args_json) {
            Ok(v) => v,
            Err(e) => return Err(format!("codemode: invalid tool args JSON: {e}")),
        };
        let gate = inner.gate.read().ok().and_then(|g| g.clone());
        let nested_guard = inner.nested_guard.read().ok().and_then(|g| g.clone());
        // 切片 3c:并发准入。许可跨 precheck/gate/execute 全程持有——
        // 等待交互审批的调用也占坑,避免超卖执行面(Pi worker admission
        // 语义);上限 config 化,缺省 2。
        let _permit = Arc::clone(&inner.nested_permits)
            .acquire_owned()
            .await
            .map_err(|_| "codemode: nested call admission closed".to_string())?;
        // Batch 7.1 切片 3a:宿主侧防线(file/network sandbox)先于 gate;
        // 审批串行化槽在 gate.check 期间持有(交互审批不并发弹窗),与
        // dispatch 的 approval_lock 语义同源。guard 缺省=测试/无宿主装配,
        // 保持切片 1-2 行为(仅 gate)。
        if let Some(guard) = nested_guard {
            if let Err(e) = guard.precheck(&tool_name, read_only, &args).await {
                return Err(format!("sandbox denied: {e}"));
            }
            let _serial = guard.approval_guard().await;
            if let Some(gate) = gate {
                if let Err(e) = gate.check(&tool_name, read_only, &args).await {
                    return Err(format!("permission denied: {e}"));
                }
            }
        } else if let Some(gate) = gate {
            if let Err(e) = gate.check(&tool_name, read_only, &args).await {
                return Err(format!("permission denied: {e}"));
            }
        }
        // 切片 3c:单调用执行 deadline(config 化,缺省 30s;0 = 不限时)。
        // 只约束 execute——审批等待时长由用户控制,不计入。
        let outcome = if inner.nested_deadline_ms > 0 {
            match tokio::time::timeout(
                Duration::from_millis(inner.nested_deadline_ms),
                tool.execute(args),
            )
            .await
            {
                Ok(r) => r,
                Err(_) => {
                    return Err(format!(
                        "codemode: nested call '{tool_name}' exceeded deadline ({}ms)",
                        inner.nested_deadline_ms
                    ));
                }
            }
        } else {
            tool.execute(args).await
        };
        let out = outcome.map_err(|e| e.to_string())?;
        // usage 提权账本:成功调用尾插去重(容量 16)。
        if let Ok(mut recent) = inner.recent_success.lock() {
            recent.retain(|n| n != &tool_name);
            recent.push(tool_name.clone());
            let excess = recent.len().saturating_sub(16);
            recent.drain(0..excess);
        }
        Ok(out)
    }
}

#[async_trait::async_trait]
impl Tool for CodeModeTool {
    fn name(&self) -> &str {
        "codemode"
    }

    fn description(&self) -> &'static str {
        "Run JavaScript that calls other tools to batch, chain, filter and aggregate their results in one round-trip. The input is raw JavaScript (not JSON, no code fence), run as an async function body in a sandboxed QuickJS VM: top-level await and return work. There is no file system, network, or timers — the only capabilities are the whitelisted tools.<name>(args) functions listed in the schema and console.log. Nested tool calls execute sequentially and each one is permission-checked. Call searchTools(query) to discover tools by name/description when the catalog below is truncated. Prefer this over many separate tool calls when batching independent reads (Promise.allSettled pattern), filtering large outputs in code, or aggregating results."
    }

    fn read_only(&self) -> bool {
        // 动态聚合:白名单即授权(切片 3b),builtin 桥接表按各工具自身
        // read_only 声明聚合;include_mcp 挂入的 MCP 工具按各自 adapter
        // 声明——出现非只读条目时本体联动翻 false(并行批处理与权限默认
        // 值随之收紧,嵌套调用仍逐个过闸)。
        match self.inner.tools.read() {
            Ok(tools) => tools.iter().all(|t| t.read_only),
            Err(poisoned) => poisoned.into_inner().iter().all(|t| t.read_only),
        }
    }

    fn schema(&self) -> serde_json::Value {
        // 桥接工具签名动态渲染进 schema 描述(pi 的 inline catalog 思路):
        // 名字 + 一行描述 + 参数 schema,模型据此写调用代码。目录受
        // catalog_budget_chars(config 化,默认 12000)约束,超出截断并标注
        // PARTIAL N of M(OpenCode 的诚实标注语义)——未列出的工具仍可按
        // 精确名调用/经 searchTools 发现。
        let snapshot = match self.inner.tools.read() {
            Ok(g) => g.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let mut catalog = String::from("Bridged tools (call as tools.<name>(argsObject)):\n");
        let mut listed = 0usize;
        let mut mcp_section_open = false;
        for t in &snapshot {
            let schema = t.tool.schema();
            let entry = format!(
                "- tools.{}(args) — {}\n  args schema: {}\n",
                t.name,
                t.tool.description(),
                serde_json::to_string(&schema).unwrap_or_default()
            );
            // MCP 条目前加分组头(builtin 与 MCP 的来源区分)。
            if t.server.is_some() && !mcp_section_open {
                catalog.push_str("\nMCP tools (same call form):\n");
                mcp_section_open = true;
            }
            // 至少列一个(空目录对模型毫无指导意义),此后按预算截断。
            if listed > 0 && catalog.len() + entry.len() > self.inner.catalog_budget_chars {
                break;
            }
            catalog.push_str(&entry);
            listed += 1;
        }
        if listed < snapshot.len() {
            catalog.push_str(&format!(
                "\n[PARTIAL catalog: {listed} of {} shown (budget {} chars). Unlisted tools are still callable by exact name.]",
                snapshot.len(),
                self.inner.catalog_budget_chars
            ));
        }
        serde_json::json!({
            "type": "object",
            "description": catalog,
            "properties": {
                "code": {
                    "type": "string",
                    "description": "JavaScript to run (async function body; top-level await/return supported)"
                },
                "timeout_ms": {
                    "type": "integer",
                    "description": "Optional execution deadline in milliseconds (default 60000, max 600000)"
                }
            },
            "required": ["code"]
        })
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let Some(code) = args.get("code").and_then(|v| v.as_str()) else {
            return Err(CoreError::ToolError(
                "codemode: 'code' field (string) is required".to_string(),
            ));
        };
        let timeout_ms = args
            .get("timeout_ms")
            .and_then(|v| v.as_u64())
            .unwrap_or(self.inner.default_timeout_ms)
            .clamp(100, MAX_TIMEOUT_MS);

        // 通道:req(JS→host,tokio unbounded)+ rsp(host→JS,std 阻塞)。
        let (req_tx, mut req_rx) = tokio::sync::mpsc::unbounded_channel::<engine::ToolRequest>();
        let (rsp_tx, rsp_rx) = std::sync::mpsc::channel::<engine::ToolResponse>();
        let console = Arc::new(Mutex::new(String::new()));
        let console_after = Arc::clone(&console);

        let inner_handle = Arc::clone(&self.inner);
        let script = code.to_string();
        let mut js_handle = tokio::task::spawn_blocking(move || {
            engine::run_js(
                script,
                Duration::from_millis(timeout_ms),
                req_tx,
                rsp_rx,
                console,
            )
        });

        // 中继循环:JS 请求 → 过闸执行 → 回包。JS 线程退出(req 发送端
        // 随之 drop)后 recv 返回 None,转入 join 收尸。
        let inner = &inner_handle;
        let relay = async {
            while let Some(request) = req_rx.recv().await {
                let resp = match request {
                    engine::ToolRequest::Call { name, args_json } => {
                        Self::run_nested(inner, &name, &args_json).await
                    }
                    engine::ToolRequest::Search { query } => Ok(search_on(&inner_handle, &query)),
                    engine::ToolRequest::Describe { name } => Ok(describe_on(&inner_handle, &name)),
                };
                if rsp_tx.send(resp).is_err() {
                    tracing::warn!("codemode: JS side exited before response delivered");
                }
            }
        };

        let result: std::result::Result<String, String> = tokio::select! {
            joined = &mut js_handle => joined.unwrap_or_else(|e| Err(format!("engine join failed: {e}"))),
            () = relay => js_handle
                .await
                .unwrap_or_else(|e| Err(format!("engine join failed: {e}"))),
        };

        let js_output = result.map_err(|e| CoreError::ToolError(format!("codemode: {e}")))?;
        let console_text = console_after.lock().map(|c| c.clone()).unwrap_or_default();
        let mut out = js_output;
        if !console_text.is_empty() {
            out.push_str("\n\n[console]\n");
            out.push_str(&console_text);
        }
        Ok(engine::cap_chars(&out, FINAL_HEAD_CHARS, FINAL_TAIL_CHARS))
    }
}

/// 近名提示打分:公共前缀为主、字符重叠与包含关系为辅,取前 3。
/// 简单启发式够用——目的是把 read_files 笔误纠正到 read_file,不是
/// 完整模糊匹配。
fn suggest_close(name: &str, candidates: &[&str]) -> Vec<String> {
    let target = name.to_ascii_lowercase();
    let mut scored: Vec<(usize, &str)> = candidates
        .iter()
        .map(|c| {
            let lc = c.to_ascii_lowercase();
            let prefix = lc
                .chars()
                .zip(target.chars())
                .take_while(|(a, b)| a == b)
                .count();
            let overlap = target.chars().filter(|ch| lc.contains(*ch)).count();
            let contains = lc.contains(&target) || target.contains(&lc);
            (prefix * 4 + overlap + usize::from(contains) * 8, *c)
        })
        .filter(|(score, _)| *score >= 6)
        .collect();
    scored.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    scored
        .into_iter()
        .take(3)
        .map(|(_, c)| c.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::nested_guard::{NestedApprovalGuard, NestedCallGuard};

    struct StubTool {
        name: String,
        payload: String,
        read_only: bool,
    }

    #[async_trait::async_trait]
    impl Tool for StubTool {
        fn name(&self) -> &str {
            &self.name
        }
        fn description(&self) -> &str {
            "stub"
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        fn read_only(&self) -> bool {
            self.read_only
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            Ok(self.payload.clone())
        }
    }

    fn registry_with(names: &[&str]) -> Registry {
        registry_with_flags(
            names
                .iter()
                .map(|n| (*n, true))
                .collect::<Vec<_>>()
                .as_slice(),
        )
    }

    /// (名字, read_only) 二元组版：写工具准入测试用。
    fn registry_with_flags(entries: &[(&str, bool)]) -> Registry {
        let mut registry = Registry::new();
        for (n, ro) in entries {
            registry.register(Arc::new(StubTool {
                name: (*n).to_string(),
                payload: format!("payload-{n}"),
                read_only: *ro,
            }));
        }
        registry
    }

    fn test_config(names: &[&str]) -> CodemodeConfig {
        CodemodeConfig {
            enabled: true,
            include_mcp: false,
            tools: names.iter().map(|s| s.to_string()).collect(),
            ..CodemodeConfig::default()
        }
    }

    #[tokio::test]
    async fn build_filters_to_read_only_whitelist() {
        let registry = registry_with(&["read_file", "ls", "not_a_tool"]);
        let (tool, handle) =
            CodeModeTool::build(&registry, &test_config(&["read_file", "ls", "missing"]))
                .expect("should bridge existing tools");
        assert_eq!(handle.bridged_names(), vec!["read_file", "ls"]);
        assert_eq!(tool.name(), "codemode");
        assert!(tool.read_only());
        // catalog 渲染进 schema
        let schema = tool.schema();
        let desc = schema["description"].as_str().unwrap();
        assert!(desc.contains("tools.read_file(args)"), "catalog: {desc}");
    }

    #[tokio::test]
    async fn execute_runs_script_with_bridged_tools() {
        let registry = registry_with(&["read_file"]);
        let (tool, _handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let out = tool
            .execute(serde_json::json!({
                "code": "const a = tools.read_file({path: 'x'}); return 'got:' + a;",
            }))
            .await
            .unwrap();
        assert_eq!(out, "got:payload-read_file");
    }

    #[tokio::test]
    async fn missing_code_arg_rejected() {
        let registry = registry_with(&["read_file"]);
        let (tool, _) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let err = tool.execute(serde_json::json!({})).await.unwrap_err();
        assert!(err.to_string().contains("'code' field"));
    }

    /// gate 拒绝时嵌套调用必须失败——每个嵌套调用逐个过闸是安全红线。
    struct DenyAllGate;

    #[async_trait::async_trait]
    impl PermissionGate for DenyAllGate {
        async fn check(
            &self,
            _tool_name: &str,
            _read_only: bool,
            _args: &serde_json::Value,
        ) -> std::result::Result<(), String> {
            Err("denied by test gate".to_string())
        }
    }

    #[tokio::test]
    async fn nested_calls_pass_through_gate() {
        let registry = registry_with(&["read_file"]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        handle.set_gate(Some(Arc::new(DenyAllGate)));

        // 脚本捕获错误并返回,证明 gate 拒绝以 JS 异常形式到达脚本。
        let out = tool
            .execute(serde_json::json!({
                "code": "try { tools.read_file({}); } catch (e) { return 'blocked:' + e.message; } return 'not blocked';"
            }))
            .await
            .unwrap();
        assert_eq!(out, "blocked:permission denied: denied by test gate");
    }

    #[tokio::test]
    async fn timeout_interrupts_runaway_script() {
        let registry = registry_with(&["read_file"]);
        let (tool, _) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let err = tool
            .execute(serde_json::json!({
                "code": "while (true) {}",
                "timeout_ms": 200,
            }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("codemode"), "{err}");
    }

    #[tokio::test]
    async fn final_output_capped_head_and_tail() {
        let registry = registry_with(&["read_file"]);
        let (tool, _) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        // 返回大字符串(> 64 KiB),最终输出必须截断。
        let out = tool
            .execute(serde_json::json!({
                "code": "let s = 'x'.repeat(200 * 1024); return s;",
            }))
            .await
            .unwrap();
        assert!(
            out.len() < 100 * 1024,
            "output must be capped, got {}",
            out.len()
        );
        assert!(out.contains("truncated"));
    }

    /// MCP 挂载:按名去重、read_only 联动翻转、目录出现 MCP 分组头、
    /// searchTools 可发现挂载工具。
    #[tokio::test]
    async fn attach_mcp_bridges_and_flips_read_only() {
        use dtcloud_code_core::mcp_disclosure::McpToolEntry;

        struct McpStub {
            full_name: &'static str,
            ro: bool,
        }
        #[async_trait::async_trait]
        impl Tool for McpStub {
            fn name(&self) -> &str {
                self.full_name
            }
            fn description(&self) -> &str {
                "an mcp tool"
            }
            fn schema(&self) -> serde_json::Value {
                serde_json::json!({"type": "object"})
            }
            fn read_only(&self) -> bool {
                self.ro
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<String> {
                Ok("mcp-ok".to_string())
            }
        }

        let registry = registry_with(&["read_file"]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        assert!(tool.read_only(), "builtin-only whitelist stays read-only");

        let entries = vec![
            McpToolEntry::new(
                "server-a",
                Arc::new(McpStub {
                    full_name: "mcp__a__get",
                    ro: true,
                }),
            ),
            McpToolEntry::new(
                "server-b",
                Arc::new(McpStub {
                    full_name: "mcp__b__post",
                    ro: false,
                }),
            ),
            // 与 builtin 重名(不可能同名,但防御性去重路径):换 server 同名工具
            McpToolEntry::new(
                "server-c",
                Arc::new(McpStub {
                    full_name: "mcp__a__get",
                    ro: true,
                }),
            ),
        ];
        let added = handle.attach_mcp(entries);
        assert_eq!(added, 2, "duplicate name deduped");
        assert!(
            !tool.read_only(),
            "non-read-only MCP entry flips the aggregate"
        );

        // 目录:MCP 分组头 + 条目;searchTools 按 server 名/描述发现。
        let schema = tool.schema();
        let desc = schema["description"].as_str().unwrap();
        assert!(
            desc.contains("MCP tools (same call form)"),
            "group header: {desc}"
        );
        assert!(desc.contains("tools.mcp__a__get(args)"));
        let hits = serde_json::from_str::<serde_json::Value>(&handle.search("server-b")).unwrap();
        assert_eq!(
            hits[0]["name"].as_str().unwrap(),
            "mcp__b__post",
            "search by server name: {hits}"
        );

        // 脚本内直呼挂载的 MCP 工具(read-only 那个,不涉 gate 拒绝)。
        let out = tool
            .execute(serde_json::json!({
                "code": "return tools.mcp__a__get({});"
            }))
            .await
            .unwrap();
        assert_eq!(out, "mcp-ok");
    }

    /// searchTools 端到端(经引擎往返):目录截断后模型仍能发现工具。
    #[tokio::test]
    async fn search_tools_reaches_engine() {
        let registry = registry_with(&["read_file"]);
        let (tool, _handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let out = tool
            .execute(serde_json::json!({
                "code": "const r = searchTools(\"read\"); return r.length + \":\" + r[0].name;"
            }))
            .await
            .unwrap();
        assert_eq!(out, "1:read_file", "searchTools result: {out}");
    }

    #[tokio::test]
    async fn unknown_tool_error_suggests_close_matches() {
        let registry = registry_with(&["read_file", "ls", "glob", "grep"]);
        let (tool, handle) = CodeModeTool::build(
            &registry,
            &test_config(&["read_file", "ls", "glob", "grep"]),
        )
        .unwrap();
        handle.set_gate(None);
        let out = tool
            .execute(serde_json::json!({
                "code": "try { tools.read_files({}); } catch (e) { return e.message; }"
            }))
            .await
            .unwrap();
        assert!(
            out.contains("read_files") && out.contains("read_file"),
            "error should name the typo and the closest match: {out}"
        );
    }

    struct FatDescTool {
        name: String,
    }

    #[async_trait::async_trait]
    impl Tool for FatDescTool {
        fn name(&self) -> &str {
            &self.name
        }
        fn description(&self) -> &str {
            "x".repeat(8000).leak()
        }
        fn schema(&self) -> serde_json::Value {
            serde_json::json!({"type": "object"})
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            Ok(String::new())
        }
    }

    #[test]
    fn catalog_truncates_with_partial_marker() {
        // 3 个超长描述工具:第 2 个起必然超预算 → 目录只列 1 个并标注
        // PARTIAL 1 of 3。
        let mut registry = Registry::new();
        for n in ["alpha", "beta", "gamma"] {
            registry.register(Arc::new(FatDescTool {
                name: n.to_string(),
            }));
        }
        let config = CodemodeConfig {
            include_mcp: false,
            enabled: true,
            tools: ["alpha", "beta", "gamma"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            ..CodemodeConfig::default()
        };
        let (tool, _handle) = CodeModeTool::build(&registry, &config).unwrap();
        let schema = tool.schema();
        let desc = schema["description"].as_str().unwrap();
        assert!(
            desc.contains("tools.alpha(args)"),
            "first tool listed: {desc}"
        );
        assert!(!desc.contains("tools.beta("), "over-budget tool omitted");
        assert!(
            desc.contains("PARTIAL catalog: 1 of 3 shown"),
            "honesty marker: {desc}"
        );
    }

    #[tokio::test]
    async fn console_log_appended_to_output() {
        let registry = registry_with(&["read_file"]);
        let (tool, _) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let out = tool
            .execute(serde_json::json!({
                "code": "console.log('debug line'); return 'done';",
            }))
            .await
            .unwrap();
        assert!(out.contains("done"));
        assert!(out.contains("[console]"));
        assert!(out.contains("debug line"));
    }

    /// Batch 7.1 slice 3a：宿主防线 precheck 拒绝 → 嵌套调用以 JS 异常
    /// 形式拿到 `sandbox denied: ...`。
    struct DenyPrecheckGuard;

    #[async_trait::async_trait]
    impl NestedCallGuard for DenyPrecheckGuard {
        async fn precheck(
            &self,
            _tool_name: &str,
            _read_only: bool,
            _args: &serde_json::Value,
        ) -> std::result::Result<(), String> {
            Err("forbidden by test guard".to_string())
        }

        async fn approval_guard(&self) -> Box<dyn NestedApprovalGuard> {
            Box::new(NoopApprovalGuard)
        }
    }

    struct NoopApprovalGuard;

    impl NestedApprovalGuard for NoopApprovalGuard {}

    #[tokio::test]
    async fn nested_precheck_deny_blocks_call() {
        let registry = registry_with(&["read_file"]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        handle.set_nested_guard(Some(std::sync::Arc::new(DenyPrecheckGuard)));

        let out = tool
            .execute(serde_json::json!({
                "code": "try { tools.read_file({}); } catch (e) { return 'blocked:' + e.message; } return 'not blocked';"
            }))
            .await
            .unwrap();
        assert_eq!(out, "blocked:sandbox denied: forbidden by test guard");
    }

    /// precheck 放行 → 调用照常执行，且 approval_guard 被取用（串行化槽
    /// 接线证明）。
    #[tokio::test]
    async fn nested_precheck_allow_takes_approval_slot() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct AllowGuard {
            approval_taken: Arc<AtomicBool>,
        }
        #[async_trait::async_trait]
        impl NestedCallGuard for AllowGuard {
            async fn precheck(
                &self,
                _tool_name: &str,
                _read_only: bool,
                _args: &serde_json::Value,
            ) -> std::result::Result<(), String> {
                Ok(())
            }
            async fn approval_guard(&self) -> Box<dyn NestedApprovalGuard> {
                self.approval_taken.store(true, Ordering::SeqCst);
                Box::new(NoopApprovalGuard)
            }
        }

        let registry = registry_with(&["read_file"]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let taken = Arc::new(AtomicBool::new(false));
        handle.set_nested_guard(Some(std::sync::Arc::new(AllowGuard {
            approval_taken: Arc::clone(&taken),
        })));

        let out = tool
            .execute(serde_json::json!({
                "code": "return await tools.read_file({path: 'Cargo.toml'});"
            }))
            .await
            .unwrap();
        assert!(
            out.contains("payload-read_file"),
            "tool result reaches script: {out}"
        );
        assert!(
            taken.load(Ordering::SeqCst),
            "approval serialization slot must be taken"
        );
    }

    /// Batch 7.1 切片 3b：白名单即授权——写工具显式配置即入桥接表，
    /// 本体 read_only 动态聚合翻 false。
    #[tokio::test]
    async fn build_accepts_write_tool_when_whitelisted() {
        let registry = registry_with_flags(&[("read_file", true), ("write_file", false)]);
        let (tool, handle) =
            CodeModeTool::build(&registry, &test_config(&["read_file", "write_file"]))
                .expect("write tool must be accepted when explicitly whitelisted");
        assert_eq!(handle.bridged_names(), vec!["read_file", "write_file"]);
        assert!(
            !tool.read_only(),
            "write tool in bridge flips aggregate read_only"
        );
    }

    /// 写工具嵌套调用逐个过 gate：deny 拒绝以 JS 异常到达脚本。
    #[tokio::test]
    async fn write_tool_nested_call_respects_gate_deny() {
        let registry = registry_with_flags(&[("write_file", false)]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["write_file"])).unwrap();
        handle.set_gate(Some(Arc::new(DenyAllGate)));

        let out = tool
            .execute(serde_json::json!({
                "code": "try { tools.write_file({path: 'x', content: 'y'}); } catch (e) { return 'blocked:' + e.message; } return 'not blocked';"
            }))
            .await
            .unwrap();
        assert_eq!(out, "blocked:permission denied: denied by test gate");
    }

    /// 写工具嵌套调用在 allow 语义下照常执行（安全面仍由逐调用 gate 与
    /// 3a 宿主防线兜底）。
    #[tokio::test]
    async fn write_tool_nested_call_executes_when_allowed() {
        let registry = registry_with_flags(&[("write_file", false)]);
        let (tool, _handle) =
            CodeModeTool::build(&registry, &test_config(&["write_file"])).unwrap();

        let out = tool
            .execute(serde_json::json!({
                "code": "return await tools.write_file({path: 'x', content: 'y'});"
            }))
            .await
            .unwrap();
        assert!(
            out.contains("payload-write_file"),
            "write result reaches script: {out}"
        );
    }

    /// 切片 3c：describeTool 按精确名返回完整 schema；未命中 null。
    #[tokio::test]
    async fn describe_tool_returns_schema_or_null() {
        let registry = registry_with(&["read_file"]);
        let (tool, handle) = CodeModeTool::build(&registry, &test_config(&["read_file"])).unwrap();
        let hit = handle.describe("read_file");
        let parsed: serde_json::Value = serde_json::from_str(&hit).unwrap();
        assert_eq!(parsed["name"], "read_file");
        assert!(parsed["schema"].is_object(), "full schema present: {hit}");
        assert_eq!(handle.describe("nope"), "null");
        let _ = &tool;
    }

    /// 切片 3c：单嵌套调用 deadline——超时以 JS 异常送达脚本。
    #[tokio::test]
    async fn nested_call_deadline_trips() {
        struct SlowTool;
        #[async_trait::async_trait]
        impl Tool for SlowTool {
            fn name(&self) -> &str {
                "slow"
            }
            fn description(&self) -> &str {
                "sleeps"
            }
            fn schema(&self) -> serde_json::Value {
                serde_json::json!({"type": "object"})
            }
            fn read_only(&self) -> bool {
                true
            }
            async fn execute(&self, _args: serde_json::Value) -> Result<String> {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                Ok("done".to_string())
            }
        }
        let mut registry = Registry::new();
        registry.register(Arc::new(SlowTool));
        let mut cfg = test_config(&["slow"]);
        cfg.nested_deadline_ms = 50;
        let (tool, _handle) = CodeModeTool::build(&registry, &cfg).unwrap();

        let err = tool
            .execute(serde_json::json!({
                "code": "try { await tools.slow({}); } catch (e) { return 'timeout:' + e.message; } return 'no timeout';"
            }))
            .await
            .unwrap();
        assert!(
            err.contains("timeout:") && err.contains("exceeded deadline"),
            "deadline error reaches script: {err}"
        );
    }

    /// 切片 3c：usage 提权——成功调用过的工具在同分候选中排前。
    #[tokio::test]
    async fn search_usage_boost_ranks_recent_success_first() {
        // fs_a / fs_b 同前缀同名段同描述形态：query "fs" 同分 80，
        // 桥接序 fs_a 在前。成功调用 fs_b 后 usage 提权应反超。
        let registry = registry_with(&["fs_a", "fs_b"]);
        let (tool, handle) =
            CodeModeTool::build(&registry, &test_config(&["fs_a", "fs_b"])).unwrap();
        let before = handle.search("fs");
        assert!(before.contains("fs_a") && before.contains("fs_b"));
        assert!(
            before.find("fs_a").unwrap() < before.find("fs_b").unwrap(),
            "bridge order wins before usage: {before}"
        );
        // 成功调用 fs_b → recent_success 提权。
        tool.execute(serde_json::json!({
            "code": "await tools.fs_b({}); return 'ok';"
        }))
        .await
        .unwrap();
        let after = handle.search("fs");
        assert!(
            after.find("fs_b").unwrap() < after.find("fs_a").unwrap(),
            "usage boost flips order: {after}"
        );
    }
}
