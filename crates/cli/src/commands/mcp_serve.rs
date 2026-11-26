//! `dtcode mcp serve`：MCP stdio server 出口（batch11 RFC S1+S2）。
//!
//! 读 stdin 逐行 JSON-RPC 2.0（`initialize` / `notifications/initialized` /
//! `ping` / `tools/list` / `tools/call`），`tools/list` 与 `tools/call` 的暴露
//! 面一致：默认只有只读工具（`Tool::read_only()`）；写工具需
//! `[mcp].server_allow_write = true` 显式开启（stdio 无交互确认通道，
//! automation 的 restricted posture 同源）。
//!
//! 纪律（RFC §3）：
//! - **最小装配**：只建 registry，不连 MCP 客户端、不建 provider——宿主拉起
//!   是冷启动，装配越少越好；
//! - stdout 是协议通道，日志一律走 stderr（MCP 约定，宿主按行解析 stdout）；
//! - 不依赖 daemon、不隐式拉起（D6-1 红线同款）；
//! - 单次 `tools/call` 50s 硬超时；结果超 12KB 落盘临时文件并回路径 + 预览
//!   （不挤爆宿主上下文，照 omp 的内联预算范式）。

use dtcloud_code_core::tool::{Registry, Tool};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// `initialize` 响应的 serverInfo.name。
const SERVER_NAME: &str = "dtcode";
/// 支持的协议版本（新→旧）；RFC §7 待证项：以 MCP 规范原文为准，必要时
/// 全降级到 2024-11-05（宿主兼容面最广）。
const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const FALLBACK_VERSION: &str = "2024-11-05";
/// 单次 tools/call 的硬超时（RFC §3.1，照 omp 的 50s）。
const CALL_TIMEOUT: Duration = Duration::from_secs(50);
/// 内联预算：超过则落盘（RFC §3.1，照 omp 的 12_000 字节）。
const INLINE_BYTES: usize = 12_000;
/// 落盘结果的预览行数。
const PREVIEW_LINES: usize = 60;

/// server 级工作流约束（照 omp 的 instructions 做法，宿主会注入系统提示）。
const INSTRUCTIONS: &str = "dtcode 提供只读的代码检索、AST 查询与仓库结构工具。\
工作流约束：本 server 默认不暴露写工具；所有 path 参数必须落在项目根目录内；\
大结果会落盘并返回文件路径，请读取该文件而不是假定结果为空。";

/// registry 最小装配：内置工具 + 代码图工具，不接 MCP 客户端/provider。
fn build_registry() -> Registry {
    let mut registry = Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins_scoped(None, false, None, false) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    registry
}

fn ok_response(id: Option<Value>, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id.unwrap_or(Value::Null), "result": result })
}

fn error_response(id: Option<Value>, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id.unwrap_or(Value::Null),
        "error": { "code": code, "message": message.into() }
    })
}

/// 工具执行失败/被拒：MCP 语义用 result.isError（不是 JSON-RPC error）。
fn tool_error(id: Option<Value>, message: impl Into<String>) -> Value {
    ok_response(
        id,
        json!({
            "content": [{ "type": "text", "text": message.into() }],
            "isError": true,
        }),
    )
}

/// 版本协商：客户端版本在支持列表内回显，否则回落最兼容版本。
fn negotiate_version(client: Option<&str>) -> &'static str {
    let Some(v) = client else {
        return FALLBACK_VERSION;
    };
    SUPPORTED_VERSIONS
        .iter()
        .copied()
        .find(|s| *s == v)
        .unwrap_or(FALLBACK_VERSION)
}

/// 工具输出 → MCP content。超内联预算时落盘并回路径 + 预览（写盘走
/// spawn_blocking：输出可能很大，不能在 async 路径直接做同步 IO）。
async fn inline_or_spill(tool_name: &str, output: String) -> Value {
    if output.len() <= INLINE_BYTES {
        return json!({
            "content": [{ "type": "text", "text": output }],
            "isError": false,
        });
    }
    let preview: String = output
        .lines()
        .take(PREVIEW_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    let spill_name = tool_name.to_string();
    let spill_body = output.clone();
    let spilled = tokio::task::spawn_blocking(move || -> Option<std::path::PathBuf> {
        let dir = std::env::temp_dir().join("dtcode-mcp");
        std::fs::create_dir_all(&dir).ok()?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let path = dir.join(format!("{spill_name}-{stamp}.txt"));
        std::fs::write(&path, &spill_body).ok()?;
        Some(path)
    })
    .await
    .ok()
    .flatten();

    let text = match spilled {
        Some(path) => format!(
            "Full output: {}\n\n[Preview clipped: 完整结果已落盘，共 {} 字节]\n{}",
            path.display(),
            output.len(),
            preview
        ),
        None => {
            // 落盘失败（临时目录不可写等）：退化为截断内联，绝不丢结果。
            let mut clipped: String = output.chars().take(INLINE_BYTES).collect();
            clipped.push_str("\n[Preview clipped: 落盘失败，仅内联前缀]");
            clipped
        }
    };
    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

/// 执行单个工具（timeout 参数化便于测试注入短超时）。
async fn execute_tool(tool: &dyn Tool, args: Value, timeout: Duration) -> Result<String, String> {
    match tokio::time::timeout(timeout, tool.execute(args)).await {
        Err(_) => Err(format!(
            "工具 {} 超时（{}s）",
            tool.name(),
            timeout.as_secs()
        )),
        Ok(Err(e)) => Err(format!("工具 {} 失败：{e}", tool.name())),
        Ok(Ok(out)) => Ok(out),
    }
}

/// 单条 JSON-RPC 请求的分派。通知（无 `id`）一律不回响应（JSON-RPC 2.0 语义）。
async fn handle_request(registry: &Registry, allow_write: bool, req: &Value) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let is_notification = id.is_none();

    match method {
        "initialize" => {
            let client_version = req
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str());
            Some(ok_response(
                id,
                json!({
                    "protocolVersion": negotiate_version(client_version),
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": {
                        "name": SERVER_NAME,
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": INSTRUCTIONS,
                }),
            ))
        }
        "notifications/initialized" => None,
        "ping" => {
            if is_notification {
                None
            } else {
                Some(ok_response(id, json!({})))
            }
        }
        "tools/list" => {
            let tools: Vec<Value> = registry
                .list()
                .into_iter()
                .filter(|tool| allow_write || tool.read_only())
                .map(|tool| {
                    json!({
                        "name": tool.name(),
                        "description": tool.description(),
                        "inputSchema": tool.schema(),
                    })
                })
                .collect();
            Some(ok_response(id, json!({ "tools": tools })))
        }
        "tools/call" => {
            let params = req.get("params");
            let name = params
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let args = params
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            let Some(tool) = registry.get(name).cloned() else {
                return Some(error_response(id, -32602, format!("unknown tool: {name}")));
            };
            if !tool.read_only() && !allow_write {
                return Some(tool_error(
                    id,
                    format!(
                        "工具 {name} 会修改文件/执行命令；MCP serve 缺省只读\
                        （在 config.toml 的 [mcp] 段设 server_allow_write = true 显式开启）"
                    ),
                ));
            }
            let response = match execute_tool(tool.as_ref(), args, CALL_TIMEOUT).await {
                Ok(out) => inline_or_spill(tool.name(), out).await,
                Err(msg) => {
                    json!({ "content": [{ "type": "text", "text": msg }], "isError": true })
                }
            };
            Some(ok_response(id, response))
        }
        other => {
            if is_notification {
                None
            } else {
                Some(error_response(
                    id,
                    -32601,
                    format!("method not found: {other}"),
                ))
            }
        }
    }
}

/// stdio 主循环：逐行读请求、逐行写响应（每行一个 JSON，flush 保证宿主
/// 及时收到——stdin 关闭即退出）。
pub async fn serve() -> anyhow::Result<()> {
    let registry = build_registry();
    let allow_write = dtcloud_code_config::loader::load_or_auto(None)
        .mcp
        .server_allow_write;
    let exposed = registry
        .list()
        .iter()
        .filter(|t| allow_write || t.read_only())
        .count();
    eprintln!(
        "[mcp] dtcode mcp serve 就绪：stdio 传输，暴露工具 {exposed} 个（写工具{}；日志走 stderr；Ctrl-C 或 stdin 关闭退出）",
        if allow_write {
            "已开启 [mcp].server_allow_write"
        } else {
            "未开启，缺省只读"
        }
    );

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(req) => handle_request(&registry, allow_write, &req).await,
            Err(e) => Some(error_response(None, -32700, format!("parse error: {e}"))),
        };
        if let Some(resp) = response {
            let mut text = serde_json::to_string(&resp)?;
            text.push('\n');
            stdout.write_all(text.as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dtcloud_code_core::error::Result;
    use std::sync::Arc;

    struct ReadTool;
    #[async_trait]
    impl Tool for ReadTool {
        fn name(&self) -> &str {
            "read_x"
        }
        fn description(&self) -> &str {
            "只读工具"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object", "properties": {} })
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, args: Value) -> Result<String> {
            Ok(format!(
                "echo:{}",
                args.get("q").and_then(|v| v.as_str()).unwrap_or("")
            ))
        }
    }

    struct WriteTool;
    #[async_trait]
    impl Tool for WriteTool {
        fn name(&self) -> &str {
            "write_x"
        }
        fn description(&self) -> &str {
            "写工具"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        async fn execute(&self, _args: Value) -> Result<String> {
            Ok("wrote".into())
        }
    }

    struct BigOutputTool;
    #[async_trait]
    impl Tool for BigOutputTool {
        fn name(&self) -> &str {
            "big_x"
        }
        fn description(&self) -> &str {
            "大输出工具"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _args: Value) -> Result<String> {
            Ok("x".repeat(INLINE_BYTES * 2))
        }
    }

    struct SlowTool;
    #[async_trait]
    impl Tool for SlowTool {
        fn name(&self) -> &str {
            "slow_x"
        }
        fn description(&self) -> &str {
            "慢工具"
        }
        fn schema(&self) -> Value {
            json!({ "type": "object" })
        }
        fn read_only(&self) -> bool {
            true
        }
        async fn execute(&self, _args: Value) -> Result<String> {
            tokio::time::sleep(Duration::from_secs(30)).await;
            Ok("late".into())
        }
    }

    fn test_registry() -> Registry {
        let mut registry = Registry::new();
        registry.register(Arc::new(ReadTool));
        registry.register(Arc::new(WriteTool));
        registry.register(Arc::new(BigOutputTool));
        registry.register(Arc::new(SlowTool));
        registry
    }

    #[tokio::test]
    async fn initialize_echoes_supported_version() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            }),
        )
        .await
        .expect("initialize 必须有响应");
        assert_eq!(resp["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            resp["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(resp["result"]["serverInfo"]["name"], "dtcode");
        assert!(resp["result"]["instructions"].is_string());
    }

    #[tokio::test]
    async fn initialize_falls_back_for_unknown_version() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 2, "method": "initialize",
                "params": { "protocolVersion": "1999-01-01" }
            }),
        )
        .await
        .expect("initialize 必须有响应");
        assert_eq!(resp["result"]["protocolVersion"], FALLBACK_VERSION);
    }

    #[tokio::test]
    async fn tools_list_exposes_only_read_only_by_default() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        )
        .await
        .expect("tools/list 必须有响应");
        let names: Vec<&str> = resp["result"]["tools"]
            .as_array()
            .expect("tools 数组")
            .iter()
            .map(|t| t["name"].as_str().unwrap_or(""))
            .collect();
        assert!(!names.contains(&"write_x"), "写工具不得出现在默认暴露面");
        assert!(names.contains(&"read_x"));
    }

    #[tokio::test]
    async fn tools_list_includes_write_tools_when_opted_in() {
        let resp = handle_request(
            &test_registry(),
            true,
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }),
        )
        .await
        .expect("tools/list 必须有响应");
        let names: Vec<&str> = resp["result"]["tools"]
            .as_array()
            .expect("tools 数组")
            .iter()
            .map(|t| t["name"].as_str().unwrap_or(""))
            .collect();
        assert!(names.contains(&"write_x"));
    }

    #[tokio::test]
    async fn readonly_tool_call_executes() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 5, "method": "tools/call",
                "params": { "name": "read_x", "arguments": { "q": "hi" } }
            }),
        )
        .await
        .expect("tools/call 必须有响应");
        assert_eq!(resp["result"]["isError"], false);
        assert_eq!(resp["result"]["content"][0]["text"], "echo:hi");
    }

    #[tokio::test]
    async fn write_tool_call_denied_by_default() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 6, "method": "tools/call",
                "params": { "name": "write_x", "arguments": {} }
            }),
        )
        .await
        .expect("tools/call 必须有响应");
        assert_eq!(resp["result"]["isError"], true);
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            text.contains("server_allow_write"),
            "拒绝文案要指明开启方式"
        );
    }

    #[tokio::test]
    async fn write_tool_call_allowed_when_opted_in() {
        let resp = handle_request(
            &test_registry(),
            true,
            &json!({
                "jsonrpc": "2.0", "id": 7, "method": "tools/call",
                "params": { "name": "write_x", "arguments": {} }
            }),
        )
        .await
        .expect("tools/call 必须有响应");
        assert_eq!(resp["result"]["isError"], false);
        assert_eq!(resp["result"]["content"][0]["text"], "wrote");
    }

    #[tokio::test]
    async fn unknown_tool_returns_32602() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 8, "method": "tools/call",
                "params": { "name": "nope", "arguments": {} }
            }),
        )
        .await
        .expect("未知工具必须回错误");
        assert_eq!(resp["error"]["code"], -32602);
    }

    #[tokio::test]
    async fn big_output_spills_to_file_with_preview() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({
                "jsonrpc": "2.0", "id": 9, "method": "tools/call",
                "params": { "name": "big_x", "arguments": {} }
            }),
        )
        .await
        .expect("tools/call 必须有响应");
        let text = resp["result"]["content"][0]["text"].as_str().unwrap_or("");
        assert!(text.contains("Full output: "), "超预算结果必须落盘回路径");
        assert!(text.contains("[Preview clipped"));
        let path = text
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("Full output: "))
            .expect("路径行");
        let body = std::fs::read_to_string(path).expect("落盘文件可读");
        assert_eq!(body.len(), INLINE_BYTES * 2, "落盘内容必须完整");
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn timeout_is_reported_as_tool_error() {
        let tool = SlowTool;
        let err = execute_tool(&tool, json!({}), Duration::from_millis(50))
            .await
            .expect_err("超时必须报错");
        assert!(err.contains("超时"));
    }

    #[tokio::test]
    async fn unknown_method_returns_32601() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({ "jsonrpc": "2.0", "id": 10, "method": "resources/list" }),
        )
        .await
        .expect("未知方法必须回错误");
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn notifications_get_no_response() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert!(resp.is_none(), "通知不回响应");
    }

    #[tokio::test]
    async fn ping_returns_empty_result() {
        let resp = handle_request(
            &test_registry(),
            false,
            &json!({ "jsonrpc": "2.0", "id": 11, "method": "ping" }),
        )
        .await
        .expect("ping 必须有响应");
        assert_eq!(resp["result"], json!({}));
    }
}
