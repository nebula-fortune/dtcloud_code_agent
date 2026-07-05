//! `lsp_query`: query Language Server Protocol for definition, hover, references,
//! call hierarchy.
//!
//! Spawns an LSP server (e.g. rust-analyzer) over stdio JSON-RPC,
//! sends the requested query, and returns the result as text.

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

pub struct LspQuery;

#[derive(Deserialize)]
struct Args {
    /// File path to query.
    file_path: String,
    /// 1-based line number.
    line: usize,
    /// 1-based column number.
    column: usize,
    /// Query type: "definition", "hover", "references", "call_hierarchy".
    #[serde(default = "default_query")]
    query: String,
    /// For call_hierarchy: "incoming" (who calls this) or "outgoing" (what this calls).
    /// Default: "outgoing".
    #[serde(default = "default_direction")]
    direction: String,
}

fn default_query() -> String {
    "definition".to_string()
}

fn default_direction() -> String {
    "outgoing".to_string()
}

/// LSP server info: command to spawn.
struct LspServer {
    command: &'static str,
    args: &'static [&'static str],
}

fn detect_lsp(file_path: &str) -> Option<LspServer> {
    let ext = Path::new(file_path).extension()?.to_str()?;
    match ext {
        "rs" => Some(LspServer {
            command: "rust-analyzer",
            args: &[],
        }),
        "ts" | "tsx" => Some(LspServer {
            command: "typescript-language-server",
            args: &["--stdio"],
        }),
        "js" | "jsx" => Some(LspServer {
            command: "typescript-language-server",
            args: &["--stdio"],
        }),
        "py" => Some(LspServer {
            command: "pyright-langserver",
            args: &["--stdio"],
        }),
        "go" => Some(LspServer {
            command: "gopls",
            args: &[],
        }),
        _ => None,
    }
}

/// Minimal JSON-RPC message.
fn make_request(id: u64, method: &str, params: serde_json::Value) -> Result<Vec<u8>> {
    let msg = serde_json::json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let body = serde_json::to_string(&msg)
        .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
    Ok(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes())
}

#[async_trait]
impl Tool for LspQuery {
    fn name(&self) -> &'static str {
        "lsp_query"
    }

    fn description(&self) -> &'static str {
        "Query a Language Server for code intelligence. Supports 'definition' (go-to-definition), 'hover' (documentation on hover), 'references' (find all references), 'call_hierarchy' (incoming/outgoing call graph at a symbol). Takes file_path (string), line (1-based), column (1-based), query (default: 'definition'), direction ('incoming'|'outgoing', only used by call_hierarchy, default 'outgoing')."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file" },
                "line": { "type": "integer", "description": "1-based line number" },
                "column": { "type": "integer", "description": "1-based column number" },
                "query": { "type": "string", "enum": ["definition", "hover", "references", "call_hierarchy"], "description": "Type of LSP query (default: definition)" },
                "direction": { "type": "string", "enum": ["incoming", "outgoing"], "description": "For call_hierarchy: incoming (callers) or outgoing (callees). Default: outgoing" }
            },
            "required": ["file_path", "line", "column"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        let server = detect_lsp(&args.file_path).ok_or_else(|| {
            CoreError::ToolError(format!(
                "No LSP server available for: {}. Supported: .rs, .ts/.tsx, .js/.jsx, .py, .go",
                args.file_path
            ))
        })?;

        // Check if LSP server is installed.
        let which = Command::new("which")
            .arg(server.command)
            .output()
            .await
            .map_err(|e| {
                CoreError::ToolError(format!("Failed to check for '{}': {}", server.command, e))
            })?;

        if !which.status.success() {
            return Err(CoreError::ToolError(format!(
                "LSP server '{}' not found. Install it first:\n\
                 - Rust: rustup component add rust-analyzer\n\
                 - TypeScript: npm install -g typescript-language-server\n\
                 - Python: pip install pyright\n\
                 - Go: go install golang.org/x/tools/gopls@latest",
                server.command
            )));
        }

        // Spawn the LSP server process.
        let mut child = Command::new(server.command)
            .args(server.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| {
                CoreError::ToolError(format!("Failed to spawn {}: {}", server.command, e))
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::ToolError("LSP child process has no stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::ToolError("LSP child process has no stdout".to_string()))?;
        let stdin = Mutex::new(stdin);
        let reader = BufReader::new(stdout);
        let mut lines = reader.lines();

        // Helper to send a request and read the response.
        async fn send_and_recv(
            stdin: &Mutex<tokio::process::ChildStdin>,
            lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
            request: Vec<u8>,
        ) -> Result<serde_json::Value> {
            {
                let mut s = stdin.lock().await;
                s.write_all(&request)
                    .await
                    .map_err(|e| CoreError::ToolError(format!("LSP write error: {e}")))?;
                s.flush()
                    .await
                    .map_err(|e| CoreError::ToolError(format!("LSP flush error: {e}")))?;
            }
            // Read response headers (discard, LSP body is self-delimiting via lines()).
            loop {
                let line = lines
                    .next_line()
                    .await
                    .map_err(|e| CoreError::ToolError(format!("LSP read error: {e}")))?;

                match line {
                    Some(l) if !l.trim().is_empty() => continue,
                    _ => break,
                }
            }

            let body_str = lines
                .next_line()
                .await
                .map_err(|e| CoreError::ToolError(format!("LSP body read error: {e}")))?
                .unwrap_or_default();

            serde_json::from_str(&body_str)
                .map_err(|e| CoreError::ToolError(format!("LSP JSON parse error: {e}")))
        }

        // 1. Initialize.
        let root_uri = std::env::current_dir()
            .map(|p| format!("file://{}", p.display()))
            .unwrap_or_default();

        let init_params = serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {}
        });

        let _init_resp = send_and_recv(
            &stdin,
            &mut lines,
            make_request(1, "initialize", init_params)?,
        )
        .await?;

        // 2. Initialized notification.
        {
            let notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "initialized",
                "params": {}
            });
            let body = serde_json::to_string(&notif)
                .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
            let mut s = stdin.lock().await;
            let _ = s
                .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
                .await;
            let _ = s.flush().await;
        }

        // 3. didOpen notification.
        let file_uri = format!("file://{}", args.file_path);
        let language_id = Path::new(&args.file_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");

        let file_content = tokio::fs::read_to_string(&args.file_path)
            .await
            .unwrap_or_default();

        {
            let open_params = serde_json::json!({
                "textDocument": {
                    "uri": file_uri,
                    "languageId": language_id,
                    "version": 1,
                    "text": file_content,
                }
            });
            let notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": open_params,
            });
            let body = serde_json::to_string(&notif)
                .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
            let mut s = stdin.lock().await;
            let _ = s
                .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
                .await;
            let _ = s.flush().await;
        }

        // 4. Send the actual query.
        let pos = serde_json::json!({
            "line": args.line.saturating_sub(1),
            "character": args.column.saturating_sub(1),
        });
        let text_doc = serde_json::json!({ "uri": file_uri });

        let (method, params) = match args.query.as_str() {
            "definition" => (
                "textDocument/definition",
                serde_json::json!({ "textDocument": text_doc, "position": pos }),
            ),
            "hover" => (
                "textDocument/hover",
                serde_json::json!({ "textDocument": text_doc, "position": pos }),
            ),
            "references" => (
                "textDocument/references",
                serde_json::json!({ "textDocument": text_doc, "position": pos, "context": { "includeDeclaration": true } }),
            ),
            "call_hierarchy" => (
                "textDocument/prepareCallHierarchy",
                serde_json::json!({ "textDocument": text_doc, "position": pos }),
            ),
            _ => return Ok("Unknown query type.".to_string()),
        };

        let response = send_and_recv(&stdin, &mut lines, make_request(2, method, params)?).await?;

        // call_hierarchy needs a second round: prepare returns CallHierarchyItem[],
        // then we query incoming/outgoing for each item.
        if args.query == "call_hierarchy" {
            let items = match response.get("result").and_then(|r| r.as_array()) {
                Some(arr) if !arr.is_empty() => arr,
                _ => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    return Ok("No call hierarchy items at this position.".to_string());
                }
            };
            let (ch_method, edge_key) = match args.direction.as_str() {
                "incoming" => ("callHierarchy/incomingCalls", "from"),
                _ => ("callHierarchy/outgoingCalls", "to"),
            };
            let mut next_id: u64 = 100;
            let mut out_lines = Vec::new();
            for item in items {
                next_id += 1;
                let resp = send_and_recv(
                    &stdin,
                    &mut lines,
                    make_request(next_id, ch_method, serde_json::json!({ "item": item }))?,
                )
                .await?;
                let calls = match resp.get("result").and_then(|r| r.as_array()) {
                    Some(arr) => arr,
                    None => continue,
                };
                for call in calls {
                    let target = call.get(edge_key).unwrap_or(item);
                    let name = target.get("name").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let kind = target
                        .get("kind")
                        .and_then(serde_json::Value::as_u64)
                        .map(lsp_symbol_kind_str)
                        .unwrap_or("");
                    let uri = target.get("uri").and_then(|v| v.as_str()).unwrap_or("unknown");
                    let (line, col) = target
                        .get("selectionRange")
                        .or_else(|| target.get("range"))
                        .and_then(|r| r.get("start"))
                        .map(|s| {
                            let l = s.get("line").and_then(serde_json::Value::as_u64).unwrap_or(0) + 1;
                            let c = s.get("character").and_then(serde_json::Value::as_u64).unwrap_or(0) + 1;
                            (l, c)
                        })
                        .unwrap_or((0, 0));
                    let kind_str = if kind.is_empty() { String::new() } else { format!(" ({kind})") };
                    out_lines.push(format!("{}  {}{}  {}:{}", args.direction, name, kind_str, uri, line));
                    let _ = col;
                }
            }
            // Shutdown before returning.
            let _ = send_and_recv(
                &stdin,
                &mut lines,
                make_request(3, "shutdown", serde_json::json!(null))?,
            )
            .await;
            {
                let notif = serde_json::json!({ "jsonrpc": "2.0", "method": "exit", "params": null });
                let body = serde_json::to_string(&notif)
                    .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
                let mut s = stdin.lock().await;
                let _ = s.write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes()).await;
                let _ = s.flush().await;
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Ok(if out_lines.is_empty() {
                format!("No {} calls found.", args.direction)
            } else {
                out_lines.join("\n")
            });
        }

        // 5. Shutdown.
        let _ = send_and_recv(
            &stdin,
            &mut lines,
            make_request(3, "shutdown", serde_json::json!(null))?,
        )
        .await;

        {
            let notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "exit",
                "params": null
            });
            let body = serde_json::to_string(&notif)
                .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
            let mut s = stdin.lock().await;
            let _ = s
                .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
                .await;
            let _ = s.flush().await;
        }

        let _ = child.kill().await;
        let _ = child.wait().await;

        // Format the result.
        let result = response.get("result");
        match args.query.as_str() {
            "definition" => {
                if let Some(locations) = result.and_then(|r| r.as_array()) {
                    let mut lines_out = Vec::new();
                    for loc in locations {
                        let uri = loc.get("uri").and_then(|u| u.as_str()).unwrap_or("unknown");
                        let range = loc.get("range").or_else(|| loc.get("targetRange"));
                        if let Some(rng) = range {
                            let start = &rng["start"];
                            let line = start
                                .get("line")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0);
                            let col = start
                                .get("character")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0);
                            lines_out.push(format!("{}:{}:{}", uri, line + 1, col + 1));
                        } else {
                            lines_out.push(uri.to_string());
                        }
                    }
                    if lines_out.is_empty() {
                        Ok("No definition found.".to_string())
                    } else {
                        Ok(lines_out.join("\n"))
                    }
                } else if let Some(loc) = result.and_then(|r| r.as_object()) {
                    let uri = loc.get("uri").and_then(|u| u.as_str()).unwrap_or("unknown");
                    let range = loc.get("range").or_else(|| loc.get("targetRange"));
                    if let Some(rng) = range {
                        let start = &rng["start"];
                        let line = start
                            .get("line")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0)
                            + 1;
                        let col = start
                            .get("character")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0)
                            + 1;
                        Ok(format!("{uri}:{line}:{col}"))
                    } else {
                        Ok(uri.to_string())
                    }
                } else {
                    Ok("No definition found.".to_string())
                }
            }
            "hover" => {
                if let Some(contents) = result.and_then(|r| r.get("contents")) {
                    let text = extract_hover_text(contents);
                    Ok(text)
                } else {
                    Ok("No hover information.".to_string())
                }
            }
            "references" => {
                if let Some(locations) = result.and_then(|r| r.as_array()) {
                    let mut lines_out = Vec::new();
                    for loc in locations {
                        let uri = loc.get("uri").and_then(|u| u.as_str()).unwrap_or("unknown");
                        let range = loc.get("range");
                        if let Some(rng) = range {
                            let start = &rng["start"];
                            let line = start
                                .get("line")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                                + 1;
                            let col = start
                                .get("character")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0)
                                + 1;
                            lines_out.push(format!("{uri}:{line}:{col}"));
                        } else {
                            lines_out.push(uri.to_string());
                        }
                    }
                    if lines_out.is_empty() {
                        Ok("No references found.".to_string())
                    } else {
                        Ok(lines_out.join("\n"))
                    }
                } else {
                    Ok("No references found.".to_string())
                }
            }
            _ => Ok("Unknown query type.".to_string()),
        }
    }
}

/// Extract readable text from an LSP hover response's `contents` field.
fn extract_hover_text(contents: &serde_json::Value) -> String {
    if let Some(text) = contents.as_str() {
        return text.to_string();
    }
    if let Some(arr) = contents.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(text) = item.as_str() {
                parts.push(text.to_string());
            } else if let Some(obj) = item.as_object() {
                if let Some(lang) = obj.get("language").and_then(|v| v.as_str()) {
                    if let Some(value) = obj.get("value").and_then(|v| v.as_str()) {
                        parts.push(format!("```{lang}\n{value}\n```"));
                    }
                } else if let Some(value) = obj.get("value").and_then(|v| v.as_str()) {
                    parts.push(value.to_string());
                }
            }
        }
        if !parts.is_empty() {
            return parts.join("\n\n");
        }
    }
    if let Some(obj) = contents.as_object() {
        if let (Some(kind), Some(value)) = (
            obj.get("kind").and_then(|v| v.as_str()),
            obj.get("value").and_then(|v| v.as_str()),
        ) {
            return format!("```{kind}\n{value}\n```");
        }
    }
    format!("{contents:?}")
}

/// Map an LSP `SymbolKind` integer to a short human-readable name.
/// See LSP spec: `SymbolKind` enum (1=File … 26=Struct).
fn lsp_symbol_kind_str(kind: u64) -> &'static str {
    match kind {
        1 => "File",
        2 => "Module",
        3 => "Namespace",
        4 => "Package",
        5 => "Class",
        6 => "Method",
        7 => "Property",
        8 => "Field",
        9 => "Constructor",
        10 => "Enum",
        11 => "Interface",
        12 => "Function",
        13 => "Variable",
        14 => "Constant",
        15 => "String",
        16 => "Number",
        17 => "Boolean",
        18 => "Array",
        19 => "Object",
        20 => "Key",
        21 => "Null",
        22 => "EnumMember",
        23 => "Struct",
        24 => "Event",
        25 => "Operator",
        26 => "TypeParameter",
        _ => "Unknown",
    }
}

