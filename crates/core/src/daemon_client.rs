//! daemon IPC 客户端（Batch 7.2 M4，RFC §3.1「IPC 客户端放 crates/core
//! （Rust，供 Tauri command 复用）」）。
//!
//! 从 crates/cli 下沉的三块：
//! 1. **客户端传输**：named pipe / UDS 上发 HTTP/1.1——`already_running`
//!    探测、`request` 整读（控制面）、`connect_write` 流式（SSE 无
//!    Content-Length）。服务端（Listener/bind/accept）留在 cli 的
//!    daemon.rs——只有 CLI 进程当 daemon。
//! 2. **HTTP 工具**：`read_full_response`（Content-Length 整读）、
//!    `parse_control_response`（(status, body) 切分）。
//! 3. **SSE 解析与 [`AttachClient`]**（M3 attach 的传输核心）：chunked
//!    解码 + SSE 帧解析（axum 0.8 真实线格式 LF-only，CRLF 兼容）+ 事件
//!    映射。桌面端 Tauri command 与 CLI attach REPL 共用同一实现。
//!
//! 权限边界不变：IPC 面（pipe DACL / UDS 0700）即信任边界，客户端无凭据。

use tokio::io::AsyncReadExt;

#[cfg(windows)]
/// Windows named pipe 名（D1：首个实例以 first_pipe_instance 独占创建，
/// 创建权即单实例锁）。服务端（cli daemon.rs）与客户端共用。
pub const PIPE_NAME: &str = r"\\.\pipe\dtcloud-code-daemon";

#[cfg(unix)]
/// Unix socket 路径（D1：`$XDG_RUNTIME_DIR` 优先，回退数据目录；
/// bind 即锁，陈旧 socket 连接失败后清理重绑）。服务端与客户端共用。
pub fn daemon_sock_path() -> std::path::PathBuf {
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            let dir = std::path::Path::new(&runtime).join("dtcloud-code");
            let _ = std::fs::create_dir_all(&dir);
            return dir.join("daemon.sock");
        }
    }
    crate::util::dtcloud_data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
        .join("daemon.sock")
}

/// 客户端侧：把响应字节切成 (status, body)。
pub fn parse_control_response(raw: &[u8]) -> Option<(u16, String)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status_line = head.lines().next()?;
    let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, body.to_string()))
}

/// 返回 (体起始偏移, Content-Length)。头部未完整时 None。
fn split_http_response(buf: &[u8]) -> Option<(usize, usize)> {
    let pos = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&buf[..pos]).ok()?;
    let mut content_length = 0usize;
    for line in head.split("\r\n") {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim().eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().ok()?;
            }
        }
    }
    Some((pos + 4, content_length))
}

/// 按「头部 + Content-Length」读完整响应。axum 默认 keep-alive，读到 EOF
/// 的方式会永远挂起；EOF（对端半关闭）作为兼容路径保留。
pub async fn read_full_response<S>(conn: &mut S) -> std::io::Result<Vec<u8>>
where
    S: tokio::io::AsyncRead + Unpin,
{
    /// 单响应防呆上限（M1b 原语义，随函数下沉）。
    const MAX_RESPONSE_BYTES: usize = 256 * 1024;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let (body_start, body_len) = loop {
        let n = conn.read(&mut chunk).await?;
        if n == 0 {
            return Ok(buf);
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(split) = split_http_response(&buf) {
            break split;
        }
        if buf.len() > MAX_RESPONSE_BYTES {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "daemon response too large",
            ));
        }
    };
    while buf.len() < body_start + body_len {
        let n = conn.read(&mut chunk).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Ok(buf)
}

#[cfg(windows)]
pub mod transport {
    //! Windows named pipe 客户端。服务端（Listener）在 cli daemon.rs。
    use super::PIPE_NAME;
    use tokio::io::AsyncWriteExt;

    /// 客户端连接重试：吸收 ERROR_PIPE_BUSY / 实例换手窗口（M1b 收紧——
    /// 把一切 open 失败都当「未运行」，会把忙碌的运行中实例误判为已停止）。
    /// 仅 Windows 语义（named pipe 有 busy/换手窗口；UDS 连接即时成败，
    /// Unix transport 无需重试），故收在本模块，避免 Unix 构建下死代码。
    const CONNECT_RETRY_ATTEMPTS: u32 = 40;
    const CONNECT_RETRY_MS: u64 = 50;

    /// ERROR_PIPE_BUSY(231)：实例存在但全部被占用 ⇒ daemon 在运行。
    fn is_pipe_busy(err: &std::io::Error) -> bool {
        err.raw_os_error() == Some(231)
    }

    /// 单实例探测：pipe 可连（或忙）⇒ 已有实例；FILE_NOT_FOUND 允许短暂
    /// 重试以吸收首个实例的创建窗口，其余错误视为未运行。
    pub async fn already_running() -> bool {
        for attempt in 0..CONNECT_RETRY_ATTEMPTS {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(PIPE_NAME) {
                Ok(_) => return true,
                Err(e) if is_pipe_busy(&e) => return true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if attempt + 1 == CONNECT_RETRY_ATTEMPTS {
                        return false;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(CONNECT_RETRY_MS)).await;
                }
                Err(_) => return false,
            }
        }
        false
    }

    pub(crate) async fn open_client(
        pipe: &str,
    ) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        let mut last: Option<std::io::Error> = None;
        for _ in 0..CONNECT_RETRY_ATTEMPTS {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(pipe) {
                Ok(conn) => return Ok(conn),
                Err(e) if is_pipe_busy(&e) => {
                    last = Some(e);
                    tokio::time::sleep(std::time::Duration::from_millis(CONNECT_RETRY_MS)).await;
                }
                // FILE_NOT_FOUND：实例换手（旧实例断开、新实例尚未就位）的
                // 瞬态窗口——与 already_running 同一收紧逻辑，短暂重试吸收。
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    last = Some(e);
                    tokio::time::sleep(std::time::Duration::from_millis(CONNECT_RETRY_MS)).await;
                }
                Err(e) => return Err(e),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("named pipe busy")))
    }

    /// 控制面客户端：连 pipe、发请求、按 Content-Length 读完整响应。
    pub async fn request_on(pipe: &str, raw_request: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut conn = open_client(pipe).await?;
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        super::read_full_response(&mut conn).await
    }

    pub async fn request(raw_request: &[u8]) -> std::io::Result<Vec<u8>> {
        request_on(PIPE_NAME, raw_request).await
    }

    /// 流式客户端（attach/SSE 用）：连 pipe、发请求，把连接交回调用方增量读
    /// 响应体——SSE 无 Content-Length，控制面的整读不适用。连接复用
    /// `open_client` 的 ERROR_PIPE_BUSY 重试。
    pub async fn connect_write(
        raw_request: &[u8],
    ) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
        let mut conn = open_client(PIPE_NAME).await?;
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        Ok(conn)
    }
}

#[cfg(unix)]
pub mod transport {
    //! Unix domain socket 客户端。服务端（Listener）在 cli daemon.rs。
    use super::daemon_sock_path;
    use tokio::io::AsyncWriteExt;

    /// 单实例探测：socket 可连 ⇒ 已有实例。
    pub async fn already_running() -> bool {
        let path = daemon_sock_path();
        if !path.exists() {
            return false;
        }
        tokio::net::UnixStream::connect(&path).await.is_ok()
    }

    /// 控制面客户端：连 UDS、发请求、按 Content-Length 读完整响应。
    pub async fn request_on(
        path: &std::path::Path,
        raw_request: &[u8],
    ) -> std::io::Result<Vec<u8>> {
        let mut conn = tokio::net::UnixStream::connect(path).await?;
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        super::read_full_response(&mut conn).await
    }

    pub async fn request(raw_request: &[u8]) -> std::io::Result<Vec<u8>> {
        request_on(&daemon_sock_path(), raw_request).await
    }

    /// 流式客户端（attach/SSE 用）：连 socket、发请求，把连接交回调用方
    /// 增量读响应体（SSE 无 Content-Length，控制面的整读不适用）。
    pub async fn connect_write(raw_request: &[u8]) -> std::io::Result<tokio::net::UnixStream> {
        let mut conn = tokio::net::UnixStream::connect(daemon_sock_path()).await?;
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        Ok(conn)
    }
}

/// 组装原始 HTTP/1.1 请求（chunked 由服务端负责，客户端声明
/// Content-Length + Connection: close 让 axum 在 body 结束后关闭连接）。
pub fn http_request(
    method: &str,
    path: &str,
    body: Option<&str>,
    headers: &[(&str, &str)],
) -> String {
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: dtcode-daemon\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    match body {
        Some(b) => {
            req.push_str("Content-Type: application/json\r\n");
            req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        None => {
            req.push_str("Content-Length: 0\r\n");
        }
    }
    // Connection: close —— SSE 读到对端关闭即视为流结束；带 body 的请求也
    // 如此声明（daemon 侧 turn 结束会自然关流，关闭语义一致）。
    req.push_str("Connection: close\r\n\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    req
}

/// daemon 未运行时 attach 入口直接失败的统一错误。
pub fn daemon_required_error() -> anyhow::Error {
    anyhow::anyhow!(
        "daemon not running: attach 模式需要常驻 daemon，请先运行 `dtcode daemon start`"
    )
}

/// 解析后的事件（与 serve 的 SSE 线格式一一对应）。
#[derive(Debug, Clone, PartialEq)]
pub enum AttachEvent {
    TextDelta(String),
    ReasoningDelta(String),
    ToolCall {
        name: String,
        id: String,
        arguments: String,
    },
    ToolResult {
        name: String,
        id: String,
        result: String,
        success: bool,
    },
    TurnSummary(serde_json::Value),
    Failover {
        from: String,
        to: String,
        reason: String,
    },
    Routed {
        to: String,
        tier: String,
        gate: bool,
    },
    /// 协调器阶段切换标记（plan / execute），与 `StreamEvent::Phase` 同源。
    Phase {
        phase: String,
    },
    Done,
    Error(String),
}

/// 一个 SSE 帧（event 名 + data 文本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseFrame {
    pub event: String,
    pub data: String,
}

/// attach 客户端。无状态——所有方法即发即用（会话 id 由调用方持有）。
/// CLI attach REPL 与 Desktop Tauri command 共用（M4）。
#[derive(Debug, Clone, Copy, Default)]
pub struct AttachClient;

impl AttachClient {
    /// daemon 是否在运行（薄封装，attach 模式入口判定用）。
    pub async fn daemon_running(&self) -> bool {
        transport::already_running().await
    }

    /// 非流式 JSON 请求（/api/session/new、/daemon/bg* 等）。
    pub async fn request_json(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> anyhow::Result<(u16, serde_json::Value)> {
        self.request_json_with_headers(method, path, body, &[])
            .await
    }

    /// 带 header 的非流式 JSON 请求（/api/chat/cancel、/api/chat/clear 用
    /// `x-session-id` 头传会话，serve.rs `require_session_id` 契约）。
    pub async fn request_json_with_headers(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
        headers: &[(&str, &str)],
    ) -> anyhow::Result<(u16, serde_json::Value)> {
        if !transport::already_running().await {
            return Err(daemon_required_error());
        }
        let raw = http_request(method, path, body, headers);
        let resp = transport::request(raw.as_bytes()).await?;
        let (code, body) =
            parse_control_response(&resp).ok_or_else(|| anyhow::anyhow!("bad daemon response"))?;
        let value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
        Ok((code, value))
    }

    /// 发起一次 turn（POST /api/chat/stream）并把 SSE 事件泵进 receiver。
    /// 连接关闭（turn 结束/abort）或显式 drop receiver 即停止读取。
    pub async fn stream_turn(
        &self,
        session_id: &str,
        message: &str,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<AttachEvent>> {
        if !transport::already_running().await {
            return Err(daemon_required_error());
        }
        let body = serde_json::json!({ "message": message }).to_string();
        let raw = http_request(
            "POST",
            "/api/chat/stream",
            Some(&body),
            &[("x-session-id", session_id)],
        );
        let reader = transport::connect_write(raw.as_bytes()).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            pump_sse(reader, tx).await;
        });
        Ok(rx)
    }

    /// 就地重新生成最后一轮（POST /api/chat/regenerate），事件泵进
    /// receiver，与 [`Self::stream_turn`] 同形。
    pub async fn regenerate_turn(
        &self,
        session_id: &str,
    ) -> anyhow::Result<tokio::sync::mpsc::Receiver<AttachEvent>> {
        if !transport::already_running().await {
            return Err(daemon_required_error());
        }
        let raw = http_request(
            "POST",
            "/api/chat/regenerate",
            Some("{}"),
            &[("x-session-id", session_id)],
        );
        let reader = transport::connect_write(raw.as_bytes()).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            pump_sse(reader, tx).await;
        });
        Ok(rx)
    }

    /// 新建会话（daemon 侧 SessionManager）→ session_id。
    pub async fn new_session(&self) -> anyhow::Result<String> {
        let (code, v) = self.request_json("POST", "/api/session/new", None).await?;
        if code != 200 {
            anyhow::bail!("session/new failed ({code})");
        }
        v.get("session_id")
            .and_then(|s| s.as_str())
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("session/new response missing session_id"))
    }

    /// 取消当前 turn（daemon 侧 abort，同 WebUI cancel 语义；会话经
    /// `x-session-id` 头传递）。
    pub async fn cancel_turn(&self, session_id: &str) -> anyhow::Result<()> {
        let (code, _) = self
            .request_json_with_headers(
                "POST",
                "/api/chat/cancel",
                None,
                &[("x-session-id", session_id)],
            )
            .await?;
        if code != 200 {
            anyhow::bail!("chat/cancel failed ({code})");
        }
        Ok(())
    }

    /// 清空当前会话历史（daemon 侧 clear）。
    pub async fn clear_session(&self, session_id: &str) -> anyhow::Result<()> {
        let (code, _) = self
            .request_json_with_headers(
                "POST",
                "/api/chat/clear",
                None,
                &[("x-session-id", session_id)],
            )
            .await?;
        if code != 200 {
            anyhow::bail!("chat/clear failed ({code})");
        }
        Ok(())
    }

    /// /bg list（daemon 侧）。
    pub async fn bg_list(&self) -> anyhow::Result<Vec<(usize, String, String, Option<String>)>> {
        let (code, v) = self.request_json("GET", "/daemon/bg", None).await?;
        if code != 200 {
            anyhow::bail!("bg list failed ({code})");
        }
        let mut out = Vec::new();
        if let Some(rows) = v.get("backgrounds").and_then(|b| b.as_array()) {
            for row in rows {
                let id = row.get("id").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                let prompt = row
                    .get("prompt")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string();
                let status = row
                    .get("status")
                    .and_then(|x| x.as_str())
                    .unwrap_or("?")
                    .to_string();
                let error = row
                    .get("error")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                out.push((id, prompt, status, error));
            }
        }
        Ok(out)
    }

    /// /bg spawn（daemon 侧）。满槽返回 Err。
    pub async fn bg_spawn(&self, prompt: &str) -> anyhow::Result<usize> {
        let body = serde_json::json!({ "prompt": prompt }).to_string();
        let (code, v) = self.request_json("POST", "/daemon/bg", Some(&body)).await?;
        if code != 200 {
            let msg = v
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("unknown error");
            anyhow::bail!("bg spawn failed ({code}): {msg}");
        }
        Ok(v.get("id").and_then(|i| i.as_u64()).unwrap_or(0) as usize)
    }

    /// /bg cancel（daemon 侧协作取消；drop 亦隐含 cancel）。
    pub async fn bg_cancel(&self, id: usize) -> anyhow::Result<bool> {
        let (code, v) = self
            .request_json("POST", &format!("/daemon/bg/{id}/cancel"), None)
            .await?;
        if code != 200 {
            anyhow::bail!("bg cancel failed ({code})");
        }
        Ok(v.get("cancelled")
            .and_then(|c| c.as_bool())
            .unwrap_or(false))
    }

    /// /bg drop。
    pub async fn bg_drop(&self, id: usize) -> anyhow::Result<bool> {
        let (code, v) = self
            .request_json("DELETE", &format!("/daemon/bg/{id}"), None)
            .await?;
        if code != 200 {
            anyhow::bail!("bg drop failed ({code})");
        }
        Ok(v.get("dropped").and_then(|d| d.as_bool()).unwrap_or(false))
    }
}

/// 把 SSE 流泵成 [`AttachEvent`]：读完整响应头（校验状态行与
/// Content-Type）→ chunked 解码（保留未完整尾部）→ SSE 帧解析。连接关闭
/// （turn 结束/被 abort）即返回。非 200/非 event-stream 的响应（drain
/// gate 503、会话未命中 404 等 JSON 错误）投递 [`AttachEvent::Error`]，
/// 不静默渲染成空 turn（评审 M2）。
async fn pump_sse(
    reader: impl tokio::io::AsyncRead + Unpin + Send + 'static,
    tx: tokio::sync::mpsc::Sender<AttachEvent>,
) {
    let mut reader = reader;
    let mut raw: Vec<u8> = Vec::new();
    let mut body: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    // 1) 读到头部结束。
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => return, // 连接未建立完整响应即关闭
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(_) => return,
        }
        if find_header_end(&raw).is_some() {
            break;
        }
        if raw.len() > 1024 * 1024 {
            return; // 头部异常膨胀，防呆
        }
    }
    let header_end = find_header_end(&raw).unwrap_or(raw.len());
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
    raw.drain(..header_end);
    // 2) 状态行 + Content-Type 校验：错误响应转 Error 事件而非静默。
    let status = headers
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    let is_sse = headers
        .to_ascii_lowercase()
        .contains("content-type: text/event-stream");
    if status != 200 || !is_sse {
        let snippet = String::from_utf8_lossy(&raw)
            .chars()
            .take(300)
            .collect::<String>();
        let _ = tx
            .send(AttachEvent::Error(format!(
                "daemon 返回 HTTP {status}（非 SSE 流）：{snippet}"
            )))
            .await;
        return;
    }
    // 3) 持续：chunked 解码（只消费完整 chunk，尾部保留）→ SSE 帧抽取。
    loop {
        let (payload, consumed) = decode_chunked(&raw);
        raw.drain(..consumed);
        body.extend_from_slice(&payload);
        for frame in drain_sse_frames(&mut body) {
            if let Some(event) = parse_frame(&frame) {
                if tx.send(event).await.is_err() {
                    return; // 调用方已放弃（turn 被打断）
                }
            }
        }
        match reader.read(&mut chunk).await {
            Ok(0) => {
                // 对端半关闭：最后冲刷一次未解码字节与未成帧载荷。
                let (payload, _) = decode_chunked(&raw);
                body.extend_from_slice(&payload);
                for frame in drain_sse_frames(&mut body) {
                    if let Some(event) = parse_frame(&frame) {
                        let _ = tx.send(event).await;
                    }
                }
                return;
            }
            Ok(n) => {
                raw.extend_from_slice(&chunk[..n]);
                if body.len() + raw.len() > 32 * 1024 * 1024 {
                    return; // 单 turn 防呆上限
                }
            }
            Err(_) => return,
        }
    }
}

/// 找 "\r\n\r\n"（响应头结束）。
fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

/// 最小 chunked 解码：剥离 chunk-size 行与终止块，返回 (载荷, 消费字节数)。
/// 未完整的 chunk 保留在 input 中（consumed 停在最后完整 chunk 处），由调用
/// 方在更多数据到达后重试。size 行非 hex（非 chunked/identity）时原样透传。
fn decode_chunked(input: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut rest = input;
    loop {
        // 找 chunk-size 行结束。
        let Some(line_end) = find_crlf(rest) else {
            break;
        };
        let size_line = String::from_utf8_lossy(&rest[..line_end]);
        let size_str = size_line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_str, 16) else {
            // 非 chunked（如 identity）——原样透传全部字节（含未读部分）。
            return (input.to_vec(), input.len());
        };
        if size == 0 {
            break; // 终止块。
        }
        let data_start = line_end + 2;
        if rest.len() < data_start + size + 2 {
            break; // chunk 未完整，等待更多数据。
        }
        out.extend_from_slice(&rest[data_start..data_start + size]);
        rest = &rest[data_start + size + 2..];
    }
    (out, input.len() - rest.len())
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

/// 从缓冲里抽取完整 SSE 帧，返回并消费已成帧的字节。
///
/// 帧尾兼容两种终结符：`\n\n`（axum 0.8 的 sse::Event 实际只写 LF——评审
/// M1：field 后单 `\n`、finalize 再补 `\n`，全流无 `\r\n\r\n`）与
/// `\r\n\r\n`（标准 CRLF 服务器/测试自拟输入）。取先出现者。行解析统一
/// 按 `\n` 切并去除行尾 `\r`，两种来源都归一。
fn drain_sse_frames(body: &mut Vec<u8>) -> Vec<SseFrame> {
    let mut frames = Vec::new();
    loop {
        let Some(frame_end) = find_frame_end(body) else {
            break;
        };
        let frame_bytes = body[..frame_end].to_vec();
        body.drain(..frame_end);
        let mut event = String::new();
        let mut data_lines: Vec<String> = Vec::new();
        let text = String::from_utf8_lossy(&frame_bytes);
        for line in text.split('\n') {
            let line = line.trim_end_matches('\r');
            if let Some(rest) = line.strip_prefix("event:") {
                event = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.strip_prefix(' ').unwrap_or(rest).to_string());
            }
            // 注释行（: keep-alive）与 retry/id 行忽略。
        }
        if !event.is_empty() {
            frames.push(SseFrame {
                event,
                data: data_lines.join("\n"),
            });
        }
    }
    frames
}

/// 找第一个 SSE 帧尾（`\n\n` 或 `\r\n\r\n`，取先出现者），返回终结符之后
/// 的偏移。LF 优先匹配是刻意的：CRLF 输入的前缀 `\r\n` 不会被 `\n\n` 误切
/// ——`\r\n\r\n` 含 `\n\r`，两个 `\n` 不相邻，`\n\n` 扫描不会命中。
fn find_frame_end(body: &[u8]) -> Option<usize> {
    let lf = body.windows(2).position(|w| w == b"\n\n").map(|p| p + 2);
    let crlf = body
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|p| p + 4);
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (one, none) => one.or(none),
    }
}

/// SSE 帧 → [`AttachEvent`]（与 serve.rs `stream_event_to_sse` 的线格式互逆）。
#[must_use]
pub fn parse_frame(frame: &SseFrame) -> Option<AttachEvent> {
    let data = frame.data.trim();
    let json = |s: &str| serde_json::from_str::<serde_json::Value>(s).unwrap_or_default();
    match frame.event.as_str() {
        "text" => Some(AttachEvent::TextDelta(frame.data.clone())),
        "reasoning" => Some(AttachEvent::ReasoningDelta(frame.data.clone())),
        "tool_call" => {
            let v = json(data);
            Some(AttachEvent::ToolCall {
                name: str_field(&v, "name"),
                id: str_field(&v, "id"),
                arguments: str_field(&v, "arguments"),
            })
        }
        "tool_result" => {
            let v = json(data);
            Some(AttachEvent::ToolResult {
                name: str_field(&v, "name"),
                id: str_field(&v, "id"),
                result: str_field(&v, "result"),
                success: v.get("success").and_then(|s| s.as_bool()).unwrap_or(false),
            })
        }
        "turn_summary" => Some(AttachEvent::TurnSummary(json(data))),
        "failover" => {
            let v = json(data);
            Some(AttachEvent::Failover {
                from: str_field(&v, "from"),
                to: str_field(&v, "to"),
                reason: str_field(&v, "reason"),
            })
        }
        "routed" => {
            let v = json(data);
            Some(AttachEvent::Routed {
                to: str_field(&v, "to"),
                tier: str_field(&v, "tier"),
                gate: v.get("gate").and_then(|g| g.as_bool()).unwrap_or(false),
            })
        }
        "phase" => {
            let v = json(data);
            Some(AttachEvent::Phase {
                phase: str_field(&v, "phase"),
            })
        }
        "done" => Some(AttachEvent::Done),
        "error" => Some(AttachEvent::Error(frame.data.clone())),
        _ => None,
    }
}

fn str_field(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// 测试/纯内存场景的字节读取器（tokio 无 io::Cursor；实现 AsyncRead 的
/// 最小包装：从缓冲顺序拷贝到调用方 buf）。
#[cfg(test)]
pub(crate) struct SliceReader {
    data: Vec<u8>,
    pos: usize,
}

#[cfg(test)]
impl SliceReader {
    pub(crate) fn new(data: Vec<u8>) -> Self {
        Self { data, pos: 0 }
    }
}

#[cfg(test)]
impl tokio::io::AsyncRead for SliceReader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        let remaining = &self.data[self.pos.min(self.data.len())..];
        let n = remaining.len().min(buf.remaining());
        if n == 0 {
            return std::task::Poll::Ready(Ok(())); // EOF
        }
        buf.put_slice(&remaining[..n]);
        self.pos += n;
        std::task::Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(event: &str, data: &str) -> SseFrame {
        SseFrame {
            event: event.to_string(),
            data: data.to_string(),
        }
    }

    #[test]
    fn sse_frames_are_extracted_from_chunked_body() {
        // axum 0.8 的 SSE 实际线格式：LF-only（评审 M1）。
        let sse = "event: text\ndata: 你好\n\nevent: tool_call\ndata: {\"name\":\"Bash\",\"id\":\"t1\",\"arguments\":\"{}\"}\n\nevent: done\ndata: \n\n";
        let mut body: Vec<u8> = Vec::new();
        let chunk1 = sse.as_bytes();
        body.extend_from_slice(format!("{:x}\r\n", chunk1.len()).as_bytes());
        body.extend_from_slice(chunk1);
        body.extend_from_slice(b"\r\n0\r\n\r\n");

        let (decoded, _consumed) = decode_chunked(&body);
        let mut sink = decoded.clone();
        let frames = drain_sse_frames(&mut sink);
        assert_eq!(frames.len(), 3, "三帧完整解析: {frames:?}");
        assert_eq!(frames[0].event, "text");
        assert_eq!(frames[0].data, "你好");
        assert_eq!(frames[1].event, "tool_call");
        assert_eq!(frames[2].event, "done");
    }

    /// axum 0.8 sse::Event 的真实序列化字节（field 后单 LF、finalize 补 LF，
    /// keep-alive 为 ":\n\n"）——往返断言钉住线格式（评审 M1）。
    #[test]
    fn real_axum_lf_wire_format_roundtrip() {
        let wire = b"event: text\ndata: hi\n\n:\n\nevent: done\ndata: \n\n";
        let mut sink = wire.to_vec();
        let frames = drain_sse_frames(&mut sink);
        assert_eq!(frames.len(), 2, "keep-alive 注释不构成帧: {frames:?}");
        assert_eq!(frames[0], frame("text", "hi"));
        assert_eq!(frames[1], frame("done", ""));
        assert!(sink.is_empty(), "全部消费");
    }

    /// CRLF（标准 SSE 服务器形态）仍兼容。
    #[test]
    fn crlf_frames_still_parse() {
        let mut sink = b"event: text\r\ndata: hi\r\n\r\n".to_vec();
        let frames = drain_sse_frames(&mut sink);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, "hi");
        assert!(sink.is_empty());
    }

    /// 非 SSE 响应（drain gate 503 / 会话未命中 404 的 JSON 体）转 Error 事件
    /// 而非静默空 turn（评审 M2）。
    #[tokio::test]
    async fn pump_maps_non_sse_error_response_to_error_event() {
        let resp = b"HTTP/1.1 503 Service Unavailable\r\ncontent-type: application/json\r\n\r\n{\"error\":\"daemon is draining\"}";
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            pump_sse(SliceReader::new(resp.to_vec()), tx).await;
        });
        let event = rx.recv().await.expect("error event");
        match event {
            AttachEvent::Error(msg) => {
                assert!(msg.contains("503"), "错误应含状态码: {msg}");
                assert!(msg.contains("draining"), "错误应含 body 摘要: {msg}");
            }
            other => panic!("应投递 Error 事件，实际 {other:?}"),
        }
    }

    /// SSE 流的正常泵路径（200 + event-stream、空 chunk）。
    #[tokio::test]
    async fn pump_streams_sse_events() {
        let resp = b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n2\r\n\r\n0\r\n\r\n";
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            pump_sse(SliceReader::new(resp.to_vec()), tx).await;
        });
        assert!(rx.recv().await.is_none(), "无帧（空 chunk）→ 流关闭无事件");
    }

    #[test]
    fn partial_chunks_wait_for_more_data() {
        let mut body: Vec<u8> = Vec::new();
        let payload = b"event: text\r\ndata: hel";
        body.extend_from_slice(format!("{:x}\r\n", payload.len()).as_bytes());
        body.extend_from_slice(&payload[..10]); // chunk 未完整
        assert!(
            decode_chunked(&body).0.is_empty(),
            "不完整 chunk 不产出载荷"
        );
    }

    /// 消费指针语义钉住：size 行 + 数据 + 数据尾 CRLF + 终止块，consumed
    /// 停在终止块行首（尾随 \r\n\r\n 不消费，由下一轮原始缓冲继续处理）。
    #[test]
    fn chunked_consumed_pointer_semantics() {
        let body = b"5\r\nhello\r\n0\r\n\r\n";
        let (decoded, consumed) = decode_chunked(body);
        assert_eq!(decoded, b"hello".to_vec());
        assert_eq!(consumed, 10, "size 行(3) + 数据(5) + 数据尾 CRLF(2)");
    }

    #[test]
    fn non_chunked_body_passes_through() {
        // size 行非 hex → 原样透传（identity/HTTP/1.0 兼容路径）。
        let body = b"plain data not chunked\r\n\r\n";
        let (out, consumed) = decode_chunked(body);
        assert_eq!(out, body.to_vec());
        assert_eq!(consumed, body.len());
    }

    #[test]
    fn frames_map_to_events() {
        assert_eq!(
            parse_frame(&frame("text", "hi")),
            Some(AttachEvent::TextDelta("hi".into()))
        );
        assert_eq!(parse_frame(&frame("done", "")), Some(AttachEvent::Done));
        assert_eq!(
            parse_frame(&frame("error", "boom")),
            Some(AttachEvent::Error("boom".into()))
        );
        let tc = parse_frame(&frame(
            "tool_call",
            r#"{"name":"Read","id":"t9","arguments":"{\"path\":\"a.rs\"}"}"#,
        ))
        .expect("tool_call");
        match tc {
            AttachEvent::ToolCall {
                name, arguments, ..
            } => {
                assert_eq!(name, "Read");
                assert!(arguments.contains("a.rs"));
            }
            other => panic!("unexpected: {other:?}"),
        }
        let tr = parse_frame(&frame(
            "tool_result",
            r#"{"name":"Read","id":"t9","result":"ok","success":true}"#,
        ))
        .expect("tool_result");
        assert!(matches!(tr, AttachEvent::ToolResult { success: true, .. }));
        let ph = parse_frame(&frame("phase", r#"{"phase":"execute"}"#)).expect("phase");
        assert!(matches!(
            ph,
            AttachEvent::Phase { ref phase } if phase == "execute"
        ));
        assert_eq!(parse_frame(&frame("unknown", "x")), None, "未知事件忽略");
    }

    #[test]
    fn multi_line_data_is_joined() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"event: text\ndata: line1\ndata: line2\n\n");
        let mut sink = body.clone();
        let frames = drain_sse_frames(&mut sink);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].data, "line1\nline2");
    }

    #[test]
    fn keep_alive_comment_lines_are_ignored() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b": keep-alive\n\nevent: done\ndata: \n\n");
        let mut sink = body.clone();
        let frames = drain_sse_frames(&mut sink);
        assert_eq!(frames.len(), 1, "注释行不构成帧: {frames:?}");
        assert_eq!(frames[0].event, "done");
    }

    #[test]
    fn find_header_end_scans_headers() {
        let buf = b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\nBODY";
        let end = find_header_end(buf).expect("header end");
        assert_eq!(&buf[end..], b"BODY");
    }

    #[test]
    fn control_response_parse() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"ok\":true}";
        let (code, body) = parse_control_response(raw).expect("parse");
        assert_eq!(code, 200);
        assert_eq!(body, "{\"ok\":true}");
        assert!(parse_control_response(b"garbage").is_none());
    }
}
