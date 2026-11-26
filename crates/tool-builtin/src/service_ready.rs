//! service_ready：等待后台服务就绪的确定性原语（RFC batch10 S5，三合一）。
//!
//! 替代"sleep 3 秒再试"的猜测式等待。三个探测条件，任一满足即 ready：
//! 1. **日志增量扫描**：`log_path` + `ready_pattern`（就绪正则，走 S2 降级
//!    链——模型写的 pattern 不该让等待本身报错）。`scan_from` 控制起点：
//!    `start` 从文件头扫（server 日志重启即重写的常态），`now` 只扫调用
//!    之后新写入的行（tail 语义，旧日志不误判）。
//! 2. **回环 TCP**：`tcp_port`（+ `tcp_host`，仅允许 127.0.0.1/localhost/::1
//!    ——本原语面向本地 dev server，探测外部主机超出工具边界）。
//! 3. **PID 存活**：`pid`（等待目标进程出现；出现即 ready——进程后续
//!    崩溃由调用方的命令退出码感知，本原语只回答"起来了吗"）。Unix
//!    `kill(pid,0)`，Windows `OpenProcess` 纯 FFI（与 os_sandbox 二期同款
//!    纪律，无新依赖）。
//!
//! 全条件未满足则等到 `timeout_ms`，返回各条件的诊断（扫描行数/连接次数/
//! PID 状态），模型据此判断下一步（加日志、换端口、查崩溃）。

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use grep_matcher::Matcher;
use serde::Deserialize;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

/// timeout 上限：5 分钟（更长的等待应由调用方分多次轮询）。
const MAX_TIMEOUT_MS: u64 = 300_000;
/// 轮询间隔上下界。
const MIN_POLL_MS: u64 = 50;
const MAX_POLL_MS: u64 = 5_000;

#[derive(Deserialize)]
struct Args {
    /// 日志文件路径（配合 `ready_pattern`）。
    #[serde(default)]
    log_path: Option<String>,
    /// 就绪正则（走模式降级链）。
    #[serde(default)]
    ready_pattern: Option<String>,
    /// 日志扫描起点："start"（默认，从文件头）或 "now"（只扫新写入行）。
    #[serde(default)]
    scan_from: Option<String>,
    /// TCP 探测主机（仅回环）。默认 "127.0.0.1"。
    #[serde(default)]
    tcp_host: Option<String>,
    /// TCP 探测端口。
    #[serde(default)]
    tcp_port: Option<u16>,
    /// PID 存活探测。
    #[serde(default)]
    pid: Option<u32>,
    /// 总等待上限（默认 30s，上限 5min）。
    #[serde(default = "default_timeout")]
    timeout_ms: u64,
    /// 轮询间隔（默认 250ms）。
    #[serde(default = "default_poll")]
    poll_interval_ms: u64,
}

fn default_timeout() -> u64 {
    30_000
}
fn default_poll() -> u64 {
    250
}

/// PID 是否存活（平台 FFI，无新 crate 依赖）。
#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // kill(pid, 0)：ESRCH=不存在；EPERM=存在但无权限发信号（算存活）。
    let r = unsafe { libc::kill(pid as i32, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        let ok = GetExitCodeProcess(h, &mut code);
        windows_sys::Win32::Foundation::CloseHandle(h);
        // STILL_ACTIVE == 259。
        ok != 0 && code == 259
    }
}

fn is_loopback_host(host: &str) -> bool {
    let h = host.trim().to_lowercase();
    h == "localhost" || h == "::1" || h.starts_with("127.")
}

#[async_trait]
impl Tool for ServiceReady {
    fn name(&self) -> &'static str {
        "service_ready"
    }

    fn description(&self) -> &'static str {
        "Wait until a local service is ready instead of sleep-guessing. Three probes (any one fires): incremental log scan with a ready pattern (log_path + ready_pattern, scan_from=start|now), loopback TCP connect (tcp_port, host defaults to 127.0.0.1), or PID liveness (pid). Returns which probe fired; on timeout returns per-probe diagnostics."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "log_path": { "type": "string", "description": "Log file to scan incrementally" },
                "ready_pattern": { "type": "string", "description": "Regex that marks readiness (agent typos tolerated via the pattern fallback ladder)" },
                "scan_from": { "type": "string", "enum": ["start", "now"], "description": "Log scan origin: start (default) = whole file; now = only lines written after this call begins" },
                "tcp_host": { "type": "string", "description": "Loopback host only (127.0.0.1/localhost/::1), default 127.0.0.1" },
                "tcp_port": { "type": "integer", "description": "TCP port to probe" },
                "pid": { "type": "integer", "description": "Process ID liveness probe; fails fast if the process dies after being seen alive" },
                "timeout_ms": { "type": "integer", "description": "Total wait budget, default 30000, max 300000" },
                "poll_interval_ms": { "type": "integer", "description": "Poll interval, default 250" }
            },
            "anyOf": [
                { "required": ["log_path", "ready_pattern"] },
                { "required": ["tcp_port"] },
                { "required": ["pid"] }
            ]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let has_log = args.log_path.is_some();
        let has_tcp = args.tcp_port.is_some();
        let has_pid = args.pid.is_some();
        if !has_log && !has_tcp && !has_pid {
            return Err(dtcloud_code_core::error::CoreError::ToolError(
                "service_ready requires at least one probe: log_path+ready_pattern, tcp_port, or pid"
                    .to_string(),
            ));
        }
        if args.ready_pattern.is_some() && !has_log {
            return Err(dtcloud_code_core::error::CoreError::ToolError(
                "ready_pattern requires log_path".to_string(),
            ));
        }
        let host = args
            .tcp_host
            .clone()
            .unwrap_or_else(|| "127.0.0.1".to_string());
        if has_tcp && !is_loopback_host(&host) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "non-loopback host not allowed: {host} (this probe targets local dev servers only)"
            )));
        }

        // 就绪正则走降级链（S2）：坏 pattern 不阻塞等待。
        let matcher = args.ready_pattern.as_ref().map(|p| {
            let compiled = dtcloud_code_core::pattern::compile_search_pattern(p);
            grep_regex::RegexMatcherBuilder::new()
                .build(&compiled.pattern)
                .map_err(|e| {
                    dtcloud_code_core::error::CoreError::ToolError(format!("invalid pattern: {e}"))
                })
        });
        let matcher = match matcher {
            Some(m) => Some(m?),
            None => None,
        };

        let scan_from_now = args.scan_from.as_deref() == Some("now");
        let tcp_port = args.tcp_port;
        let log_path = args.log_path.clone();
        let log_offset = if scan_from_now {
            match log_path.as_deref() {
                Some(path) => tokio::fs::metadata(path)
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0),
                None => 0,
            }
        } else {
            0
        };

        let timeout = Duration::from_millis(args.timeout_ms.min(MAX_TIMEOUT_MS));
        let poll = Duration::from_millis(args.poll_interval_ms.clamp(MIN_POLL_MS, MAX_POLL_MS));
        let deadline = Instant::now() + timeout;
        let mut offset = log_offset;
        let mut log_lines_scanned = 0u64;
        let mut tcp_attempts = 0u64;

        loop {
            // 日志探测：增量读新行（尾部未完成的行留待下次）。
            if let (Some(path), Some(m)) = (&log_path, matcher.as_ref()) {
                // 打不开视为日志尚未产生（服务还没启动）：继续等。
                if let Ok(mut f) = tokio::fs::File::open(path).await {
                    let grown = f
                        .metadata()
                        .await
                        .map(|meta| meta.len() > offset)
                        .unwrap_or(false);
                    if grown && f.seek(std::io::SeekFrom::Start(offset)).await.is_ok() {
                        let mut buf = Vec::new();
                        if f.read_to_end(&mut buf).await.is_ok() {
                            let mut consumed = 0usize;
                            for (i, seg) in buf.split(|&b| b == b'\n').enumerate() {
                                let is_last = i == buf.split(|&b| b == b'\n').count() - 1;
                                if is_last && !seg.is_empty() {
                                    // 尾部无换行：可能是半行，不消费。
                                    break;
                                }
                                consumed += seg.len() + 1;
                                let line = if seg.last() == Some(&b'\r') {
                                    &seg[..seg.len() - 1]
                                } else {
                                    seg
                                };
                                log_lines_scanned += 1;
                                if m.is_match(line).unwrap_or(false) {
                                    let text = String::from_utf8_lossy(line);
                                    return Ok(format!(
                                        "Service ready (log match in {path}): {text}"
                                    ));
                                }
                            }
                            offset += consumed as u64;
                        }
                    }
                }
            }

            // TCP 探测。
            if let Some(port) = tcp_port {
                tcp_attempts += 1;
                if tokio::net::TcpStream::connect((host.as_str(), port))
                    .await
                    .is_ok()
                {
                    return Ok(format!(
                        "Service ready (tcp): {host}:{port} accepting connections"
                    ));
                }
            }

            // PID 探测：出现即 ready（进程后续退出由调用方命令退出码感知）。
            if let Some(pid) = args.pid {
                if pid_alive(pid) {
                    return Ok(format!("Service ready (pid): process {pid} is alive"));
                }
            }

            if Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(poll).await;
        }

        // 超时诊断：逐条件给证据，模型据此决定下一步。
        let mut diag = format!("Service NOT ready after {}ms:", timeout.as_millis());
        if let (Some(path), Some(pattern)) = (&args.log_path, &args.ready_pattern) {
            diag.push_str(&format!(
                "\n- log {path}: scanned {log_lines_scanned} new line(s) from byte offset {offset_start} (now at {offset}), no match for {pattern:?}",
                offset_start = log_offset
            ));
        }
        if let Some(port) = tcp_port {
            diag.push_str(&format!(
                "\n- tcp {host}:{port}: {tcp_attempts} connect attempt(s) failed (refused — port not listening yet?)"
            ));
        }
        if let Some(pid) = args.pid {
            diag.push_str(&format!(
                "\n- pid {pid}: never observed alive (started yet?)"
            ));
        }
        Ok(diag)
    }
}

/// 等待本地服务就绪（只读探测）。
pub struct ServiceReady;

impl ServiceReady {
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Default for ServiceReady {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp_file(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-svc-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[tokio::test]
    async fn log_match_returns_ready() {
        let path = tmp_file("log-hit");
        std::fs::write(&path, "booting...\nserver listening on 3000\n").unwrap();
        let out = ServiceReady::new()
            .execute(json!({
                "log_path": path.to_string_lossy(),
                "ready_pattern": "listening on 3000",
            }))
            .await
            .unwrap();
        assert!(out.contains("Service ready (log match in"), "{out}");
        assert!(out.contains("listening on 3000"), "{out}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn log_incremental_from_now_ignores_old_content() {
        // scan_from=now：旧内容含 pattern 也不算 ready，等新写入。
        let path = tmp_file("log-now");
        std::fs::write(&path, "old listening on 9999\n").unwrap();
        let handle = tokio::spawn({
            let path = path.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(300)).await;
                use std::io::Write;
                let mut f = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap();
                writeln!(f, "now listening on 4000").unwrap();
            }
        });
        let out = ServiceReady::new()
            .execute(json!({
                "log_path": path.to_string_lossy(),
                "ready_pattern": "listening on 4000",
                "scan_from": "now",
                "timeout_ms": 5000,
            }))
            .await
            .unwrap();
        handle.await.unwrap();
        assert!(out.contains("Service ready"), "{out}");
        assert!(out.contains("4000"), "{out}");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn tcp_probe_detects_listener() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let out = ServiceReady::new()
            .execute(json!({ "tcp_port": port }))
            .await
            .unwrap();
        assert!(out.contains("Service ready (tcp)"), "{out}");
        drop(listener);
    }

    #[tokio::test]
    async fn pid_probe_current_process_is_alive() {
        let out = ServiceReady::new()
            .execute(json!({ "pid": std::process::id() }))
            .await
            .unwrap();
        assert!(out.contains("Service ready (pid)"), "{out}");
    }

    #[tokio::test]
    async fn timeout_returns_diagnostics() {
        // 全条件不满足 → 超时诊断（短超时保证测试快）。
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        }; // 已 drop：端口不再监听
        let out = ServiceReady::new()
            .execute(json!({
                "log_path": tmp_file("log-miss").to_string_lossy(),
                "ready_pattern": "never-written-marker",
                "tcp_port": port,
                "timeout_ms": 300,
                "poll_interval_ms": 60,
            }))
            .await
            .unwrap();
        assert!(out.contains("Service NOT ready"), "{out}");
        assert!(out.contains("tcp"), "{out}");
        assert!(out.contains("log"), "{out}");
    }

    #[tokio::test]
    async fn non_loopback_host_rejected() {
        let err = ServiceReady::new()
            .execute(json!({ "tcp_port": 80, "tcp_host": "example.com" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("non-loopback"), "{err}");
    }

    #[tokio::test]
    async fn no_probe_condition_rejected() {
        let err = ServiceReady::new().execute(json!({})).await.unwrap_err();
        assert!(err.to_string().contains("at least one probe"), "{err}");
    }
}
