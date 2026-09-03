//! Persistent LSP client. Owns a long-lived server child process, drives the
//! JSON-RPC handshake (`initialize` → `initialized`), exposes a typed method
//! per LSP query, and shuts the server down cleanly on [`Drop`].
//!
//! ## Why persistent
//!
//! The legacy `lsp_query` tool spawned a fresh server, ran `initialize`, opened
//! the document, queried, and shut down — **every single call**. For
//! rust-analyzer that's a 5–30 s index warm-up each time. By keeping the child
//! alive across calls we pay the index cost once per session and subsequent
//! queries are sub-100 ms. The client is `Clone` (cheap — it's an `Arc` under
//! the hood) so it can be shared across tool invocations and threads.
//!
//! ## Concurrency model
//!
//! The transport is a single duplex stream, so we serialize writes with a
//! `Mutex` over the stdin handle and pair each request with its response by
//! `id` in a `oneshot` channel. Server-initiated notifications (`window/
//! logMessage`, `textDocument/publishDiagnostics`, `$/progress`) are read off
//! the stream and currently dropped — they would otherwise interleave between
//! our request and its response. A background reader task drains the stream so
//! the read side never blocks a writer.

use crate::detect::{self, LanguageServer};
use crate::protocol::{self, Location, Message, Notification, Position, Request};
use crate::transport;
use dtcloud_code_core::error::{CoreError, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};

/// A persistent LSP client bound to one language. Cheap to clone.
#[derive(Clone)]
pub struct LspClient {
    inner: Arc<Inner>,
}

struct Inner {
    server: LanguageServer,
    root: PathBuf,
    /// Single writer guard. Held only for the duration of a `write_all`.
    stdin: Mutex<tokio::process::ChildStdin>,
    /// Map from request `id` → oneshot sender awaiting its response.
    pending: Mutex<HashMap<u64, oneshot::Sender<serde_json::Value>>>,
    /// 最近一次 publishDiagnostics 推送（URI → items）。rust-analyzer 等服务
    /// 器的 pull 诊断只含 flycheck 结果，native 诊断只有推送——两边都收。
    published_diagnostics: Mutex<HashMap<String, Vec<serde_json::Value>>>,
    /// 收到过推送的 URI（含空数组——空推送代表"分析过且干净"，用于
    /// 区分"真 clean"与"还没算完"）。
    published_uris: Mutex<std::collections::HashSet<String>>,
    next_id: AtomicU64,
    /// True while the server is healthy. Flipped to `false` by the
    /// reader pump on EOF/parse failure and by `request_raw` on write
    /// failures; consulted by pool callers via `LspClient::is_alive`
    /// before reusing a pooled client.
    healthy: AtomicBool,
    _child: Mutex<Child>, // kept so Drop can kill
}

impl LspClient {
    /// Boot a server for `file_path`: detect language from the extension,
    /// locate the project root, verify the binary is on `$PATH`, spawn the
    /// server, and run the `initialize` handshake.
    pub async fn start_for_file(file_path: &str) -> Result<Self> {
        let server = detect::server_for_file(file_path).ok_or_else(|| {
            CoreError::ToolError(format!(
                "no LSP server registered for '{file_path}'. Supported extensions: \
                 .rs, .ts/.tsx/.mts/.cts, .js/.jsx/.mjs/.cjs, .py/.pyi, .go, \
                 .c/.h/.cc/.cpp/.cxx/.hpp/.hxx, .java, .cs, .rb"
            ))
        })?;
        Self::start_with_server(server, Path::new(file_path)).await
    }

    /// Boot with an explicit [`LanguageServer`] spec, locating the project root
    /// by walking up from `anchor` (typically the queried file's directory).
    pub async fn start_with_server(server: LanguageServer, anchor: &Path) -> Result<Self> {
        detect::require_on_path(&server).await?;

        let root = detect::find_project_root(anchor, server.root_markers)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));

        let mut child = Command::new(server.command)
            .args(server.args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                CoreError::ToolError(format!("failed to spawn '{}': {e}", server.command))
            })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::ToolError("LSP child has no stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| CoreError::ToolError("LSP child has no stdout".into()))?;

        let inner = Arc::new(Inner {
            server: server.clone(),
            root: root.clone(),
            stdin: Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            published_diagnostics: Mutex::new(HashMap::new()),
            published_uris: Mutex::new(std::collections::HashSet::new()),
            next_id: AtomicU64::new(1),
            healthy: AtomicBool::new(true),
            _child: Mutex::new(child),
        });

        // Spawn the reader pump. It owns the stdout and dispatches responses.
        // It holds a *Weak* so it doesn't keep `Inner` (and thus the child)
        // alive: when all `LspClient` clones drop, `Inner` drops, the child's
        // `kill_on_drop` fires, the server exits, stdout EOFs, and the reader
        // exits. (A strong Arc here would form a cycle that leaks the server
        // process for the whole process lifetime.)
        let inner_for_reader = Arc::downgrade(&inner);
        tokio::spawn(async move {
            reader_pump(stdout, inner_for_reader).await;
        });

        let client = LspClient { inner };

        // --- LSP handshake ---
        let init_params = serde_json::json!({
            "processId": std::process::id(),
            "rootUri": detect::file_uri(&root.to_string_lossy()),
            "capabilities": client_capabilities(),
            "workspaceFolders": Some([detect::workspace_folder(&root)]),
        });
        let init_result = client.request_raw("initialize", init_params).await?;
        // Server may report its capabilities; we don't currently act on them,
        // but log the server name if present for diagnostics.
        if let Some(name) = init_result
            .get("serverInfo")
            .and_then(|s| s.get("name"))
            .and_then(serde_json::Value::as_str)
        {
            tracing::debug!(server = %name, "LSP initialized");
        }

        client
            .notify(Notification::new("initialized", serde_json::json!({})))
            .await?;

        Ok(client)
    }

    /// The detected language server's short name (e.g. `"rust-analyzer"`).
    #[must_use]
    pub fn server_name(&self) -> &'static str {
        self.inner.server.name
    }

    /// The resolved project root the server was initialized with.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// Is this client still healthy? Flips to `false` once the reader
    /// pump observes EOF (server exited) or a write fails. Pool callers
    /// check this before reusing the entry — an unhealthy client must
    /// be evicted and respawned.
    #[must_use]
    pub fn is_alive(&self) -> bool {
        self.inner.healthy.load(Ordering::Acquire)
    }

    /// Mark this client as dead (idempotent). The next `is_alive()` call
    /// returns `false`. Does NOT actively shut down the child — that's
    /// the pool's job. The `Drop` impl on `Inner` still kills the child
    /// via `kill_on_drop(true)` when the last clone drops.
    pub async fn mark_dead(&self) {
        self.inner.healthy.store(false, Ordering::Release);
    }

    // -------------------------------------------------------------------
    // Query methods — one per LSP request we support.
    // -------------------------------------------------------------------

    /// Open (or re-open) a document in the server. Required before any
    /// textDocument query on a file the server hasn't seen yet. Idempotent —
    /// the server treats a duplicate `didOpen` for the same URI as a refresh.
    pub async fn open_document(&self, file_path: &str) -> Result<()> {
        let text = tokio::fs::read_to_string(file_path)
            .await
            .unwrap_or_default();
        let uri = detect::file_uri(file_path);
        let language_id = detect::language_id(file_path);
        self.notify(Notification::new(
            "textDocument/didOpen",
            serde_json::json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": 1,
                    "text": text,
                }
            }),
        ))
        .await
    }

    /// `textDocument/definition` — go-to-definition. Returns zero or more locations.
    pub async fn definition(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<Location>> {
        let r = self
            .text_document_request(
                "textDocument/definition",
                file_path,
                Position::from_one_based(line, col),
                None,
            )
            .await?;
        Ok(parse_locations(&r))
    }

    /// `textDocument/typeDefinition`.
    pub async fn type_definition(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<Location>> {
        let r = self
            .text_document_request(
                "textDocument/typeDefinition",
                file_path,
                Position::from_one_based(line, col),
                None,
            )
            .await?;
        Ok(parse_locations(&r))
    }

    /// `textDocument/implementation`.
    pub async fn implementation(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<Location>> {
        let r = self
            .text_document_request(
                "textDocument/implementation",
                file_path,
                Position::from_one_based(line, col),
                None,
            )
            .await?;
        Ok(parse_locations(&r))
    }

    /// `textDocument/references` — find all references.
    pub async fn references(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<Location>> {
        let r = self
            .text_document_request(
                "textDocument/references",
                file_path,
                Position::from_one_based(line, col),
                Some(serde_json::json!({ "includeDeclaration": true })),
            )
            .await?;
        Ok(parse_locations(&r))
    }

    /// `textDocument/hover` — type signature / docs at the cursor.
    pub async fn hover(&self, file_path: &str, line: usize, col: usize) -> Result<Option<String>> {
        let r = self
            .text_document_request(
                "textDocument/hover",
                file_path,
                Position::from_one_based(line, col),
                None,
            )
            .await?;
        Ok(r.get("contents").map(extract_hover_text))
    }

    /// `textDocument/documentSymbol` — top-level symbols in a file.
    pub async fn document_symbols(&self, file_path: &str) -> Result<Vec<protocol::DocumentSymbol>> {
        self.open_document(file_path).await?;
        let params = serde_json::json!({
            "textDocument": { "uri": detect::file_uri(file_path) }
        });
        let r = self
            .request_raw("textDocument/documentSymbol", params)
            .await?;
        // The server may return either DocumentSymbol[] (hierarchical) or
        // SymbolInformation[] (flat). Both deserialize into DocumentSymbol
        // (SymbolInformation-specific fields land in our Option fields).
        let symbols: Vec<protocol::DocumentSymbol> = if r.is_array() {
            serde_json::from_value(r)
                .map_err(|e| CoreError::ToolError(format!("documentSymbol parse: {e}")))?
        } else {
            Vec::new()
        };
        Ok(symbols)
    }

    /// `textDocument/didSave`——触发服务器的 flycheck（rust-analyzer 的
    /// check-on-save）。pull 诊断在 RA 上只报 flycheck 结果，不 didSave
    /// 就永远拿不到编译错误。
    pub async fn save_document(&self, file_path: &str) -> Result<()> {
        let uri = detect::file_uri(file_path);
        self.notify(Notification::new(
            "textDocument/didSave",
            serde_json::json!({ "textDocument": { "uri": uri } }),
        ))
        .await
    }

    /// `textDocument/diagnostic`（LSP 3.17 pull 模型）——按文件主动拉诊断。
    ///
    /// 返回 `(items, supported)`：服务器不支持 pull（MethodNotFound 等错误）
    /// 时返回 `(vec![], false)`，调用方给出可读提示（本客户端不缓存
    /// publishDiagnostics 推送——reader pump 只跳过通知）。
    pub async fn diagnostics(&self, file_path: &str) -> Result<(Vec<serde_json::Value>, bool)> {
        self.open_document(file_path).await?;
        // rust-analyzer 的 pull 诊断只含 flycheck（cargo check）结果，
        // native 诊断走 publishDiagnostics 推送——两边都等。
        self.save_document(file_path).await?;
        let uri = detect::file_uri(file_path).to_string();
        let key = normalize_uri_key(&uri);

        // 就绪感知轮询：服务器计算诊断需要时间（冷启动 cargo check 可达
        // 十几秒）。结束条件：pull 或推送缓存非空（有结果）；或该 URI 收到
        // 过推送且当前推送为空（分析完成且确实干净）。超时未就绪返回
        // supported=false，让上层报 "not ready" 而不是误报 clean。
        const WAIT_MS: u64 = 500;
        const MAX_WAIT_MS: u64 = 15_000;
        let mut waited = 0u64;
        loop {
            let pulled = match self
                .request_raw(
                    "textDocument/diagnostic",
                    serde_json::json!({ "textDocument": { "uri": uri } }),
                )
                .await
            {
                Ok(r) => r
                    .get("items")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            if !pulled.is_empty() {
                return Ok((pulled, true));
            }
            let (pushed, seen) = {
                let cache = self.inner.published_diagnostics.lock().await;
                let items = cache.get(&key).cloned().unwrap_or_default();
                let seen = self.inner.published_uris.lock().await.contains(&key);
                (items, seen)
            };
            if !pushed.is_empty() {
                return Ok((pushed, true));
            }
            // 服务器推过空数组且 pull 也空：分析已完成，真干净。
            if seen {
                return Ok((Vec::new(), true));
            }
            if waited >= MAX_WAIT_MS {
                return Ok((Vec::new(), false));
            }
            tokio::time::sleep(std::time::Duration::from_millis(WAIT_MS)).await;
            waited += WAIT_MS;
        }
    }

    /// `workspace/symbol` — project-wide symbol search by (fuzzy) query.
    pub async fn workspace_symbols(&self, query: &str) -> Result<Vec<protocol::SymbolInformation>> {
        let params = serde_json::json!({ "query": query });
        let r = self.request_raw("workspace/symbol", params).await?;
        let symbols: Vec<protocol::SymbolInformation> = if r.is_array() {
            serde_json::from_value(r)
                .map_err(|e| CoreError::ToolError(format!("workspace/symbol parse: {e}")))?
        } else {
            Vec::new()
        };
        Ok(symbols)
    }

    /// `textDocument/prepareCallHierarchy` → `callHierarchy/incomingCalls`.
    /// Returns the *callers* of the symbol at the cursor.
    pub async fn incoming_calls(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<protocol::CallHierarchyItem>> {
        let prepared = self.prepare_call_hierarchy(file_path, line, col).await?;
        let mut out = Vec::new();
        for item in prepared {
            let params = serde_json::json!({ "item": item });
            let r = self
                .request_raw("callHierarchy/incomingCalls", params)
                .await?;
            if let Some(arr) = r.as_array() {
                for call in arr {
                    if let Some(from) = call.get("from") {
                        if let Ok(parsed) = serde_json::from_value::<
                            protocol::CallHierarchyIncomingCall,
                        >(from.clone())
                        {
                            out.push(parsed.from);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// `textDocument/prepareCallHierarchy` → `callHierarchy/outgoingCalls`.
    /// Returns the *callees* of the symbol at the cursor.
    pub async fn outgoing_calls(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<protocol::CallHierarchyItem>> {
        let prepared = self.prepare_call_hierarchy(file_path, line, col).await?;
        let mut out = Vec::new();
        for item in prepared {
            let params = serde_json::json!({ "item": item });
            let r = self
                .request_raw("callHierarchy/outgoingCalls", params)
                .await?;
            if let Some(arr) = r.as_array() {
                for call in arr {
                    if let Some(to) = call.get("to") {
                        if let Ok(parsed) = serde_json::from_value::<
                            protocol::CallHierarchyOutgoingCall,
                        >(to.clone())
                        {
                            out.push(parsed.to);
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    // -------------------------------------------------------------------
    // Internals
    // -------------------------------------------------------------------

    async fn prepare_call_hierarchy(
        &self,
        file_path: &str,
        line: usize,
        col: usize,
    ) -> Result<Vec<serde_json::Value>> {
        self.open_document(file_path).await?;
        let params = serde_json::json!({
            "textDocument": { "uri": detect::file_uri(file_path) },
            "position": Position::from_one_based(line, col),
        });
        let r = self
            .request_raw("textDocument/prepareCallHierarchy", params)
            .await?;
        Ok(r.as_array().cloned().unwrap_or_default())
    }

    /// Shared shape for the position-bearing `textDocument/*` queries.
    async fn text_document_request(
        &self,
        method: &str,
        file_path: &str,
        pos: Position,
        extra: Option<serde_json::Value>,
    ) -> Result<serde_json::Value> {
        self.open_document(file_path).await?;
        let mut params = serde_json::json!({
            "textDocument": { "uri": detect::file_uri(file_path) },
            "position": pos,
        });
        if let Some(e) = extra {
            if let Some(obj) = params.as_object_mut() {
                if let Some(map) = e.as_object() {
                    for (k, v) in map {
                        obj.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        self.request_raw(method, params).await
    }

    /// Send a request and await its `result` field. Notifications are skipped
    /// automatically by the reader pump.
    async fn request_raw(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.inner.pending.lock().await;
            pending.insert(id, tx);
        }

        let req = Request::new(id, method, params);
        let value = serde_json::to_value(&req)
            .map_err(|e| CoreError::ToolError(format!("LSP serialize request: {e}")))?;

        {
            let mut stdin = self.inner.stdin.lock().await;
            if let Err(e) = transport::write_message(&mut *stdin, &value).await {
                // Write failure: child stdin is gone, every subsequent
                // call would also fail. Mark unhealthy so the pool evicts.
                self.inner.healthy.store(false, Ordering::Release);
                return Err(e);
            }
        }

        // Drive the reader pump to completion while waiting for our slot.
        let response =
            tokio::time::timeout(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS), rx)
                .await
                .map_err(|_| {
                    // The reader is responsible for cleaning up the slot on EOF;
                    // for a timeout we drop the sender ourselves.
                    if let Ok(mut pending) = self.inner.pending.try_lock() {
                        pending.remove(&id);
                    }
                    CoreError::ToolError(format!(
                        "LSP request '{method}' (id={id}) timed out after {REQUEST_TIMEOUT_SECS}s"
                    ))
                })?
                .map_err(|_| {
                    CoreError::ToolError(format!(
                        "LSP reader dropped response channel for '{method}' (id={id})"
                    ))
                })?;

        // The reader returns either the `result` field on success, or an error
        // object on failure. `request_raw`'s contract is to return `result`.
        if let Some(err_obj) = response.get("__error") {
            return Err(CoreError::ToolError(format!(
                "LSP server error on '{method}': {err_obj}"
            )));
        }
        Ok(response)
    }

    /// Fire-and-forget notification. Awaited inline (locks the shared stdin and
    /// writes before returning) so that a subsequent `request_raw` is
    /// guaranteed to reach the server *after* this notification — e.g. the
    /// `definition` request always follows `initialized` / `didOpen`. The
    /// previous fire-and-forget `spawn` could reorder these and break queries.
    async fn notify(&self, n: Notification) -> Result<()> {
        let n_value = serde_json::to_value(&n)
            .map_err(|e| CoreError::ToolError(format!("LSP serialize notification: {e}")))?;
        let mut stdin = self.inner.stdin.lock().await;
        transport::write_message(&mut *stdin, &n_value).await?;
        Ok(())
    }

    /// Politely shut the server down (`shutdown` → `exit`). Best-effort.
    pub async fn shutdown(&self) {
        let _ = self.request_raw("shutdown", serde_json::json!(null)).await;
        let _ = self
            .notify(Notification::new("exit", serde_json::json!(null)))
            .await;
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        // `kill_on_drop(true)` on the child does the heavy lifting; nothing
        // more to do synchronously here.
    }
}

/// Per-request timeout. rust-analyzer's first query after a cold start can take
/// tens of seconds on a large crate graph, so we are generous.
const REQUEST_TIMEOUT_SECS: u64 = 60;

/// Background reader: reads messages off stdout and routes them.
async fn reader_pump<R>(stdout: R, inner: std::sync::Weak<Inner>)
where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut reader = stdout;
    let mut buf = Vec::with_capacity(8192);

    loop {
        // Read raw bytes incrementally; transport works off a slice.
        let mut chunk = [0u8; 4096];
        let n = match reader.read(&mut chunk).await {
            Ok(0) => {
                // Server stdout closed: server is gone. Mark the inner
                // unhealthy so the pool evicts on next get_or_start.
                if let Some(inner) = inner.upgrade() {
                    inner.healthy.store(false, Ordering::Release);
                }
                break;
            }
            Ok(n) => n,
            Err(e) => {
                tracing::debug!(error = %e, "LSP stdout read error");
                if let Some(inner) = inner.upgrade() {
                    inner.healthy.store(false, Ordering::Release);
                }
                break;
            }
        };
        buf.extend_from_slice(&chunk[..n]);

        // Consume as many complete messages as are buffered.
        loop {
            match take_one_message(&buf) {
                Ok(Some((msg, consumed))) => {
                    buf.drain(..consumed);
                    // Upgrade per message: if all LspClient clones are gone,
                    // Inner has dropped — stop draining.
                    let Some(inner) = inner.upgrade() else { return };
                    dispatch(&inner, msg).await;
                }
                Ok(None) => break, // need more bytes
                Err(e) => {
                    tracing::warn!(error = %e, "LSP framing error; dropping buffer");
                    buf.clear();
                    break;
                }
            }
        }
    }

    // Stream closed — fail every still-pending request so callers don't hang.
    if let Some(inner) = inner.upgrade() {
        let mut pending = inner.pending.lock().await;
        pending.clear();
    }
}

/// Dispatch one inbound message: responses go to the waiting request; server
/// notifications are logged at debug and otherwise dropped.
/// 归一化 file URI 作缓存 key：服务器与 file_uri() 的形态可能不同
/// （`file:///c:/...` vs `file://C:/...`）——统一去协议头、小写盘符、
/// 单一正斜杠后比较。
fn normalize_uri_key(uri: &str) -> String {
    let path = uri
        .strip_prefix("file:///")
        .or_else(|| uri.strip_prefix("file://"))
        .or_else(|| uri.strip_prefix("file:"))
        .unwrap_or(uri);
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for c in path.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' {
            if prev_slash {
                continue;
            }
            prev_slash = true;
        } else {
            prev_slash = false;
        }
        // 盘符（单字母后跟 ':'）小写。
        if c == ':' && out.len() == 1 {
            out.make_ascii_lowercase();
        }
        out.push(c);
    }
    out
}

async fn dispatch(inner: &Inner, msg: Message) {
    match msg {
        Message::Response { id, result, error } => {
            let mut pending = inner.pending.lock().await;
            if let Some(tx) = pending.remove(&id) {
                let payload = if let Some(err) = error {
                    serde_json::json!({ "__error": err })
                } else {
                    result
                };
                let _ = tx.send(payload);
            }
        }
        Message::Notification { method, params } => {
            if method == "textDocument/publishDiagnostics" {
                // 缓存最近一拨推送（含空数组——清零语义）。
                let uri = params
                    .get("uri")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let items = params
                    .get("diagnostics")
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default();
                if !uri.is_empty() {
                    let key = normalize_uri_key(&uri);
                    let mut seen = inner.published_uris.lock().await;
                    seen.insert(key.clone());
                    drop(seen);
                    let mut cache = inner.published_diagnostics.lock().await;
                    cache.insert(key, items);
                }
            } else {
                tracing::debug!(%method, "LSP notification (ignored)");
            }
        }
    }
}

/// Parse the next message out of `buf` using Content-Length framing, without
/// consuming. Returns `Ok(Some((msg, bytes_consumed)))` if a full message is
/// available, `Ok(None)` if more bytes are needed, or `Err` on a framing error.
fn take_one_message(buf: &[u8]) -> Result<Option<(Message, usize)>> {
    // Find the header terminator (\r\n\r\n).
    let header_end = match find_subslice(buf, b"\r\n\r\n") {
        Some(i) => i,
        None => return Ok(None),
    };
    let header_bytes = &buf[..header_end];
    let header_str = std::str::from_utf8(header_bytes)
        .map_err(|e| CoreError::ToolError(format!("LSP header not UTF-8: {e}")))?;

    let mut content_length: Option<usize> = None;
    for line in header_str.split("\r\n") {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("Content-Length") {
                let v_trim = v.trim();
                if v_trim.len() <= 16 {
                    content_length = v_trim.parse::<usize>().ok();
                }
            }
        }
    }
    let n = content_length
        .ok_or_else(|| CoreError::ToolError("LSP header block had no Content-Length".into()))?;

    let body_start = header_end + 4; // skip \r\n\r\n
    let total = body_start + n;
    if buf.len() < total {
        return Ok(None); // need more bytes
    }

    let body = &buf[body_start..total];
    let msg: Message = serde_json::from_slice(body)
        .map_err(|e| CoreError::ToolError(format!("LSP parse body: {e}")))?;
    Ok(Some((msg, total)))
}

/// `&[u8]::windows(4).position(...)` without the iterator allocation.
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Parse an LSP `Location | Location[] | Location[][] | null` result into a
/// flat `Vec<Location>`. The spec allows several shapes for definition/
/// references queries.
fn parse_locations(result: &serde_json::Value) -> Vec<Location> {
    let mut out = Vec::new();
    match result {
        serde_json::Value::Null => {}
        serde_json::Value::Array(arr) => {
            for v in arr {
                if let Ok(loc) = serde_json::from_value::<Location>(v.clone()) {
                    out.push(loc);
                } else if let Some(inner) = v.as_array() {
                    // Nested array shape (Location[][]).
                    for v2 in inner {
                        if let Ok(loc) = serde_json::from_value::<Location>(v2.clone()) {
                            out.push(loc);
                        }
                    }
                }
            }
        }
        serde_json::Value::Object(_) => {
            if let Ok(loc) = serde_json::from_value::<Location>(result.clone()) {
                out.push(loc);
            }
        }
        _ => {}
    }
    out
}

/// Extract human-readable text from any of the three hover `contents` shapes
/// the spec permits: `string`, `MarkedString | MarkedString[]`, or
/// `MarkupContent`.
fn extract_hover_text(contents: &serde_json::Value) -> String {
    if let Some(s) = contents.as_str() {
        return s.to_string();
    }
    if let Some(arr) = contents.as_array() {
        let mut parts = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str() {
                parts.push(s.to_string());
            } else if let Some(obj) = item.as_object() {
                if let (Some(lang), Some(value)) = (
                    obj.get("language").and_then(|v| v.as_str()),
                    obj.get("value").and_then(|v| v.as_str()),
                ) {
                    parts.push(format!("```{lang}\n{value}\n```"));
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

/// The client capabilities we advertise. We keep these modest on purpose —
/// declaring support for features we then ignore just bloats the handshake.
fn client_capabilities() -> serde_json::Value {
    serde_json::json!({
        "textDocument": {
            "definition": { "linkSupport": false },
            "typeDefinition": { "linkSupport": false },
            "implementation": { "linkSupport": false },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "callHierarchy": { "dynamicRegistration": false },
            "synchronization": { "didSave": true },
            "diagnostic": { "dynamicRegistration": false }
        },
        "workspace": {
            "symbol": {},
            "workspaceFolders": true
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_locations_handles_array() {
        let v = serde_json::json!([
            { "uri": "file:///a.rs", "range": {
                "start": { "line": 0, "character": 0 },
                "end":   { "line": 0, "character": 1 } } },
            { "uri": "file:///b.rs", "range": {
                "start": { "line": 5, "character": 3 },
                "end":   { "line": 5, "character": 4 } } }
        ]);
        let locs = parse_locations(&v);
        assert_eq!(locs.len(), 2);
        assert_eq!(locs[0].uri, "file:///a.rs");
        assert_eq!(locs[0].display(), "/a.rs:1:1");
        assert_eq!(locs[1].display(), "/b.rs:6:4");
    }

    #[test]
    fn parse_locations_handles_single_object() {
        let v = serde_json::json!({
            "uri": "file:///x.rs",
            "range": {
                "start": { "line": 9, "character": 8 },
                "end":   { "line": 9, "character": 9 } } });
        let locs = parse_locations(&v);
        assert_eq!(loc_0_display(&locs), "/x.rs:10:9");
    }

    #[test]
    fn parse_locations_handles_nested_array() {
        // The (rare) Location[][] shape some servers emit for definition chains.
        let v = serde_json::json!([
            [ { "uri": "file:///a.rs", "range": {
                "start": { "line": 0, "character": 0 },
                "end":   { "line": 0, "character": 1 } } } ],
            [ { "uri": "file:///b.rs", "range": {
                "start": { "line": 1, "character": 1 },
                "end":   { "line": 1, "character": 2 } } } ]
        ]);
        let locs = parse_locations(&v);
        assert_eq!(locs.len(), 2);
    }

    #[test]
    fn parse_locations_handles_null() {
        let locs = parse_locations(&serde_json::Value::Null);
        assert!(locs.is_empty());
    }

    #[test]
    fn parse_locations_ignores_garbage() {
        let locs = parse_locations(&serde_json::json!([{ "nope": true }, 7, "x"]));
        assert!(locs.is_empty());
    }

    #[test]
    fn extract_hover_string() {
        let s = extract_hover_text(&serde_json::json!("just a string"));
        assert_eq!(s, "just a string");
    }

    #[test]
    fn extract_hover_marked_string_array() {
        let v = serde_json::json!([
            "intro line",
            { "language": "rust", "value": "fn foo() {}" }
        ]);
        let s = extract_hover_text(&v);
        assert!(s.contains("intro line"));
        assert!(s.contains("```rust"));
        assert!(s.contains("fn foo() {}"));
    }

    #[test]
    fn extract_hover_markup_content() {
        let v = serde_json::json!({ "kind": "markdown", "value": "# Title\nbody" });
        let s = extract_hover_text(&v);
        assert!(s.contains("```markdown"));
        assert!(s.contains("# Title"));
    }

    #[test]
    fn extract_hover_garbage_fallback() {
        let v = serde_json::json!(42);
        let s = extract_hover_text(&v);
        assert!(s.contains("42"));
    }

    #[test]
    fn find_subslice_basic() {
        assert_eq!(find_subslice(b"abc\r\n\r\ndef", b"\r\n\r\n"), Some(3));
        assert_eq!(find_subslice(b"abcdef", b"\r\n\r\n"), None);
        assert_eq!(find_subslice(b"", b"\r\n\r\n"), None);
    }

    #[test]
    fn take_one_message_partial_returns_none() {
        // Header only, no terminator yet.
        let buf = b"Content-Length: 5\r\n";
        assert!(take_one_message(buf).unwrap().is_none());
    }

    #[test]
    fn take_one_message_header_only_no_body() {
        let buf = b"Content-Length: 5\r\n\r\n";
        assert!(take_one_message(buf).unwrap().is_none());
    }

    #[test]
    fn take_one_message_complete() {
        let body = r#"{"id":1,"result":null}"#;
        let mut buf = Vec::new();
        buf.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        buf.extend_from_slice(body.as_bytes());
        let (msg, consumed) = take_one_message(&buf).unwrap().expect("complete message");
        assert_eq!(consumed, buf.len());
        match msg {
            Message::Response { id, .. } => assert_eq!(id, 1),
            _ => panic!("expected Response"),
        }
    }

    #[test]
    fn take_one_message_consumes_only_its_own_bytes() {
        // Two messages back-to-back; only the first should be consumed.
        let b1 = r#"{"id":1,"result":null}"#;
        let b2 = r#"{"id":2,"result":null}"#;
        let mut buf = Vec::new();
        buf.extend_from_slice(format!("Content-Length: {}\r\n\r\n{}", b1.len(), b1).as_bytes());
        buf.extend_from_slice(format!("Content-Length: {}\r\n\r\n{}", b2.len(), b2).as_bytes());
        let (msg, consumed) = take_one_message(&buf).unwrap().expect("first");
        match msg {
            Message::Response { id, .. } => assert_eq!(id, 1),
            _ => panic!(),
        }
        // After consuming `consumed` bytes, the remainder should still parse.
        let (_, consumed2) = take_one_message(&buf[consumed..]).unwrap().expect("second");
        assert_eq!(consumed + consumed2, buf.len());
    }

    #[test]
    fn take_one_message_missing_content_length_errors() {
        let buf = b"Content-Type: x\r\n\r\nabc";
        assert!(take_one_message(buf).is_err());
    }

    // helper to avoid indexing-into-indexing noise
    fn loc_0_display(locs: &[Location]) -> String {
        locs[0].display()
    }
}
