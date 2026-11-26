//! `dtcode mcp serve`：MCP stdio server 出口（batch11 RFC S1）。
//!
//! 读 stdin 逐行 JSON-RPC 2.0（`initialize` / `notifications/initialized` /
//! `ping` / `tools/list`），`tools/list` 只暴露只读工具（`Tool::read_only()`），
//! schema 直搬 registry——**写工具与 `tools/call` 属 S2**（本片桩位见
//! `handle_request` 的 `-32601` 分支）。
//!
//! 纪律（RFC §3）：
//! - **最小装配**：只建 registry，不连 MCP 客户端、不建 provider——宿主拉起
//!   是冷启动，装配越少越好；
//! - stdout 是协议通道，日志一律走 stderr（MCP 约定，宿主按行解析 stdout）；
//! - 不依赖 daemon、不隐式拉起（D6-1 红线同款）。

use dtcloud_code_core::tool::Registry;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// `initialize` 响应的 serverInfo.name。
const SERVER_NAME: &str = "dtcode";
/// 支持的协议版本（新→旧）；RFC §7 待证项：以 MCP 规范原文为准，必要时
/// 全降级到 2024-11-05（宿主兼容面最广）。
const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const FALLBACK_VERSION: &str = "2024-11-05";

/// server 级工作流约束（照 omp 的 instructions 做法，宿主会注入系统提示）。
const INSTRUCTIONS: &str = "dtcode 提供只读的代码检索、AST 查询与仓库结构工具。\
工作流约束：本 server 不暴露写工具；所有 path 参数必须落在项目根目录内；\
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

/// 单条 JSON-RPC 请求的分派（纯函数，便于单测）。
/// 通知（无 `id`）一律不回响应（JSON-RPC 2.0 语义）。
fn handle_request(registry: &Registry, req: &Value) -> Option<Value> {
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
                .filter(|tool| tool.read_only())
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
    let read_only_count = registry.list().iter().filter(|t| t.read_only()).count();
    eprintln!(
        "[mcp] dtcode mcp serve 就绪：stdio 传输，只读工具 {read_only_count} 个（日志走 stderr；Ctrl-C 或 stdin 关闭退出）"
    );

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(line) {
            Ok(req) => handle_request(&registry, &req),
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
    impl dtcloud_code_core::tool::Tool for ReadTool {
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
        async fn execute(&self, _args: Value) -> Result<String> {
            Ok("ok".into())
        }
    }

    struct WriteTool;
    #[async_trait]
    impl dtcloud_code_core::tool::Tool for WriteTool {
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
            Ok("ok".into())
        }
    }

    fn test_registry() -> Registry {
        let mut registry = Registry::new();
        registry.register(Arc::new(ReadTool));
        registry.register(Arc::new(WriteTool));
        registry
    }

    #[test]
    fn initialize_echoes_supported_version() {
        let resp = handle_request(
            &test_registry(),
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": { "protocolVersion": "2025-03-26" }
            }),
        )
        .expect("initialize 必须有响应");
        assert_eq!(resp["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(
            resp["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(resp["result"]["serverInfo"]["name"], "dtcode");
        assert!(resp["result"]["instructions"].is_string());
    }

    #[test]
    fn initialize_falls_back_for_unknown_version() {
        let resp = handle_request(
            &test_registry(),
            &json!({
                "jsonrpc": "2.0", "id": 2, "method": "initialize",
                "params": { "protocolVersion": "1999-01-01" }
            }),
        )
        .expect("initialize 必须有响应");
        assert_eq!(resp["result"]["protocolVersion"], FALLBACK_VERSION);
    }

    #[test]
    fn tools_list_exposes_only_read_only_tools() {
        let resp = handle_request(
            &test_registry(),
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
        )
        .expect("tools/list 必须有响应");
        let tools = resp["result"]["tools"].as_array().expect("tools 数组");
        assert_eq!(tools.len(), 1, "写工具不得出现在默认暴露面");
        assert_eq!(tools[0]["name"], "read_x");
        assert!(tools[0]["inputSchema"].is_object());
    }

    #[test]
    fn unknown_method_returns_32601() {
        let resp = handle_request(
            &test_registry(),
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "resources/list" }),
        )
        .expect("未知方法必须回错误");
        assert_eq!(resp["error"]["code"], -32601);
    }

    #[test]
    fn notifications_get_no_response() {
        let resp = handle_request(
            &test_registry(),
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
        assert!(resp.is_none(), "通知不回响应");
        let resp = handle_request(
            &test_registry(),
            &json!({ "jsonrpc": "2.0", "method": "notifications/whatever" }),
        );
        assert!(resp.is_none(), "未知通知同样不回响应");
    }

    #[test]
    fn ping_returns_empty_result() {
        let resp = handle_request(
            &test_registry(),
            &json!({ "jsonrpc": "2.0", "id": 5, "method": "ping" }),
        )
        .expect("ping 必须有响应");
        assert_eq!(resp["result"], json!({}));
    }
}
