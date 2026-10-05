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

/// 目录字符预算(约 3000 token,chars/4,对齐 pi codemode 的 inlineBudget):
/// 白名单大时目录截断并诚实标注 PARTIAL——未列出的工具仍可按精确名调用。
const CATALOG_BUDGET_CHARS: usize = 12_000;

struct BridgedTool {
    name: String,
    tool: Arc<dyn Tool>,
    read_only: bool,
}

struct Inner {
    tools: Vec<BridgedTool>,
    gate: RwLock<Option<Arc<dyn PermissionGate>>>,
    default_timeout_ms: u64,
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

    /// 桥接的工具数(装配日志用)。
    pub fn bridged_count(&self) -> usize {
        self.inner.tools.len()
    }

    /// 桥接的工具名(测试与诊断用)。
    pub fn bridged_names(&self) -> Vec<String> {
        self.inner.tools.iter().map(|t| t.name.clone()).collect()
    }
}

impl CodeModeTool {
    /// 从 registry 按白名单挑选工具构建。只接受 `read_only` 的工具——
    /// 切片 2 的安全边界:codemode 本体也因此标记为 read_only。找不到
    /// 或非只读的名字跳过并告警;全部落空返回 `None`(装配层不注册)。
    pub fn build(
        registry: &Registry,
        config: &CodemodeConfig,
    ) -> Option<(Arc<dyn Tool>, CodeModeHandle)> {
        let mut tools = Vec::new();
        for name in &config.tools {
            match registry.get(name) {
                Some(tool) if tool.read_only() => tools.push(BridgedTool {
                    name: name.clone(),
                    tool: Arc::clone(tool),
                    read_only: true,
                }),
                Some(_) => {
                    tracing::warn!(tool = %name, "codemode whitelist skipped non-read-only tool");
                }
                None => {
                    tracing::warn!(tool = %name, "codemode whitelist name not found in registry");
                }
            }
        }
        if tools.is_empty() {
            return None;
        }
        let inner = Arc::new(Inner {
            tools,
            gate: RwLock::new(None),
            default_timeout_ms: DEFAULT_TIMEOUT_MS,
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
        let Some(bridged) = inner.tools.iter().find(|t| t.name == name) else {
            // pi 同款错误恢复:不存在的工具名给出近名提示,让脚本一次改对
            // 而不是试错循环。
            let mut hint = String::new();
            let close = suggest_close(
                name,
                inner
                    .tools
                    .iter()
                    .map(|t| t.name.as_str())
                    .collect::<Vec<_>>()
                    .as_slice(),
            );
            if !close.is_empty() {
                hint = format!(" Closest: {}", close.join(", "));
            }
            return Err(format!(
                "codemode: tool '{name}' is not in the whitelist.{hint}"
            ));
        };
        let args: serde_json::Value = match serde_json::from_str(args_json) {
            Ok(v) => v,
            Err(e) => return Err(format!("codemode: invalid tool args JSON: {e}")),
        };
        // 先克隆 Arc 再 await——std RwLock 守卫不可跨 await。
        let gate = inner.gate.read().ok().and_then(|g| g.clone());
        if let Some(gate) = gate {
            if let Err(e) = gate.check(&bridged.name, bridged.read_only, &args).await {
                return Err(format!("permission denied: {e}"));
            }
        }
        bridged.tool.execute(args).await.map_err(|e| e.to_string())
    }
}

#[async_trait::async_trait]
impl Tool for CodeModeTool {
    fn name(&self) -> &str {
        "codemode"
    }

    fn description(&self) -> &'static str {
        "Run JavaScript that calls other tools to batch, chain, filter and aggregate their results in one round-trip. The input is raw JavaScript (not JSON, no code fence), run as an async function body in a sandboxed QuickJS VM: top-level await and return work. There is no file system, network, or timers — the only capabilities are the whitelisted tools.<name>(args) functions listed in the schema and console.log. Nested tool calls execute sequentially and each one is permission-checked. Prefer this over many separate tool calls when batching independent reads (Promise.allSettled pattern), filtering large outputs in code, or aggregating results."
    }

    fn read_only(&self) -> bool {
        // 切片 2:白名单只含只读工具,故本体只读(并行批处理也可放行)。
        true
    }

    fn schema(&self) -> serde_json::Value {
        // 桥接工具签名动态渲染进 schema 描述(pi 的 inline catalog 思路):
        // 名字 + 一行描述 + 参数 schema,模型据此写调用代码。目录受
        // CATALOG_BUDGET_CHARS 预算约束,超出截断并标注 PARTIAL N of M
        // (OpenCode 的诚实标注语义)——未列出的工具仍可按精确名调用。
        let mut catalog = String::from("Bridged tools (call as tools.<name>(argsObject)):\n");
        let mut listed = 0usize;
        for t in &self.inner.tools {
            let schema = t.tool.schema();
            let entry = format!(
                "- tools.{}(args) — {}\n  args schema: {}\n",
                t.name,
                t.tool.description(),
                serde_json::to_string(&schema).unwrap_or_default()
            );
            // 至少列一个(空目录对模型毫无指导意义),此后按预算截断。
            if listed > 0 && catalog.len() + entry.len() > CATALOG_BUDGET_CHARS {
                break;
            }
            catalog.push_str(&entry);
            listed += 1;
        }
        if listed < self.inner.tools.len() {
            catalog.push_str(&format!(
                "\n[PARTIAL catalog: {listed} of {} shown (budget {CATALOG_BUDGET_CHARS} chars). Unlisted tools are still callable by exact name.]",
                self.inner.tools.len()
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
        let inner = &self.inner;
        let relay = async {
            while let Some((name, args_json)) = req_rx.recv().await {
                let resp = Self::run_nested(inner, &name, &args_json).await;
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

    struct StubTool {
        name: String,
        payload: String,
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
            true
        }
        async fn execute(&self, _args: serde_json::Value) -> Result<String> {
            Ok(self.payload.clone())
        }
    }

    fn registry_with(names: &[&str]) -> Registry {
        let mut registry = Registry::new();
        for n in names {
            registry.register(Arc::new(StubTool {
                name: (*n).to_string(),
                payload: format!("payload-{n}"),
            }));
        }
        registry
    }

    fn test_config(names: &[&str]) -> CodemodeConfig {
        CodemodeConfig {
            enabled: true,
            tools: names.iter().map(|s| s.to_string()).collect(),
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
            enabled: true,
            tools: ["alpha", "beta", "gamma"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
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
}
