//! `lsp_query`: query Language Server Protocol for definition, hover, references.
//!
//! Spawns an LSP server (e.g. rust-analyzer) over stdio JSON-RPC,
//! sends the requested query, and returns the result as text.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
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
    /// Query type: "definition", "hover", "references"
    #[serde(default = "default_query")]
    query: String,
}

fn default_query() -> String {
    "definition".to_string()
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
    let body = serde_json::to_string(&msg).map_err(|e| {
        dtcloud_code_core::error::CoreError::ToolError(format!("LSP serialization error: {e}"))
    })?;
    Ok(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes())
}

#[async_trait]
impl Tool for LspQuery {
    fn name(&self) -> &'static str {
        "lsp_query"
    }

    fn description(&self) -> &'static str {
        "Query a Language Server for code intelligence. Supports 'definition' (go-to-definition), 'hover' (documentation on hover), 'references' (find all references). Takes file_path (string), line (1-based), column (1-based), query (default: 'definition')."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file" },
                "line": { "type": "integer", "description": "1-based line number" },
                "column": { "type": "integer", "description": "1-based column number" },
                "query": { "type": "string", "enum": ["definition", "hover", "references"], "description": "Type of LSP query (default: definition)" }
            },
            "required": ["file_path", "line", "column"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let server = detect_lsp(&args.file_path).ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "No LSP server available for: {}. Supported: .rs, .ts/.tsx, .js/.jsx, .py, .go",
                args.file_path
            ))
        })?;

        // Check if LSP server is installed.
        let which = tokio::process::Command::new("which")
            .arg(server.command)
            .output()
            .await
            .map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "Failed to check for '{}': {}",
                    server.command, e
                ))
            })?;

        if !which.status.success() {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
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
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "Failed to spawn {}: {}",
                    server.command, e
                ))
            })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(
                "LSP child process has no stdin".to_string(),
            )
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(
                "LSP child process has no stdout".to_string(),
            )
        })?;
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
                s.write_all(&request).await.map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!("LSP write error: {e}"))
                })?;
                s.flush().await.map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!("LSP flush error: {e}"))
                })?;
            }

            // Read response headers + body.
            let mut header = String::new();
            let mut content_length = 0usize;
            loop {
                header.clear();
                if lines
                    .next_line()
                    .await
                    .map_err(|e| {
                        dtcloud_code_core::error::CoreError::ToolError(format!(
                            "LSP read error: {e}"
                        ))
                    })?
                    .is_none()
                {
                    break;
                }
                if header.trim().is_empty() {
                    // End of headers.
                    break;
                }
                if let Some(len_str) = header.strip_prefix("Content-Length: ") {
                    content_length = len_str.trim().parse().unwrap_or(0);
                }
            }

            // Read the body.
            let _body = vec![0u8; content_length];
            // Simple read — actual impl would use async read.
            let body_str = lines
                .next_line()
                .await
                .map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!(
                        "LSP body read error: {e}"
                    ))
                })?
                .unwrap_or_default();

            serde_json::from_str(&body_str).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("LSP JSON parse error: {e}"))
            })
        }

        // 1. Initialize.
        let init_params = serde_json::json!({
            "processId": null,
            "rootUri": format!("file://{}", std::env::current_dir().unwrap_or_default().display()),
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
            let body = serde_json::to_string(&notif).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "LSP serialization error: {e}"
                ))
            })?;
            let mut s = stdin.lock().await;
            let _ = s
                .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
                .await;
            let _ = s.flush().await;
        }

        // 3. didOpen notification.
        let file_uri = format!("file://{}", args.file_path);
        let file_content = tokio::fs::read_to_string(&args.file_path)
            .await
            .unwrap_or_default();
        {
            let open_params = serde_json::json!({
                "textDocument": {
                    "uri": file_uri,
                    "languageId": Path::new(&args.file_path).extension().and_then(|e| e.to_str()).unwrap_or(""),
                    "version": 1,
                    "text": file_content,
                }
            });
            let notif = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": open_params,
            });
            let body = serde_json::to_string(&notif).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "LSP serialization error: {e}"
                ))
            })?;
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
            _ => unreachable!(),
        };

        let response = send_and_recv(&stdin, &mut lines, make_request(2, method, params)?).await?;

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
            let body = serde_json::to_string(&notif).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!(
                    "LSP serialization error: {e}"
                ))
            })?;
            let mut s = stdin.lock().await;
            let _ = s
                .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
                .await;
            let _ = s.flush().await;
        }

        // Kill the server process.
        let _ = child.kill().await;
        let _ = child.wait().await;

        // Format the result.
        let result = response.get("result");
        match args.query.as_str() {
            "definition" => {
                if let Some(locations) = result.and_then(|r| r.as_array()) {
                    let mut lines = Vec::new();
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
                            lines.push(format!("{}:{}:{}", uri, line + 1, col + 1));
                        } else {
                            lines.push(uri.to_string());
                        }
                    }
                    if lines.is_empty() {
                        Ok("No definition found.".to_string())
                    } else {
                        Ok(lines.join("\n"))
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
                    let mut lines = Vec::new();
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
                            lines.push(format!("{uri}:{line}:{col}"));
                        } else {
                            lines.push(uri.to_string());
                        }
                    }
                    if lines.is_empty() {
                        Ok("No references found.".to_string())
                    } else {
                        Ok(lines.join("\n"))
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
        return parts.join("\n\n");
    }
    if let Some(obj) = contents.as_object() {
        if let Some(kind) = obj.get("kind").and_then(|v| v.as_str()) {
            if let Some(value) = obj.get("value").and_then(|v| v.as_str()) {
                return format!("```{kind}\n{value}\n```");
            }
        }
    }
    format!("{contents:?}")
}
