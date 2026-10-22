//! `dtcode daemon`（Batch 7.2 M1a，RFC batch7_rfc_daemon_automations.md §D1/§D2）：
//! opt-in 常驻宿主的**生命周期骨架**——单实例锁（socket 即锁）、
//! start/stop/status 控制面、`/daemon/*` 极简 HTTP 端点。
//!
//! M1a 边界（有意为之，见 PR 说明）：控制面跑**极简 HTTP/1.1 子集**
//! （三个固定端点、一问一答即断），完整 axum Router 内嵌（/api/* + SSE）
//! 属 M1b——Unix UDS 可直接 `axum::serve`，Windows named pipe 需引入
//! hyper-util 直依赖（Cargo.lock 变更走 full gate + 评审），届时一并交付。
//! 因此本文件不依赖 axum/hyper，控制面协议两端（server/client）皆为本
//! 模块内的可单测纯函数。
//!
//! 红线对齐（D6）：默认不自启（只有显式 `daemon start`）；stop 干净退出
//! （M1a 无 turn，force ≡ kill -9 的文档等价性在此为真）；不装服务。

use clap::Subcommand;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// daemon 控制面端点（协议常量，server 与 client 共用）。
const WHOAMI_PATH: &str = "/daemon/whoami";
const STATUS_PATH: &str = "/daemon/status";
const STOP_PATH: &str = "/daemon/stop";

/// 单连接读缓冲上限（控制面请求都很小，防异常客户端）。
const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// Windows named pipe 名（D1：首个实例以 first_pipe_instance 独占创建，
/// 创建权即单实例锁）。
#[cfg(windows)]
pub const PIPE_NAME: &str = r"\\.\pipe\dtcloud-code-daemon";

/// Unix socket 路径（D1：`$XDG_RUNTIME_DIR` 优先，回退数据目录；
/// bind 即锁，陈旧 socket 连接失败后清理重绑）。
#[cfg(unix)]
pub fn daemon_sock_path() -> std::path::PathBuf {
    if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime.is_empty() {
            let dir = std::path::Path::new(&runtime).join("dtcloud-code");
            let _ = std::fs::create_dir_all(&dir);
            return dir.join("daemon.sock");
        }
    }
    dtcloud_code_core::util::dtcloud_data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
        .join("daemon.sock")
}

#[derive(Debug, Subcommand)]
pub enum DaemonCommands {
    /// 启动 daemon（前台；已运行则打印 whoami 后退出 0）。
    Start {
        /// 额外开启 loopback TCP 的 HTTP 面（M1b 起承载 /api/*）。
        #[arg(long)]
        http: Option<String>,
    },
    /// 请求 daemon 退出（默认等待排空；M1a 无进行中 turn，立即生效）。
    Stop {
        /// 排空等待上限（秒）。M1b 起生效。
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        /// 立即退出（≡ kill -9，D7 文档等价性）。
        #[arg(long)]
        force: bool,
    },
    /// 打印运行中的 daemon 信息（未运行则退出码 3）。
    Status {
        /// 输出原始 JSON（供脚本消费）。
        #[arg(long)]
        json: bool,
    },
    /// stop 后重新 start（M1a = 顺序调用）。
    Restart {
        #[arg(long)]
        http: Option<String>,
    },
}

fn started_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `/daemon/whoami` 响应体（M1a：pid + 版本 + 启动时刻）。
fn whoami_body(started: u64) -> String {
    format!(
        "{{\"pid\":{},\"version\":\"{}\",\"started_unix\":{}}}",
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
        started,
    )
}

/// `/daemon/status` 响应体（M1a：无会话池，只有存活信息；会话/turn/
/// automation 摘要随 M1b/M2 的 AppState 进入）。
fn status_body(started: u64) -> String {
    let now = started_unix();
    format!(
        "{{\"pid\":{},\"version\":\"{}\",\"uptime_secs\":{},\"mode\":\"m1a-skeleton\"}}",
        std::process::id(),
        env!("CARGO_PKG_VERSION"),
        now.saturating_sub(started),
    )
}

/// 极简 HTTP/1.1 请求解析（控制面子集）：请求行 + 头 + Content-Length
/// 体。只认 `GET/POST <path> HTTP/1.1`，其余 None（调用方回 404）。
#[derive(Debug, PartialEq)]
pub struct ControlRequest {
    pub method: String,
    pub path: String,
    pub body: String,
}

pub fn parse_control_request(raw: &[u8]) -> Option<ControlRequest> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = match text.split_once("\r\n\r\n") {
        Some((h, b)) => (h, b),
        None => (text, ""),
    };
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let path = parts.next()?.to_string();
    if parts.next()? != "HTTP/1.1" {
        return None;
    }
    // Content-Length 截体（多余字节忽略——控制面请求体都很小）。
    let mut body_len = 0usize;
    for line in lines {
        let mut kv = line.splitn(2, ':');
        let key = kv.next()?.trim().to_ascii_lowercase();
        if key == "content-length" {
            body_len = kv.next()?.trim().parse().ok()?;
        }
    }
    let body: String = body.chars().take(body_len).collect();
    Some(ControlRequest { method, path, body })
}

/// 极简 HTTP/1.1 响应序列化（含 Connection: close——控制面一问一答即断）。
pub fn format_control_response(status: u16, reason: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// 客户端侧：把响应字节切成 (status, body)。
pub fn parse_control_response(raw: &[u8]) -> Option<(u16, String)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status_line = head.lines().next()?;
    let status: u16 = status_line.split_whitespace().nth(1)?.parse().ok()?;
    Some((status, body.to_string()))
}

/// 路由：控制请求 → 响应字节。server 两端（Unix/Windows）共用。
fn route(req: ControlRequest, started: u64, stop: &tokio::sync::Notify) -> Vec<u8> {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", WHOAMI_PATH) => format_control_response(200, "OK", &whoami_body(started)),
        ("GET", STATUS_PATH) => format_control_response(200, "OK", &status_body(started)),
        ("POST", STOP_PATH) => {
            let force = req.body.contains("\"force\":true");
            let body = format!("{{\"accepted\":true,\"force\":{force}}}");
            stop.notify_one();
            format_control_response(200, "OK", &body)
        }
        _ => format_control_response(404, "Not Found", "{\"error\":\"unknown endpoint\"}"),
    }
}

/// 单连接处理：读请求（到 EOF 或头结束）→ 路由 → 应答 → 半关闭。
async fn handle_connection<S>(mut conn: S, started: u64, stop: std::sync::Arc<tokio::sync::Notify>)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match conn.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > MAX_REQUEST_BYTES || buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let response = match parse_control_request(&buf) {
        Some(req) => route(req, started, &stop),
        None => format_control_response(404, "Not Found", "{\"error\":\"bad request\"}"),
    };
    let _ = conn.write_all(&response).await;
    let _ = conn.flush().await;
    // Connection: close——半关闭写侧，客户端读到 EOF。
    let _ = conn.shutdown().await;
}

// ── 平台监听/连接 ─────────────────────────────────────────────

#[cfg(windows)]
mod transport {
    use super::PIPE_NAME;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// 单实例探测：pipe 可连 ⇒ 已有实例。
    pub async fn already_running() -> bool {
        tokio::net::windows::named_pipe::ClientOptions::new()
            .open(PIPE_NAME)
            .is_ok()
    }

    /// 服务端句柄：首个实例以 first_pipe_instance 创建（创建权即锁）。
    pub struct Listener {
        current: tokio::net::windows::named_pipe::NamedPipeServer,
    }

    impl Listener {
        pub fn bind() -> std::io::Result<Self> {
            // first_pipe_instance(true)：若已有实例持锁，此处报错——
            // 创建权即锁，无第二仲裁物。
            let current = tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(true)
                .create(PIPE_NAME)?;
            Ok(Self { current })
        }

        /// 等待一个客户端连接，返回已连接的服务端句柄；并预创建下一个
        /// 实例（named pipe 实例一次一客；下一实例在返回前建好，探测窗
        /// 口内的客户端可能拿到 FILE_NOT_FOUND——M1a 接受，M1b 收紧）。
        pub async fn accept(
            &mut self,
        ) -> std::io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
            let current = std::mem::replace(
                &mut self.current,
                tokio::net::windows::named_pipe::ServerOptions::new().create(PIPE_NAME)?,
            );
            current.connect().await?;
            Ok(current)
        }
    }

    /// 控制面客户端：连 pipe、发请求、读到 EOF。
    pub async fn request(raw_request: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut conn = tokio::net::windows::named_pipe::ClientOptions::new().open(PIPE_NAME)?;
        send_and_read(&mut conn, raw_request).await
    }

    async fn send_and_read(
        conn: &mut tokio::net::windows::named_pipe::NamedPipeClient,
        raw_request: &[u8],
    ) -> std::io::Result<Vec<u8>> {
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        let mut buf = Vec::new();
        conn.read_to_end(&mut buf).await?;
        Ok(buf)
    }

    pub type Incoming = tokio::net::windows::named_pipe::NamedPipeServer;

    pub async fn next_connection(listener: &mut Listener) -> std::io::Result<Incoming> {
        listener.accept().await
    }
}

#[cfg(unix)]
mod transport {
    use super::daemon_sock_path;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub async fn already_running() -> bool {
        let path = daemon_sock_path();
        if !path.exists() {
            return false;
        }
        tokio::net::UnixStream::connect(&path).await.is_ok()
    }

    pub struct Listener {
        inner: tokio::net::UnixListener,
    }

    impl Listener {
        pub fn bind() -> std::io::Result<Self> {
            let path = daemon_sock_path();
            if path.exists() {
                // 陈旧 socket：connect 失败 ⇒ 无人持有，清理后重绑（D1）。
                if tokio::net::UnixStream::connect(&path).await.is_ok() {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        "daemon already running (socket connects)",
                    ));
                }
                let _ = std::fs::remove_file(&path);
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let inner = tokio::net::UnixListener::bind(&path)?;
            // socket 600：仅当前用户可达（D7；目录权限由 umask 决定，
            // M1b 收紧为 700）。
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
            Ok(Self { inner })
        }
    }

    pub type Incoming = tokio::net::UnixStream;

    pub async fn next_connection(listener: &mut Listener) -> std::io::Result<Incoming> {
        listener.inner.accept().await.map(|(s, _)| s)
    }

    /// 控制面客户端：连 UDS、发请求、读到 EOF。
    pub async fn request(raw_request: &[u8]) -> std::io::Result<Vec<u8>> {
        let mut conn = tokio::net::UnixStream::connect(daemon_sock_path()).await?;
        conn.write_all(raw_request).await?;
        conn.flush().await?;
        let mut buf = Vec::new();
        conn.read_to_end(&mut buf).await?;
        Ok(buf)
    }
}

/// `daemon start`：单实例探测 → 持锁 → 控制面循环直到 stop/Ctrl-C。
pub async fn start(http: Option<String>) -> anyhow::Result<()> {
    if transport::already_running().await {
        let raw = transport::request(http_get(WHOAMI_PATH).as_bytes()).await?;
        let (_, body) = parse_control_response(&raw).unwrap_or_else(|| (0, "{}".to_string()));
        println!("daemon already running: {body}");
        return Ok(());
    }
    if let Some(addr) = &http {
        // M1b 起 http 面承载 /api/*；M1a 仅校验参数格式，不监听。
        if addr.parse::<std::net::SocketAddr>().is_err() {
            anyhow::bail!("invalid --http addr: {addr}");
        }
        println!("note: --http is reserved for M1b (router embedding); ignored in M1a");
    }
    let mut listener = transport::Listener::bind().map_err(|e| {
        anyhow::anyhow!("failed to acquire daemon socket (another instance may hold it): {e}")
    })?;
    let started = started_unix();
    println!(
        "daemon started (pid {}, version {}, mode m1a-skeleton)",
        std::process::id(),
        env!("CARGO_PKG_VERSION")
    );
    let stop = std::sync::Arc::new(tokio::sync::Notify::new());
    // Ctrl-C 与 stop 请求走同一 notify：任一到达即结束主循环。
    tokio::spawn(shutdown_signal(std::sync::Arc::clone(&stop)));

    loop {
        let conn = tokio::select! {
            c = transport::next_connection(&mut listener) => match c {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("daemon: control-plane accept failed: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                    continue;
                }
            },
            _ = stop.notified() => break,
        };
        let stop = std::sync::Arc::clone(&stop);
        tokio::spawn(handle_connection(conn, started, stop));
    }

    // 收尾：释放 socket（Unix 删文件；Windows pipe 实例随进程消失）。
    #[cfg(unix)]
    {
        let _ = std::fs::remove_file(daemon_sock_path());
    }
    println!("daemon stopped cleanly");
    Ok(())
}

async fn shutdown_signal(stop: std::sync::Arc<tokio::sync::Notify>) {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("daemon: Ctrl-C received, shutting down");
    stop.notify_one();
}

fn http_get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nConnection: close\r\n\r\n")
}

fn http_post(path: &str, body: &str) -> String {
    format!(
        "POST {path} HTTP/1.1\r\nHost: dtcode-daemon\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// `daemon status`：打印运行信息；未运行退出码 3（供脚本判断）。
pub async fn status(json: bool) -> anyhow::Result<()> {
    if !transport::already_running().await {
        eprintln!("daemon not running");
        std::process::exit(3);
    }
    let raw = transport::request(http_get(STATUS_PATH).as_bytes()).await?;
    let (_, body) = parse_control_response(&raw).ok_or_else(|| anyhow::anyhow!("bad response"))?;
    if json {
        println!("{body}");
    } else {
        println!("daemon: {body}");
    }
    Ok(())
}

/// `daemon stop`：POST /daemon/stop；daemon 收到后排空退出。
pub async fn stop(timeout: u64, force: bool) -> anyhow::Result<()> {
    if !transport::already_running().await {
        eprintln!("daemon not running");
        std::process::exit(3);
    }
    let _ = timeout; // M1b 起用于排空等待上限（M1a 无 turn，立即退出）。
    let raw =
        transport::request(http_post(STOP_PATH, &format!("{{\"force\":{force}}}")).as_bytes())
            .await?;
    let (status, body) =
        parse_control_response(&raw).ok_or_else(|| anyhow::anyhow!("bad response"))?;
    if status == 200 {
        println!("daemon stopping: {body}");
        Ok(())
    } else {
        anyhow::bail!("daemon stop failed ({status}): {body}")
    }
}

/// `daemon restart`：stop（忽略未运行）→ start。
pub async fn restart(http: Option<String>) -> anyhow::Result<()> {
    if transport::already_running().await {
        stop(120, false).await?;
        // stop 是异步生效的：等锁释放再 start（上限 10s）。
        for _ in 0..40 {
            if !transport::already_running().await {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    start(http).await
}

/// CLI 入口。
pub async fn run(command: DaemonCommands) -> anyhow::Result<()> {
    match command {
        DaemonCommands::Start { http } => start(http).await,
        DaemonCommands::Stop { timeout, force } => stop(timeout, force).await,
        DaemonCommands::Status { json } => status(json).await,
        DaemonCommands::Restart { http } => restart(http).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_request_get_and_post() {
        let raw = b"GET /daemon/whoami HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
        let req = parse_control_request(raw).expect("parses");
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/daemon/whoami");
        assert_eq!(req.body, "");

        let raw = b"POST /daemon/stop HTTP/1.1\r\nContent-Length: 14\r\n\r\n{\"force\":true}";
        let req = parse_control_request(raw).expect("parses");
        assert_eq!(req.method, "POST");
        assert_eq!(req.path, "/daemon/stop");
        assert_eq!(req.body, "{\"force\":true}");

        // 非 HTTP/1.1 拒绝。
        assert!(parse_control_request(b"GET /x HTTP/1.0\r\n\r\n").is_none());
    }

    #[test]
    fn response_roundtrip() {
        let raw = format_control_response(200, "OK", "{\"pid\":1}");
        let (status, body) = parse_control_response(&raw).expect("parses");
        assert_eq!(status, 200);
        assert_eq!(body, "{\"pid\":1}");
        // Content-Length 与体一致（客户端按 EOF 读，服务端按长度写）。
        let head = std::str::from_utf8(&raw).unwrap();
        let cl = head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("content-length"))
            .unwrap()
            .split(':')
            .nth(1)
            .unwrap()
            .trim()
            .parse::<usize>()
            .unwrap();
        assert_eq!(cl, "{\"pid\":1}".len());
    }

    #[test]
    fn whoami_shape() {
        let body = whoami_body(1_700_000_000);
        let v: serde_json::Value = serde_json::from_str(&body).expect("valid json");
        assert!(v["pid"].as_u64().is_some());
        assert_eq!(v["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(v["started_unix"], 1_700_000_000);
    }

    #[test]
    fn status_shape() {
        let body = status_body(started_unix());
        let v: serde_json::Value = serde_json::from_str(&body).expect("valid json");
        assert_eq!(v["mode"], "m1a-skeleton");
        assert!(v["uptime_secs"].as_u64().is_some());
    }

    #[test]
    fn client_requests_are_wellformed() {
        let get = http_get("/daemon/status");
        let parsed = parse_control_request(get.as_bytes()).expect("our own GET parses");
        assert_eq!(parsed.method, "GET");
        assert_eq!(parsed.path, "/daemon/status");

        let post = http_post("/daemon/stop", "{\"force\":true}");
        let parsed = parse_control_request(post.as_bytes()).expect("our own POST parses");
        assert_eq!(parsed.method, "POST");
        assert_eq!(parsed.body, "{\"force\":true}");
    }

    #[tokio::test]
    async fn route_stop_notifies() {
        let stop = std::sync::Arc::new(tokio::sync::Notify::new());
        let listener = std::sync::Arc::clone(&stop);
        let notified = tokio::spawn(async move {
            listener.notified().await;
        });
        let resp = route(
            parse_control_request(http_post("/daemon/stop", "{}").as_bytes()).unwrap(),
            0,
            &stop,
        );
        let (status, body) = parse_control_response(&resp).unwrap();
        assert_eq!(status, 200);
        assert!(body.contains("\"accepted\":true"));
        tokio::time::timeout(std::time::Duration::from_secs(1), notified)
            .await
            .expect("stop must notify")
            .expect("notify task ok");
    }
}
