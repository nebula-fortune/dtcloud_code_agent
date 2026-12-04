//! `dtframe_server` 工具：管理 dtadmin 联调服务（常驻后台进程）。
//!
//! 复刻 dt_frame 自带 `scripts/start-ui.ps1` 的环境约定：
//! - 独立构建目录 `target-ui`：运行中的服务锁着构建产物，与工作区的 `cargo test` 各用一份；
//! - 数据库放在 `target-ui/` 下：绝不写仓库根目录那份已提交的 `dtadmin.db`；
//! - 只监听 127.0.0.1，使用固定的开发密钥。
//!
//! `static/*` 是编译期嵌入、`sql/init*.sql` 在启动时执行：改完必须 `restart`，运行中的服务
//! 不会感知。Actions：`start` / `stop` / `restart` / `status` / `logs`。
//!
//! 进程存活与终止做了跨平台实现：Windows 没有 `/proc` 也没有 `kill -0`，用 `tasklist` /
//! `taskkill /T`（`cargo run` 会再拉起 dtadmin-server.exe，必须整棵树一起结束）。

use crate::dtframe_common::{require_workspace, tail_chars};
use dtcloud_code_core::dtframe::DtFrameWorkspace;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use dtcloud_code_core::util::dtcloud_data_dir_or_temp;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// 与 `scripts/start-ui.ps1` 的默认端口一致。
const DEFAULT_PORT: u16 = 18091;
/// 联调专用密钥：只监听本机回环地址，不用于生产。
const DEV_JWT_SECRET: &str = "dtcode-ui-secret";
/// 提示里的登录密码。dt_frame 的种子密码随版本变过（历史为 admin123），
/// 以工作区 `crates/dtadmin/src/app.rs` 初始化处 `hash_password(...)` 的实际值为准。
const DEV_JWT_PASSWORD_HINT: &str = "Tiger1974";
/// 首次启动要把整个工作区编译进 `target-ui`，给足等待；等不到也不算失败，交给 `status` 轮询。
const READY_WAIT_SECS: u64 = 90;
const STOP_WAIT_SECS: u64 = 8;
const PROBE_TIMEOUT: Duration = Duration::from_millis(500);

/// dtadmin 联调服务管理工具。
pub struct DtframeServer;

impl DtframeServer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtframeServer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 操作：start / stop / restart / status / logs
    action: String,
    /// 端口号（start/restart 时可选，默认 18091）。
    #[serde(default)]
    port: Option<u16>,
    /// 启动前清空联调库（start/restart 时可选）。改了种子数据后需要。
    #[serde(default)]
    reset_db: bool,
}

#[async_trait::async_trait]
impl Tool for DtframeServer {
    fn name(&self) -> &str {
        "dtframe_server"
    }

    fn description(&self) -> &str {
        "Manage the dtadmin dev server of a dt_frame workspace (persistent background process). \
         Actions: `start` — launch `cargo run -p dtadmin --bin dtadmin-server` on 127.0.0.1 \
         with its own build dir (target-ui, so the workspace's cargo check/test keeps working) \
         and its own database; `stop` — stop it; `restart` — stop + start (required after editing \
         static/* or sql/init*.sql, which are baked in at compile/start-up time); \
         `status` — PID, URL and log tail; `logs` — last 50 log lines. \
         Use `start` once per session; it may still be compiling when it returns — poll `status`."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "stop", "restart", "status", "logs"],
                    "description": "start/stop/restart/status/logs"
                },
                "port": {
                    "type": "integer",
                    "description": "HTTP port (default: 18091)"
                },
                "reset_db": {
                    "type": "boolean",
                    "description": "Start with an empty dev database (re-applies seed data)"
                }
            },
            "required": ["action"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;
        let dir = state_dir();
        let port = args.port.unwrap_or(DEFAULT_PORT);
        match args.action.as_str() {
            "start" => {
                let workspace = require_workspace()?;
                start(&workspace, port, args.reset_db, &dir).await
            }
            "stop" => stop(&dir).await,
            "restart" => {
                let workspace = require_workspace()?;
                let stopped = stop(&dir).await?;
                let started = start(&workspace, port, args.reset_db, &dir).await?;
                Ok(format!("{stopped}\n{started}"))
            }
            "status" => status(&dir).await,
            "logs" => Ok(log_tail(&dir, 50).await),
            other => Err(CoreError::ToolError(format!(
                "unknown action '{other}'. Use: start, stop, restart, status, logs"
            ))),
        }
    }
}

/// 联调服务的运行记录：`~/.dtcloud-code/dtframe-server/state.json`。
///
/// 一台机器同一时间只跑一个联调服务；记录里带着所属工作区，换个工作区启动时能识别出来。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ServerState {
    /// cargo 进程的 PID；Windows 上 dtadmin-server.exe 是它的子进程。
    pid: u32,
    /// 所属工作区根（绝对路径）。
    workspace: String,
    port: u16,
}

fn state_dir() -> PathBuf {
    dtcloud_data_dir_or_temp().join("dtframe-server")
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn log_path(dir: &Path) -> PathBuf {
    dir.join("server.log")
}

async fn read_state(path: &Path) -> Option<ServerState> {
    let text = tokio::fs::read_to_string(path).await.ok()?;
    serde_json::from_str(&text).ok()
}

async fn write_state(path: &Path, state: &ServerState) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| CoreError::ToolError(format!("创建状态目录失败: {e}")))?;
    }
    let text = serde_json::to_string_pretty(state)
        .map_err(|e| CoreError::ToolError(format!("序列化运行记录失败: {e}")))?;
    tokio::fs::write(path, text)
        .await
        .map_err(|e| CoreError::ToolError(format!("写入运行记录失败: {e}")))
}

/// 读运行记录并确认进程确实还在；进程已不在的过期记录顺手清掉。
async fn running(dir: &Path) -> Option<ServerState> {
    let path = state_path(dir);
    let state = read_state(&path).await?;
    if pid_alive(state.pid).await {
        return Some(state);
    }
    let _ = tokio::fs::remove_file(&path).await;
    None
}

/// 联调服务的独立构建目录。
fn ui_target_dir(root: &Path) -> PathBuf {
    root.join("target-ui")
}

/// 联调库放在构建目录下：既不污染仓库，`cargo clean` 式的清理也一并带走。
fn ui_db_path(root: &Path) -> PathBuf {
    ui_target_dir(root).join("dtadmin-ui.db")
}

/// SQLite 连接串里的路径用正斜杠：反斜杠会被当成转义，dt_frame 自己的测试也是这么拼的。
fn sqlite_url(path: &Path) -> String {
    format!("sqlite:{}", path.display().to_string().replace('\\', "/"))
}

/// 启动联调服务的环境变量，与 `scripts/start-ui.ps1` 一致。
fn dev_env(root: &Path, port: u16) -> Vec<(String, String)> {
    vec![
        (
            "CARGO_TARGET_DIR".to_string(),
            ui_target_dir(root).display().to_string(),
        ),
        ("DTADMIN_ADDR".to_string(), format!("127.0.0.1:{port}")),
        ("DTADMIN_DB".to_string(), sqlite_url(&ui_db_path(root))),
        ("DTADMIN_JWT_SECRET".to_string(), DEV_JWT_SECRET.to_string()),
    ]
}

/// 路径比较：分隔符与大小写不敏感（Windows 下同一目录可能有多种写法）。
fn same_workspace(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.display()
            .to_string()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_lowercase()
    };
    norm(a) == norm(b)
}

/// 进程是否还活着。Windows 没有 `/proc` 也没有 `kill -0`，用 tasklist 按 PID 过滤。
async fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    if cfg!(windows) {
        Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .await
            .is_ok_and(|o| tasklist_lists_pid(&o.stdout, pid))
    } else {
        // pid_t 是 i32：越界的 u32 会被外部 kill 截断成负数，而 kill(2) 把负 pid 当
        // 进程组、-1 当"全部进程"，`kill -0 4294967295` 反而会成功。装不进 i32 的直接判死。
        if i32::try_from(pid).is_err() {
            return false;
        }
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .output()
            .await
            .is_ok_and(|o| o.status.success())
    }
}

/// `tasklist /FO CSV /NH` 的每行形如 `"dtadmin-server.exe","1234","Console",…`：第二列是 PID。
///
/// 按字节比较：中文 Windows 上输出是 GBK，转成 UTF-8 会失败，而 PID 与分隔符都是 ASCII。
fn tasklist_lists_pid(stdout: &[u8], pid: u32) -> bool {
    stdout.split(|b| *b == b'\n').any(|line| {
        line.split(|b| *b == b',')
            .nth(1)
            .is_some_and(|field| unquote(field.trim_ascii()) == pid.to_string().as_bytes())
    })
}

/// 去掉 CSV 字段两侧的引号（tasklist 的每个字段都带）。
fn unquote(field: &[u8]) -> &[u8] {
    let field = field.strip_prefix(b"\"").unwrap_or(field);
    field.strip_suffix(b"\"").unwrap_or(field)
}

/// 结束进程树。Windows 上 `cargo run` 会再拉起 dtadmin-server.exe，必须整棵树一起结束
/// （`taskkill /T`）；Unix 上 cargo run 直接 exec 成目标进程，结束 PID 本身即可。
async fn kill_tree(pid: u32) -> bool {
    if cfg!(windows) {
        Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output()
            .await
            .is_ok_and(|o| o.status.success())
    } else {
        Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output()
            .await
            .is_ok_and(|o| o.status.success())
    }
}

/// 端口上是否已有服务在监听。
async fn port_open(port: u16) -> bool {
    tokio::time::timeout(
        PROBE_TIMEOUT,
        tokio::net::TcpStream::connect(("127.0.0.1", port)),
    )
    .await
    .is_ok_and(|r| r.is_ok())
}

enum Readiness {
    Listening,
    /// 等待窗口内进程仍在、端口未开：多半还在编译。
    Compiling,
    Exited,
}

async fn wait_ready(pid: u32, port: u16) -> Readiness {
    for _ in 0..READY_WAIT_SECS {
        if port_open(port).await {
            return Readiness::Listening;
        }
        if !pid_alive(pid).await {
            return Readiness::Exited;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Readiness::Compiling
}

async fn start(
    workspace: &DtFrameWorkspace,
    port: u16,
    reset_db: bool,
    dir: &Path,
) -> Result<String> {
    if let Some(state) = running(dir).await {
        return Ok(
            if same_workspace(Path::new(&state.workspace), &workspace.root) {
                format!(
                "⚠ 联调服务已在运行（PID {}，http://127.0.0.1:{}）。改了代码用 dtframe_server(action=\"restart\")。",
                state.pid, state.port
            )
            } else {
                format!(
                "⚠ 联调服务正在为另一个工作区运行（PID {}，{}）。先 dtframe_server(action=\"stop\") 再启动。",
                state.pid, state.workspace
            )
            },
        );
    }
    if port_open(port).await {
        return Ok(format!(
            "❌ 端口 {port} 已被占用，但不是本工具启动的服务：可能是手工跑的 scripts/start-ui.ps1 \
             或残留的 dtadmin-server.exe。\n\
             先结束它再试（Git Bash 里：taskkill //F //IM dtadmin-server.exe），或换一个 port。"
        ));
    }

    let target = ui_target_dir(&workspace.root);
    tokio::fs::create_dir_all(&target)
        .await
        .map_err(|e| CoreError::ToolError(format!("创建 {} 失败: {e}", target.display())))?;
    let db = ui_db_path(&workspace.root);
    if reset_db {
        for suffix in ["", "-wal", "-shm"] {
            let _ = tokio::fs::remove_file(format!("{}{}", db.display(), suffix)).await;
        }
    }
    let log = log_path(dir);
    // 子进程的标准输出只认同步文件句柄：异步打开后交回 std::fs::File。
    let log_file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log)
        .await
        .map_err(|e| CoreError::ToolError(format!("打开日志 {} 失败: {e}", log.display())))?
        .into_std()
        .await;
    let log_err = log_file
        .try_clone()
        .map_err(|e| CoreError::ToolError(format!("复制日志句柄失败: {e}")))?;

    // 默认不 kill_on_drop：服务要活过本次工具调用，由 stop 负责回收。
    let child = Command::new("cargo")
        .args(["run", "-q", "-p", "dtadmin", "--bin", "dtadmin-server"])
        .current_dir(&workspace.root)
        .envs(dev_env(&workspace.root, port))
        .stdin(Stdio::null())
        .stdout(Stdio::from(log_file))
        .stderr(Stdio::from(log_err))
        .spawn()
        .map_err(|e| {
            CoreError::ToolError(format!(
                "无法启动 cargo（{e}）。确认 Rust 工具链已安装并在 PATH 里"
            ))
        })?;
    let state = ServerState {
        pid: child.id().unwrap_or(0),
        workspace: workspace.root.display().to_string(),
        port,
    };
    drop(child);
    write_state(&state_path(dir), &state).await?;

    Ok(match wait_ready(state.pid, port).await {
        Readiness::Listening => format!(
            "✅ dtadmin 联调服务已启动（PID {}）\n\
             - 地址: http://127.0.0.1:{port}（admin / {DEV_JWT_PASSWORD_HINT}）\n\
             - 工作区: {}\n\
             - 构建目录: {}（不锁工作区的 cargo 构建）\n\
             - 数据库: {}\n\
             - 日志: {}\n\n\
             改完 Rust 代码、static/* 或 sql/* 都要 dtframe_server(action=\"restart\") 才生效。\
             停止：dtframe_server(action=\"stop\")",
            state.pid,
            workspace.root.display(),
            target.display(),
            db.display(),
            log.display()
        ),
        Readiness::Compiling => format!(
            "⏳ 联调服务正在启动（PID {}）：首次要把整个工作区编译到 target-ui，可能需要几分钟。\n\
             用 dtframe_server(action=\"status\") 查询，就绪后访问 http://127.0.0.1:{port}。\n\
             日志: {}",
            state.pid,
            log.display()
        ),
        Readiness::Exited => {
            let _ = tokio::fs::remove_file(state_path(dir)).await;
            return Err(CoreError::ToolError(format!(
                "联调服务启动后立即退出（PID {}）。多半是编译错误：先跑 dtframe_validate(action=\"check\")。\n\
                 日志尾部:\n{}",
                state.pid,
                tail_chars(&log_tail(dir, 40).await, 3000)
            )));
        }
    })
}

async fn stop(dir: &Path) -> Result<String> {
    let Some(state) = running(dir).await else {
        return Ok("联调服务未在运行。".to_string());
    };
    if !kill_tree(state.pid).await {
        return Err(CoreError::ToolError(format!(
            "无法结束联调服务（PID {}）。请手动结束：Git Bash 里 taskkill //F //PID {}",
            state.pid, state.pid
        )));
    }
    for _ in 0..STOP_WAIT_SECS {
        if !pid_alive(state.pid).await {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    let _ = tokio::fs::remove_file(state_path(dir)).await;
    Ok(format!("✅ 联调服务已停止（PID {}）", state.pid))
}

async fn status(dir: &Path) -> Result<String> {
    match running(dir).await {
        Some(state) => {
            let base = format!(
                "联调服务运行中（PID {}，工作区 {}）",
                state.pid, state.workspace
            );
            if port_open(state.port).await {
                Ok(format!(
                    "✅ {base}\n可访问 http://127.0.0.1:{}（admin / {DEV_JWT_PASSWORD_HINT}）\n",
                    state.port
                ))
            } else {
                Ok(format!(
                    "⏳ {base}\n端口 {} 还没监听，仍在编译启动；稍后再查。\n\n{}",
                    state.port,
                    log_tail(dir, 15).await
                ))
            }
        }
        None => {
            // 不是本工具启动的（比如手工跑了 start-ui.ps1）：提示而不接管。
            if port_open(DEFAULT_PORT).await {
                return Ok(format!(
                    "本工具没有启动过联调服务，但端口 {DEFAULT_PORT} 上有服务在监听\
                     （手工跑的 scripts/start-ui.ps1？）。它不受本工具管理。"
                ));
            }
            Ok("联调服务未在运行。启动：dtframe_server(action=\"start\")".to_string())
        }
    }
}

async fn log_tail(dir: &Path, lines: usize) -> String {
    let text = tokio::fs::read(log_path(dir)).await.unwrap_or_default();
    tail_lines(&String::from_utf8_lossy(&text), lines)
}

fn tail_lines(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines);
    if start > 0 {
        format!("…（前 {start} 行已省略）\n{}", all[start..].join("\n"))
    } else {
        all.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn dev_env_mirrors_start_ui_script() {
        let root = Path::new(r"D:\ws\dt_frame");
        let env = dev_env(root, 18092);
        let pair = |k: &str| env.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
        // 分隔符随平台（Windows join 出反斜杠、Unix 出正斜杠），统一成正斜杠再比。
        assert_eq!(
            pair("CARGO_TARGET_DIR")
                .as_deref()
                .map(|s| s.replace('\\', "/")),
            Some("D:/ws/dt_frame/target-ui".to_string())
        );
        assert_eq!(pair("DTADMIN_ADDR").as_deref(), Some("127.0.0.1:18092"));
        // 数据库在 target-ui 下，不在仓库根（根目录那份 dtadmin.db 是已提交的文件）。
        assert_eq!(
            pair("DTADMIN_DB").as_deref(),
            Some("sqlite:D:/ws/dt_frame/target-ui/dtadmin-ui.db")
        );
        assert_eq!(pair("DTADMIN_JWT_SECRET").as_deref(), Some(DEV_JWT_SECRET));
    }

    #[test]
    fn sqlite_url_uses_forward_slashes() {
        assert_eq!(sqlite_url(Path::new("/ws/a.db")), "sqlite:/ws/a.db");
    }

    #[test]
    fn same_workspace_tolerates_separator_and_case_differences() {
        assert!(same_workspace(
            Path::new(r"D:\ws\dt_frame"),
            Path::new("d:/ws/dt_frame/")
        ));
        assert!(!same_workspace(Path::new("/ws/a"), Path::new("/ws/b")));
    }

    #[test]
    fn tasklist_output_is_parsed_by_pid_even_in_non_utf8_output() {
        // 中文 Windows 输出 GBK；“没有匹配任务”的提示行第二列不会等于 PID。
        let listed = b"\"dtadmin-server.exe\",\"4312\",\"Console\",\"1\",\"12,345 K\"\r\n";
        assert!(tasklist_lists_pid(listed, 4312));
        assert!(!tasklist_lists_pid(listed, 4313));
        assert!(!tasklist_lists_pid(
            "信息: 没有运行的任务匹配指定标准。\r\n".as_bytes(),
            4312
        ));
    }

    #[test]
    fn tail_lines_keeps_the_last_lines_and_says_how_many_were_skipped() {
        let text = "l1\nl2\nl3\nl4\n";
        assert_eq!(tail_lines(text, 2), "…（前 2 行已省略）\nl3\nl4");
        assert_eq!(tail_lines(text, 10), "l1\nl2\nl3\nl4");
        assert_eq!(tail_lines("", 5), "");
    }

    #[tokio::test]
    async fn state_file_round_trips_and_missing_state_means_not_running() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        assert_eq!(running(dir).await, None);

        let state = ServerState {
            // 当前测试进程：一定活着。
            pid: std::process::id(),
            workspace: "/ws/dt_frame".to_string(),
            port: 18091,
        };
        write_state(&state_path(dir), &state).await.unwrap();
        assert_eq!(read_state(&state_path(dir)).await, Some(state.clone()));
        assert_eq!(running(dir).await, Some(state));
        // 坏掉的记录当作没有。
        tokio::fs::write(state_path(dir), "not json").await.unwrap();
        assert_eq!(running(dir).await, None);
    }

    #[tokio::test]
    async fn stale_state_is_cleaned_up() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        // 不可能存在的 PID：tasklist / kill -0 都认不出来。
        let state = ServerState {
            pid: u32::MAX,
            workspace: "/ws/dt_frame".to_string(),
            port: 18091,
        };
        write_state(&state_path(dir), &state).await.unwrap();
        assert_eq!(running(dir).await, None);
        assert!(!state_path(dir).exists(), "过期记录应被清掉");
    }

    #[tokio::test]
    async fn liveness_and_port_probes_use_real_observable_facts() {
        assert!(
            pid_alive(std::process::id()).await,
            "当前进程应当判定为存活"
        );
        assert!(!pid_alive(u32::MAX).await);
        assert!(!pid_alive(0).await);

        // 占着两个临时端口：一个保持监听（探测应为开），一个随即释放（探测应为关）。
        let held_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let held = held_listener.local_addr().unwrap().port();
        let closed = {
            let released = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            released.local_addr().unwrap().port()
        };
        assert!(port_open(held).await);
        assert!(!port_open(closed).await);
    }

    #[tokio::test]
    async fn stop_and_status_are_honest_when_nothing_runs() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();
        let stopped = stop(dir).await.unwrap();
        assert_eq!(stopped, "联调服务未在运行。");
        let reported = status(dir).await.unwrap();
        assert!(
            reported.contains("未在运行") || reported.contains("有服务在监听"),
            "status 要么说没跑，要么说明端口被别的进程占用：{reported}"
        );
        assert_eq!(log_tail(dir, 5).await, "");
    }

    #[tokio::test]
    async fn start_requires_a_workspace_before_touching_state() {
        let err = DtframeServer::new()
            .execute(serde_json::json!({"action": "start"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("不是 dt_frame 工作区"), "{err}");
    }

    #[test]
    fn schema_is_well_formed() {
        let t = DtframeServer::new();
        assert!(!t.read_only());
        let s = t.schema();
        let enums = s["properties"]["action"]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("action enum"));
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(names, ["start", "stop", "restart", "status", "logs"]);
    }
}
