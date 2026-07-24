//! Reference MCP stdio server: provides "echo" and "wordcount" tools.
//!
//! Run: `cargo run -p plugin-example`
//! Then configure in dtcloud-code:
//! ```toml
//! [[plugins]]
//! name = "example"
//! command = "plugin-example"
//! trusted_read_only_tools = ["echo", "wordcount"]
//! ```

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() {
    eprintln!("dtcloud-code-plugin-example: MCP stdio server starting");
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut stdout = stdout.lock();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };

        let request: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("Parse error: {}",e)}});
                writeln!(stdout, "{err}").ok();
                stdout.flush().ok();
                continue;
            }
        };

        let id = request.get("id").cloned();
        let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = request.get("params").cloned().unwrap_or(json!({}));

        let result = match method {
            "initialize" => handle_initialize(params),
            "tools/list" => handle_tools_list(params),
            "tools/call" => handle_tools_call(params),
            "prompts/list" => Ok(json!({"prompts": []})),
            "resources/list" => Ok(json!({"resources": []})),
            _ => Err(json!({"code": -32601, "message": format!("Method not found: {}", method)})),
        };

        let response = match result {
            Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
            Err(e) => json!({"jsonrpc":"2.0","id":id,"error":e}),
        };

        writeln!(stdout, "{response}").ok();
        stdout.flush().ok();
    }
}

fn handle_initialize(_params: Value) -> Result<Value, Value> {
    Ok(json!({
        "protocolVersion": "2024-11-05",
        "capabilities": {
            "tools": {}
        },
        "serverInfo": {
            "name": "dtcloud-code-plugin-example",
            "version": "0.1.0"
        }
    }))
}

fn handle_tools_list(_params: Value) -> Result<Value, Value> {
    Ok(json!({
        "tools": [
            {
                "name": "echo",
                "description": "Echo back the input text",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string", "description": "Text to echo"}
                    },
                    "required": ["text"]
                },
                "annotations": {"readOnlyHint": true}
            },
            {
                "name": "wordcount",
                "description": "Count words in the input text",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "text": {"type": "string", "description": "Text to count words in"}
                    },
                    "required": ["text"]
                },
                "annotations": {"readOnlyHint": true}
            }
        ]
    }))
}

fn handle_tools_call(params: Value) -> Result<Value, Value> {
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    match name {
        "echo" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            Ok(json!({
                "content": [{"type": "text", "text": text}]
            }))
        }
        "wordcount" => {
            let text = args.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let count = text.split_whitespace().count();
            Ok(json!({
                "content": [{"type": "text", "text": format!("Word count: {}", count)}]
            }))
        }
        _ => Err(json!({"code": -32601, "message": format!("Unknown tool: {}", name)})),
    }
}
