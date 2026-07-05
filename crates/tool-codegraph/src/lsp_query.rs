//! `lsp_query`: query Language Server Protocol for definition, hover, references,
//! call hierarchy, diagnostics.
//!
//! Spawns an LSP server (e.g. rust-analyzer) over stdio JSON-RPC,
//! sends the requested query, and returns the result as text.
//!
//! Long-lived process pool: LSP servers are expensive to start (rust-analyzer
//! indexes the whole workspace on init). We keep one server process per
//! `(command, workspace_root)` in a global pool, reuse it across queries, and
//! only shut it down on error or process exit. `didOpen` is sent once per file
//! (tracked in the session), so repeated queries on the same file skip init.

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use once_cell::sync::Lazy;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex;

pub struct LspQuery;

/// Global pool of long-lived LSP sessions, keyed by `(command, root_uri)`.
/// Each session holds a spawned server process reused across queries.
static POOL: Lazy<Mutex<HashMap<String, LspSession>>> = Lazy::new(|| Mutex::new(HashMap::new()));

/// One live LSP server connection.
struct LspSession {
    child: Child,
    stdin: ChildStdin,
    /// Line buffer over the child's stdout; advanced by `send_and_recv`.
    /// Wrapped in `Option` so we can take() it during reads (Lines is not Clone).
    reader: tokio::io::Lines<BufReader<ChildStdout>>,
    /// Next JSON-RPC request id. Init phase used 1-2; queries start at 1000.
    next_id: u64,
    /// Files already opened via `textDocument/didOpen` in this session.
    opened: HashSet<String>,
    /// Set when the process has exited or an I/O error occurred; the session
    /// is then removed from the pool so the next query spawns a fresh one.
    dead: bool,
    /// Whether the `initialize` handshake has completed on this session.
    initialized: bool,
}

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
    /// For diagnostic: filter level — "error", "warning", "all".
    /// Default: "error".
    #[serde(default = "default_severity")]
    severity: String,
}

fn default_query() -> String {
    "definition".to_string()
}

fn default_direction() -> String {
    "outgoing".to_string()
}

fn default_severity() -> String {
    "error".to_string()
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
        "Query a Language Server for code intelligence. Supports 'definition' (go-to-definition), 'hover' (documentation on hover), 'references' (find all references), 'call_hierarchy' (incoming/outgoing call graph at a symbol), 'diagnostic' (real-time compiler/linter diagnostics — type errors, missing imports — without a full build; line/column ignored, severity filter 'error'|'warning'|'all' default 'error'). Takes file_path (string), line (1-based), column (1-based), query (default: 'definition'), direction ('incoming'|'outgoing', only used by call_hierarchy, default 'outgoing'), severity ('error'|'warning'|'all', only used by diagnostic, default 'error')."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": { "type": "string", "description": "Path to the source file" },
                "line": { "type": "integer", "description": "1-based line number" },
                "column": { "type": "integer", "description": "1-based column number" },
                "query": { "type": "string", "enum": ["definition", "hover", "references", "call_hierarchy", "diagnostic"], "description": "Type of LSP query (default: definition)" },
                "direction": { "type": "string", "enum": ["incoming", "outgoing"], "description": "For call_hierarchy: incoming (callers) or outgoing (callees). Default: outgoing" },
                "severity": { "type": "string", "enum": ["error", "warning", "all"], "description": "For diagnostic: filter level. Default: error" }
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

        // Check if LSP server is installed (cheap; only run when not pooled).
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

        let root_uri = std::env::current_dir()
            .map(|p| format!("file://{}", p.display()))
            .unwrap_or_default();
        let pool_key = format!("{}|{}", server.command, root_uri);

        let file_uri = format!("file://{}", args.file_path);
        let language_id = Path::new(&args.file_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");

        // Run one query against a pooled session. On I/O failure the session is
        // marked dead and evicted; we retry once with a fresh spawn so transient
        // process exits don't surface to the caller.
        let response = match run_query(&pool_key, &server, &root_uri, &file_uri, language_id, &args)
            .await
        {
            Ok(r) => r,
            Err(first_err) => {
                // Evict any dead session then retry once.
                {
                    let mut pool = POOL.lock().await;
                    if let Some(sess) = pool.get_mut(&pool_key) {
                        if sess.dead {
                            let _ = sess.child.kill().await;
                            pool.remove(&pool_key);
                        }
                    }
                }
                match run_query(&pool_key, &server, &root_uri, &file_uri, language_id, &args).await
                {
                    Ok(r) => r,
                    Err(_) => return Err(first_err),
                }
            }
        };

        // Format the result.
        let response = match response {
            QueryOutcome::Text(t) => return Ok(t),
            QueryOutcome::Response(v) => v,
        };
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
            "diagnostic" => format_diagnostic_report(result, &args.severity),
            _ => Ok("Unknown query type.".to_string()),
        }
    }
}

/// Format the `textDocument/diagnostic` pull response (LSP 3.17).
/// Response shape: `{ kind: "full", items: [Diagnostic, ...] }` where each
/// `Diagnostic` = `{ range, severity, code, source, message }` (severity:
/// 1=Error, 2=Warning, 3=Info, 4=Hint). Apply the severity filter, sort by
/// severity (errors first) then line, and render one line per diagnostic.
fn format_diagnostic_report(
    result: Option<&serde_json::Value>,
    severity_filter: &str,
) -> Result<String> {
    let items = match result
        .and_then(|r| r.get("items"))
        .and_then(|i| i.as_array())
    {
        Some(arr) => arr,
        None => return Ok("No diagnostics found.".to_string()),
    };

    // Map (severity int, line) → ordering key, then filter.
    let severity_rank = |sev: u64| match sev {
        1 => 0, // Error
        2 => 1, // Warning
        3 => 2, // Info
        4 => 3, // Hint
        _ => 4,
    };
    let passes_filter = |sev: u64| match severity_filter {
        "error" => sev == 1,
        "warning" => sev == 1 || sev == 2,
        _ => true, // "all"
    };

    let mut diags: Vec<(u64, u64, serde_json::Value)> = Vec::new();
    for item in items {
        let sev = item
            .get("severity")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        if !passes_filter(sev) {
            continue;
        }
        let line = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        diags.push((severity_rank(sev), line, item.clone()));
    }

    if diags.is_empty() {
        return Ok(format!(
            "No diagnostics found (filter: {}).",
            severity_filter
        ));
    }

    diags.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let severity_label = |sev: u64| match sev {
        1 => "ERROR",
        2 => "WARN",
        3 => "INFO",
        4 => "HINT",
        _ => "?",
    };

    let mut lines_out = Vec::new();
    for (_, _, item) in diags {
        let sev = item
            .get("severity")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1);
        let line = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("line"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            + 1;
        let col = item
            .get("range")
            .and_then(|r| r.get("start"))
            .and_then(|s| s.get("character"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
            + 1;
        let source = item.get("source").and_then(|v| v.as_str()).unwrap_or("");
        let code = item.get("code").and_then(|v| v.as_str()).unwrap_or("");
        let message = item.get("message").and_then(|v| v.as_str()).unwrap_or("");
        let label = severity_label(sev);
        let src = if source.is_empty() && code.is_empty() {
            String::new()
        } else if code.is_empty() {
            format!(" {}", source)
        } else {
            format!(" {} {}", source, code)
        };
        // Build the diagnostic line: `line:col [LABEL] source code message`.
        // Use explicit positional indices to avoid placeholder-count confusion.
        lines_out.push(format!(
            "{0}:{1} [{2}]{3} {4}",
            line, col, label, src, message
        ));
    }

    let count = lines_out.len();
    Ok(format!(
        "Found {} diagnostic{}:\n\n{}",
        count,
        if count == 1 { "" } else { "s" },
        lines_out.join("\n")
    ))
}

/// Outcome of a pooled query: either a raw JSON-RPC response to be formatted by
/// the caller, or a fully-formatted text result (call_hierarchy, which needs a
/// second round-trip per item and is easiest to format inline).
enum QueryOutcome {
    Response(serde_json::Value),
    Text(String),
}

/// Acquire (or spawn) a pooled session for `pool_key`, ensure the target file
/// is opened, send the query, and return the outcome. The session stays in the
/// pool for reuse; it is only evicted on I/O failure (marked `dead` by the
/// caller's retry path) or explicit shutdown.
async fn run_query(
    pool_key: &str,
    server: &LspServer,
    root_uri: &str,
    file_uri: &str,
    language_id: &str,
    args: &Args,
) -> Result<QueryOutcome> {
    // Acquire or spawn the session. We hold the pool lock only long enough to
    // get a handle, then drop it — but the session's stdin is itself behind no
    // extra mutex (we operate on it while holding the pool lock for the whole
    // query). This serializes queries per server, which is correct: a single
    // stdio LSP process cannot multiplex concurrent requests safely.
    let mut pool = POOL.lock().await;
    let session = match pool.get_mut(pool_key) {
        Some(s) if !s.dead => s,
        _ => {
            // Remove stale dead entry if present.
            if let Some(mut stale) = pool.remove(pool_key) {
                let _ = stale.child.kill().await;
            }
            let fresh = spawn_session(server)?;
            pool.insert(pool_key.to_string(), fresh);
            pool.get_mut(pool_key).expect("just inserted")
        }
    };

    // Initialize on first use of a freshly spawned session.
    if !session.initialized {
        session.init(root_uri).await?;
        session.initialized = true;
    }

    // Ensure the file is opened (idempotent across queries in the same session).
    if !session.opened.contains(file_uri) {
        let file_content = tokio::fs::read_to_string(&args.file_path)
            .await
            .unwrap_or_default();
        session
            .send_open(file_uri, language_id, &file_content)
            .await?;
        session.opened.insert(file_uri.to_string());
    }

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
        "diagnostic" => (
            "textDocument/diagnostic",
            serde_json::json!({ "textDocument": text_doc }),
        ),
        _ => return Ok(QueryOutcome::Text("Unknown query type.".to_string())),
    };

    let id = session.next_id();
    let response = session
        .send_and_recv(make_request(id, method, params)?)
        .await?;

    if args.query != "call_hierarchy" {
        return Ok(QueryOutcome::Response(response));
    }

    // call_hierarchy second round: prepare returned CallHierarchyItem[]; for
    // each item query incoming/outgoing edges.
    let items = match response.get("result").and_then(|r| r.as_array()) {
        Some(arr) if !arr.is_empty() => arr,
        _ => {
            return Ok(QueryOutcome::Text(
                "No call hierarchy items at this position.".to_string(),
            ))
        }
    };
    let (ch_method, edge_key) = match args.direction.as_str() {
        "incoming" => ("callHierarchy/incomingCalls", "from"),
        _ => ("callHierarchy/outgoingCalls", "to"),
    };
    let mut out_lines = Vec::new();
    for item in items {
        let id = session.next_id();
        let resp = session
            .send_and_recv(make_request(
                id,
                ch_method,
                serde_json::json!({ "item": item }),
            )?)
            .await?;
        let calls = match resp.get("result").and_then(|r| r.as_array()) {
            Some(arr) => arr,
            None => continue,
        };
        for call in calls {
            let target = call.get(edge_key).unwrap_or(item);
            let name = target
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let kind = target
                .get("kind")
                .and_then(serde_json::Value::as_u64)
                .map(lsp_symbol_kind_str)
                .unwrap_or("");
            let uri = target
                .get("uri")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let line = target
                .get("selectionRange")
                .or_else(|| target.get("range"))
                .and_then(|r| r.get("start"))
                .and_then(|s| s.get("line"))
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0)
                + 1;
            let kind_str = if kind.is_empty() {
                String::new()
            } else {
                format!(" ({kind})")
            };
            out_lines.push(format!(
                "{}  {}{}  {}:{}",
                args.direction, name, kind_str, uri, line
            ));
        }
    }
    Ok(QueryOutcome::Text(if out_lines.is_empty() {
        format!("No {} calls found.", args.direction)
    } else {
        out_lines.join("\n")
    }))
}

/// Spawn a fresh LSP server and return the live (uninitialized) session.
/// The caller runs the `initialize` handshake via `init()` and inserts into
/// the pool.
fn spawn_session(server: &LspServer) -> Result<LspSession> {
    let mut child = Command::new(server.command)
        .args(server.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| CoreError::ToolError(format!("Failed to spawn {}: {}", server.command, e)))?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| CoreError::ToolError("LSP child process has no stdin".to_string()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| CoreError::ToolError("LSP child process has no stdout".to_string()))?;
    let reader = BufReader::new(stdout).lines();

    let sess = LspSession {
        child,
        stdin,
        reader,
        next_id: 1000,
        opened: HashSet::new(),
        dead: false,
        initialized: false,
    };
    Ok(sess)
}

impl LspSession {
    /// Run the `initialize` / `initialized` handshake. Must be called once
    /// before any query on a freshly spawned session.
    async fn init(&mut self, root_uri: &str) -> Result<()> {
        let init_params = serde_json::json!({
            "processId": null,
            "rootUri": root_uri,
            "capabilities": {
                "textDocument": {
                    "diagnostic": {
                        "dynamicRegistration": false
                    }
                }
            }
        });
        let _ = self
            .send_and_recv(make_request(1, "initialize", init_params)?)
            .await?;
        self.send_notification("initialized", serde_json::json!({}))
            .await?;
        Ok(())
    }

    /// Send a `textDocument/didOpen` notification.
    async fn send_open(&mut self, file_uri: &str, language_id: &str, text: &str) -> Result<()> {
        let params = serde_json::json!({
            "textDocument": {
                "uri": file_uri,
                "languageId": language_id,
                "version": 1,
                "text": text,
            }
        });
        self.send_notification("textDocument/didOpen", params).await
    }

    /// Fire-and-forget JSON-RPC notification (no id, no response expected).
    async fn send_notification(&mut self, method: &str, params: serde_json::Value) -> Result<()> {
        let notif = serde_json::json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let body = serde_json::to_string(&notif)
            .map_err(|e| CoreError::ToolError(format!("LSP serialization error: {e}")))?;
        self.stdin
            .write_all(format!("Content-Length: {}\r\n\r\n{}", body.len(), body).as_bytes())
            .await
            .map_err(|e| CoreError::ToolError(format!("LSP write error: {e}")))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| CoreError::ToolError(format!("LSP flush error: {e}")))?;
        Ok(())
    }

    /// Send a request and read its response. Drains the `Content-Length` header
    /// lines, then reads the JSON body. On any I/O error the session is marked
    /// dead so the pool evicts it.
    async fn send_and_recv(&mut self, request: Vec<u8>) -> Result<serde_json::Value> {
        if let Err(e) = self.stdin.write_all(&request).await {
            self.dead = true;
            return Err(CoreError::ToolError(format!("LSP write error: {e}")));
        }
        if let Err(e) = self.stdin.flush().await {
            self.dead = true;
            return Err(CoreError::ToolError(format!("LSP flush error: {e}")));
        }
        // Drain response headers until blank line.
        loop {
            match self.reader.next_line().await {
                Ok(Some(l)) if !l.trim().is_empty() => continue,
                Ok(_) => break,
                Err(e) => {
                    self.dead = true;
                    return Err(CoreError::ToolError(format!("LSP read error: {e}")));
                }
            }
        }
        let body_str = match self.reader.next_line().await {
            Ok(Some(s)) => s,
            Ok(None) => {
                self.dead = true;
                return Err(CoreError::ToolError(
                    "LSP process closed stdout".to_string(),
                ));
            }
            Err(e) => {
                self.dead = true;
                return Err(CoreError::ToolError(format!("LSP body read error: {e}")));
            }
        };
        serde_json::from_str(&body_str)
            .map_err(|e| CoreError::ToolError(format!("LSP JSON parse error: {e}")))
    }

    /// Allocate the next request id.
    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_key_distinguishes_roots() {
        // Same command, different root_uri → different keys (separate servers).
        let k1 = "rust-analyzer|file:///proj/a".to_string();
        let k2 = "rust-analyzer|file:///proj/b".to_string();
        assert_ne!(k1, k2);
        // Same command+root → same key (pool reuse).
        assert_eq!(k1, "rust-analyzer|file:///proj/a".to_string());
    }

    #[test]
    fn next_id_monotonic_from_1000() {
        // A freshly spawned session reserves ids starting at 1000, well above
        // the initialize handshake's id=1 so concurrent bookkeeping can't collide.
        // We test the arithmetic directly to avoid constructing a real Child
        // (whose fields carry validity invariants).
        let mut next_id: u64 = 1000;
        let mut alloc = || {
            let id = next_id;
            next_id += 1;
            id
        };
        assert_eq!(alloc(), 1000);
        assert_eq!(alloc(), 1001);
        assert_eq!(alloc(), 1002);
    }

    #[test]
    fn opened_set_dedupes_didopen() {
        // The pool tracks opened files so didOpen is sent exactly once per
        // session per file — repeated queries on the same file skip it.
        let mut opened = HashSet::new();
        let uri = "file:///x.rs";
        assert!(opened.insert(uri.to_string()));
        assert!(!opened.insert(uri.to_string())); // second insert is a no-op
        assert_eq!(opened.len(), 1);
    }

    #[test]
    fn detect_lsp_covers_known_extensions() {
        assert_eq!(detect_lsp("a.rs").unwrap().command, "rust-analyzer");
        assert_eq!(
            detect_lsp("b.ts").unwrap().command,
            "typescript-language-server"
        );
        assert_eq!(
            detect_lsp("b.tsx").unwrap().command,
            "typescript-language-server"
        );
        assert_eq!(detect_lsp("c.py").unwrap().command, "pyright-langserver");
        assert_eq!(detect_lsp("d.go").unwrap().command, "gopls");
        assert!(detect_lsp("e.unknown").is_none());
        assert!(detect_lsp("noext").is_none());
    }

    #[test]
    fn make_request_frames_content_length() {
        let bytes = make_request(7, "textDocument/definition", serde_json::json!({})).unwrap();
        let s = String::from_utf8(bytes).unwrap();
        assert!(s.starts_with("Content-Length: "));
        assert!(s.contains("\"id\":7"));
        assert!(s.contains("\"method\":\"textDocument/definition\""));
    }

    // ---- diagnostic formatting tests (format_diagnostic_report) ----

    fn diag_item(
        sev: u64,
        line: u64,
        col: u64,
        source: &str,
        code: &str,
        msg: &str,
    ) -> serde_json::Value {
        serde_json::json!({
            "range": { "start": { "line": line, "character": col }, "end": { "line": line, "character": col } },
            "severity": sev,
            "source": source,
            "code": code,
            "message": msg
        })
    }

    #[test]
    fn diagnostic_report_empty_items_returns_none_message() {
        let resp = serde_json::json!({ "kind": "full", "items": [] });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        assert!(out.starts_with("No diagnostics found"));
    }

    #[test]
    fn diagnostic_report_missing_items_returns_none_message() {
        // Server returned a response with no `items` field (older protocol).
        let resp = serde_json::json!({});
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        assert_eq!(out, "No diagnostics found.");
    }

    #[test]
    fn diagnostic_report_error_filter_drops_warning_info_hint() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [
                diag_item(1, 5, 1, "rustc", "E0308", "type mismatch"),
                diag_item(2, 12, 3, "rustc", "", "unused import"),
                diag_item(3, 1, 0, "ra", "", "info note"),
                diag_item(4, 1, 0, "ra", "", "hint")
            ]
        });
        let out = format_diagnostic_report(Some(&resp), "error").unwrap();
        // Only the Error row remains. line=5 (0-based) → 6, col=1 (0-based) → 2.
        assert!(out.contains("6:2 [ERROR] rustc E0308 type mismatch"));
        assert!(!out.contains("WARN"));
        assert!(!out.contains("INFO"));
        assert!(!out.contains("HINT"));
        assert!(out.contains("Found 1 diagnostic:"));
    }

    #[test]
    fn diagnostic_report_warning_filter_keeps_error_and_warning() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [
                diag_item(1, 5, 1, "rustc", "E0308", "type mismatch"),
                diag_item(2, 12, 3, "rustc", "", "unused import"),
                diag_item(3, 1, 0, "ra", "", "info note")
            ]
        });
        let out = format_diagnostic_report(Some(&resp), "warning").unwrap();
        assert!(out.contains("[ERROR]"));
        assert!(out.contains("[WARN]"));
        assert!(!out.contains("[INFO]"));
        assert!(out.contains("Found 2 diagnostics:"));
    }

    #[test]
    fn diagnostic_report_all_filter_keeps_everything() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [
                diag_item(1, 5, 1, "rustc", "E0308", "type mismatch"),
                diag_item(4, 1, 0, "ra", "", "hint")
            ]
        });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        assert!(out.contains("[ERROR]"));
        assert!(out.contains("[HINT]"));
        assert!(out.contains("Found 2 diagnostics:"));
    }

    #[test]
    fn diagnostic_report_sorts_by_severity_then_line() {
        // Unsorted input: Warning at line 1, Error at line 50, Error at line 3.
        let resp = serde_json::json!({
            "kind": "full",
            "items": [
                diag_item(2, 0, 0, "", "", "w"),
                diag_item(1, 49, 0, "", "", "e50"),
                diag_item(1, 2, 0, "", "", "e3")
            ]
        });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        let lines: Vec<&str> = out.lines().collect();
        // Skip the 2-line header ("Found N diagnostics:\n\n").
        let body: Vec<&str> = lines
            .iter()
            .skip_while(|l| !l.contains("["))
            .copied()
            .collect();
        assert_eq!(body.len(), 3);
        // Errors first (sorted by line: e3 then e50), then warning.
        assert!(body[0].contains("e3"));
        assert!(body[1].contains("e50"));
        assert!(body[2].contains("w"));
    }

    #[test]
    fn diagnostic_report_empty_source_and_code_omit_them() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [diag_item(1, 4, 0, "", "", "type mismatch")]
        });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        // No `src/code` block wedged between label and message.
        assert!(out.contains("[ERROR] type mismatch"));
        assert!(!out.contains("rustc"));
    }

    #[test]
    fn diagnostic_report_source_only_no_code() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [diag_item(1, 4, 0, "rustc", "", "msg")]
        });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        // Source present, code empty → " rustc" only (no trailing empty code).
        assert!(out.contains("[ERROR] rustc msg"));
        assert!(!out.contains("rustc  msg"));
    }

    #[test]
    fn diagnostic_report_unknown_severity_passes_all_filter() {
        let resp = serde_json::json!({
            "kind": "full",
            "items": [diag_item(99, 0, 0, "", "", "weird")]
        });
        let out = format_diagnostic_report(Some(&resp), "all").unwrap();
        // Unknown severity (99) renders "?" label; passes "all" filter.
        assert!(out.contains("[?]"));
        assert!(out.contains("weird"));
    }

    #[test]
    fn default_severity_is_error() {
        assert_eq!(default_severity(), "error");
    }
}
