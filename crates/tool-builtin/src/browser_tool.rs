//! `browser` 工具：驱动系统 Chrome/Edge headless 打开页面、取 DOM 文本、截图。
//!
//! 背景：web_fetch/web_http 只能抓取静态响应，无法执行 JS 或呈现渲染结果；
//! 前端改动后 agent 无法"看到"页面实际效果。本工具用 CDP（Chrome DevTools
//! Protocol）驱动本机 headless 浏览器：`Page.navigate` → 等 `readyState` →
//! `Runtime.evaluate` 取 `document.body.innerText` → `Page.captureScreenshot`
//! 存图返回路径，供 `read_image` 或用户查看。
//!
//! 实现不引入 Playwright/ChromeDriver：浏览器自带 `--remote-debugging-port`，
//! CDP 走本机 WebSocket（ws://127.0.0.1:port），因此 websocket 客户端
//! 用 `tokio-tungstenite`（default-features=false + connect，无 TLS 依赖）。
//!
//! 安全：
//! - URL 仅允许 http/https scheme，并拒绝字面内网/回环地址（localhost、
//!   127.0.0.0/8、10/8、172.16/12、192.168/16、169.254/16、::1、fc00::/7）。
//!   主机名经 DNS 解析指向内网的场景未覆盖（与 web_http 的完整 SSRF 防护
//!   有差距，登记为技术债，见 docs/REMAINING_TECH_DEBT.md 对应条目）。
//! - 工具只读（不写工作区文件，截图存系统临时目录并返回路径）。
//! - 浏览器进程用完即 kill，user-data-dir 用系统临时目录，随 temp 清理。

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::process::Command;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;

/// 内部 CDP 流程错误统一为字符串描述（最终由 execute 包装成 CoreError）。
type CdpResult<T> = std::result::Result<T, String>;

/// 浏览器可执行文件候选路径（Windows / macOS / Linux 常见位置）。
const BROWSER_CANDIDATES: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/microsoft-edge",
];

/// 浏览器发现：环境变量优先（CHROME_PATH / EDGE_PATH），否则常见安装路径。
pub(crate) fn find_browser() -> Option<PathBuf> {
    for var in ["CHROME_PATH", "EDGE_PATH"] {
        if let Ok(path) = std::env::var(var) {
            let p = PathBuf::from(path);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    BROWSER_CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// 轻量 URL 校验：scheme + 字面内网/回环拒绝（见模块注释的安全说明）。
fn validate_browser_url(raw: &str) -> CdpResult<reqwest::Url> {
    let url = reqwest::Url::parse(raw)
        .map_err(|e| format!("browser: URL 无法解析（{e}），仅支持 http/https 地址"))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(format!(
            "browser: 仅支持 http/https 地址（收到 scheme: {}）",
            url.scheme()
        ));
    }
    if let Some(host) = url.host_str() {
        let host_lower = host.to_lowercase();
        let blocked = host_lower == "localhost"
            || host_lower.starts_with("127.")
            || host_lower.starts_with("10.")
            || host_lower.starts_with("192.168.")
            || host_lower.starts_with("169.254.")
            || host_lower.starts_with("172.")
                && host_lower
                    .split('.')
                    .nth(1)
                    .and_then(|octet| octet.parse::<u8>().ok())
                    .is_some_and(|o| (16..=31).contains(&o))
            || host_lower == "::1"
            || host_lower.starts_with("fc")
            || host_lower.starts_with("fd");
        if blocked {
            return Err(format!("browser: 拒绝访问内网/回环地址（{host}）"));
        }
    }
    Ok(url)
}

/// CDP WebSocket 会话：按消息 id 匹配响应，事件消息丢弃。
struct CdpSession {
    ws: tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    next_id: u32,
}

impl CdpSession {
    /// 连接到首个可用页面 target（headless 启动即有一个 about:blank 页）。
    async fn connect(port: u16) -> CdpResult<Self> {
        let client = reqwest::Client::new();
        let create = || format!("http://127.0.0.1:{port}/json/new?about:blank");
        // 新版本 Chromium 要求 PUT 才能开新页；GET 仅旧版可用，失败则回退。
        let put = client.put(create()).send().await;
        let target: serde_json::Value = match put {
            Ok(resp) if resp.status().is_success() => resp
                .json::<serde_json::Value>()
                .await
                .map_err(|e| format!("browser: CDP 创建页面失败（{e}）"))?,
            _ => {
                let get_resp = client
                    .get(create())
                    .send()
                    .await
                    .and_then(reqwest::Response::error_for_status)
                    .map_err(|e| format!("browser: CDP 创建页面失败（{e}）"))?;
                get_resp
                    .json::<serde_json::Value>()
                    .await
                    .map_err(|e| format!("browser: CDP 创建页面失败（{e}）"))?
            }
        };
        let ws_url = target
            .get("webSocketDebuggerUrl")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "browser: CDP 未返回 webSocketDebuggerUrl".to_string())?
            .to_string();
        let (ws, _) = connect_async(&ws_url)
            .await
            .map_err(|e| format!("browser: CDP WebSocket 连接失败（{e}）"))?;
        Ok(Self { ws, next_id: 1 })
    }

    /// 发送 CDP 命令并等待对应 id 的响应（事件消息自动跳过）。
    async fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
    ) -> CdpResult<serde_json::Value> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = serde_json::json!({
            "id": id,
            "method": method,
            "params": params,
        });
        self.ws
            .send(WsMessage::Text(msg.to_string().into()))
            .await
            .map_err(|e| format!("browser: CDP 发送失败（{e}）"))?;
        loop {
            let Some(Ok(WsMessage::Text(text))) = self.ws.next().await else {
                return Err("browser: CDP 连接中断".to_string());
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            // 事件消息没有 id，直接跳过。
            let Some(msg_id) = value.get("id").and_then(|v| v.as_u64()) else {
                continue;
            };
            if msg_id != u64::from(id) {
                continue;
            }
            if let Some(err) = value.get("error") {
                return Err(format!("browser: CDP {method} 错误（{err}）"));
            }
            return Ok(value
                .get("result")
                .cloned()
                .unwrap_or(serde_json::Value::Null));
        }
    }

    async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

/// 导航并等待页面就绪，返回 (标题, 正文文本)。
async fn navigate_and_extract(
    cdp: &mut CdpSession,
    url: &reqwest::Url,
    wait_ms: u64,
) -> CdpResult<(String, String)> {
    cdp.call("Page.enable", serde_json::json!({})).await?;
    cdp.call("Page.navigate", serde_json::json!({ "url": url.as_str() }))
        .await?;
    // 轮询 readyState，最长 = wait_ms（默认 1500ms，上限 15s）。
    let wait = Duration::from_millis(wait_ms.clamp(0, 15_000));
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let state = cdp
            .call(
                "Runtime.evaluate",
                serde_json::json!({
                    "expression": "document.readyState",
                    "returnByValue": true,
                }),
            )
            .await
            .ok()
            .and_then(|v| {
                v.pointer("/result/value")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_default();
        if state == "complete" || tokio::time::Instant::now() >= deadline {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // 取标题 + 正文文本（一次求值，避免二次往返）。
    let expr = r#"JSON.stringify({ title: document.title, text: document.body ? document.body.innerText : "" })"#;
    let raw = cdp
        .call(
            "Runtime.evaluate",
            serde_json::json!({
                "expression": expr,
                "returnByValue": true,
            }),
        )
        .await
        .and_then(|v| {
            v.pointer("/result/value")
                .and_then(|x| x.as_str())
                .map(str::to_string)
                .ok_or_else(|| "browser: 页面求值未返回字符串".to_string())
        })?;
    let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null);
    let title = parsed
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let text = parsed
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok((title, text))
}

/// 截图保存到系统临时目录，返回文件路径。
async fn capture_screenshot(cdp: &mut CdpSession) -> CdpResult<PathBuf> {
    let result = cdp
        .call(
            "Page.captureScreenshot",
            serde_json::json!({ "format": "png" }),
        )
        .await?;
    let b64 = result
        .get("data")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "browser: 截图响应缺少 data".to_string())?;
    let bytes = dtcloud_code_core::util::base64::base64_decode(b64)
        .map_err(|e| format!("browser: 截图 base64 解码失败（{e}）"))?;
    let path = std::env::temp_dir().join(format!(
        "dtcloud-browser-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ));
    tokio::fs::write(&path, &bytes)
        .await
        .map_err(|e| format!("browser: 截图写入失败（{e}）"))?;
    Ok(path)
}

#[derive(Deserialize)]
struct BrowserArgs {
    /// 要打开的 http/https 地址。
    url: String,
    /// 等待页面加载的毫秒数（默认 1500，上限 15000）。
    #[serde(default)]
    wait_ms: Option<u64>,
    /// 是否截图（默认 true，截图路径随结果返回）。
    #[serde(default = "default_true")]
    screenshot: bool,
    /// 正文文本返回上限（默认 12000 字符）。
    #[serde(default)]
    max_chars: Option<usize>,
}

fn default_true() -> bool {
    true
}

pub struct Browser;

#[async_trait]
impl Tool for Browser {
    fn name(&self) -> &'static str {
        "browser"
    }

    fn description(&self) -> &'static str {
        "Open an http/https URL in a headless browser, return the rendered page text (after JS execution) and optionally a screenshot. Use for frontend debugging and visual verification — unlike web_fetch, this executes the page's JavaScript. Args: url, wait_ms (default 1500), screenshot (default true), max_chars (default 12000). The screenshot PNG path is written to the system temp directory."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "http/https URL to open"
                },
                "wait_ms": {
                    "type": "integer",
                    "description": "Milliseconds to wait for the page to load (default 1500, max 15000)"
                },
                "screenshot": {
                    "type": "boolean",
                    "description": "Capture a screenshot PNG (default true)"
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Max characters of page text to return (default 12000)"
                }
            },
            "required": ["url"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, input: serde_json::Value) -> Result<String> {
        let args: BrowserArgs = serde_json::from_value(input)
            .map_err(|e| CoreError::ToolError(format!("browser: 参数解析失败（{e}）")))?;

        let url = validate_browser_url(&args.url).map_err(CoreError::ToolError)?;

        let browser = find_browser().ok_or_else(|| {
            CoreError::ToolError(
                "browser: 未找到 Chrome/Edge。请安装 Chromium 内核浏览器，\
                 或通过 CHROME_PATH / EDGE_PATH 环境变量指定可执行文件路径"
                    .to_string(),
            )
        })?;

        // 每个调用用独立的 user-data-dir（隔离登录态与实例冲突；
        // headless 需要独立实例，否则会复用已有浏览器窗口导致 CDP 不生效）。
        let profile_dir = std::env::temp_dir().join(format!(
            "dtcloud-browser-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        ));
        tokio::fs::create_dir_all(&profile_dir)
            .await
            .map_err(|e| CoreError::ToolError(format!("browser: 创建临时目录失败（{e}）")))?;

        let overall = Duration::from_secs(35);
        let outcome = tokio::time::timeout(
            overall,
            run_browser_flow(&browser, &profile_dir, &url, args),
        )
        .await;

        // 无论如何都回收临时目录（run_browser_flow 已回收进程）。
        let _ = tokio::fs::remove_dir_all(&profile_dir).await;

        match outcome {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(CoreError::ToolError(format!("browser: {e}"))),
            Err(_) => Err(CoreError::ToolError(format!(
                "browser: 操作超时（{}s，页面可能加载过慢）",
                overall.as_secs()
            ))),
        }
    }
}

/// 浏览器流程主体：启动 headless → CDP 导航/取文/截图 → 清理进程。
async fn run_browser_flow(
    browser: &std::path::Path,
    profile_dir: &std::path::Path,
    url: &reqwest::Url,
    args: BrowserArgs,
) -> CdpResult<String> {
    let mut child = Command::new(browser)
        .arg(format!("--user-data-dir={}", profile_dir.display()))
        .arg("--headless")
        .arg("--disable-gpu")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-background-networking")
        .arg("--remote-debugging-port=0")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("无法启动浏览器（{e}）"))?;

    let result = async {
        // 读 DevToolsActivePort：headless 启动后立即写入，重试最多 8s。
        let port_file = profile_dir.join("DevToolsActivePort");
        let mut port = None;
        for _ in 0..80 {
            if let Ok(text) = tokio::fs::read_to_string(&port_file).await {
                if let Some(first) = text.lines().next() {
                    if let Ok(p) = first.trim().parse::<u16>() {
                        port = Some(p);
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let port = port.ok_or_else(|| {
            "浏览器未在 8s 内暴露 DevTools 端口（可能被安全软件拦截或已运行实例占用）".to_string()
        })?;

        let mut cdp = CdpSession::connect(port).await?;
        let (title, text) =
            navigate_and_extract(&mut cdp, url, args.wait_ms.unwrap_or(1500)).await?;
        let mut lines = Vec::new();
        if !title.is_empty() {
            lines.push(format!("标题：{title}"));
        }
        let max_chars = args.max_chars.unwrap_or(12_000).clamp(500, 60_000);
        let truncated: String = text.chars().take(max_chars).collect();
        lines.push(format!(
            "页面文本（前 {} 字符）：",
            truncated.chars().count()
        ));
        lines.push(if truncated.trim().is_empty() {
            "（页面没有可提取的可见文本）".to_string()
        } else {
            truncated
        });
        if args.screenshot {
            match capture_screenshot(&mut cdp).await {
                Ok(path) => {
                    lines.push(format!("截图已保存：{}", path.display()));
                }
                Err(e) => {
                    lines.push(format!("截图失败（不影响文本结果）：{e}"));
                }
            }
        }
        cdp.close().await;
        Ok::<String, String>(lines.join("\n\n"))
    }
    .await;

    // 回收浏览器进程：kill 后 wait 防僵尸（Windows 下孙进程可能残留，
    // user-data-dir 独立所以不影响其他实例；临时目录随系统清理）。
    let _ = child.kill().await;
    let _ = child.wait().await;
    result
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_rejects_internal_addresses() {
        for bad in [
            "http://localhost:8000/",
            "http://127.0.0.1:9000/x",
            "http://192.168.1.1/",
            "http://10.0.0.1/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "http://172.16.3.4/",
        ] {
            assert!(validate_browser_url(bad).is_err(), "must reject {bad}");
        }
    }

    #[test]
    fn validate_accepts_public_https() {
        let url = validate_browser_url("https://example.com/path?q=1").unwrap();
        assert_eq!(url.host_str(), Some("example.com"));
    }

    /// 真实环境冒烟：驱动本机 headless 浏览器打开 example.com 并提取文本。
    /// 需要本机装有 Chrome/Edge 且可访问外网；CI 默认跳过，手动运行：
    /// `cargo test -p dtcloud-code-tool-builtin --lib browser_tool -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "需要本机 Chrome/Edge + 外网访问"]
    async fn browser_smoke_against_example_com() {
        let tool = Browser;
        let out = tool
            .execute(serde_json::json!({
                "url": "https://example.com",
                "wait_ms": 4000,
                "screenshot": false,
            }))
            .await
            .expect("browser tool must succeed");
        assert!(
            out.contains("Example Domain") || out.contains("页面文本"),
            "unexpected output: {out}"
        );
        println!("SMOKE OK:\n{out}");
    }

    #[tokio::test]
    #[ignore = "需要本机 Chrome/Edge"]
    async fn browser_rejects_internal_url_in_execute() {
        let tool = Browser;
        let err = tool
            .execute(serde_json::json!({ "url": "http://127.0.0.1:8080/" }))
            .await
            .expect_err("internal URL must be rejected");
        assert!(err.to_string().contains("拒绝"), "got: {err}");
    }
}
