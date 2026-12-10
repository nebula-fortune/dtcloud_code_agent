//! `dtcloud_server` 工具：管理 DTCloud 常驻开发服务器。
//!
//! DTCloud 开发需要常驻 server（不是每次改完代码都 --stop-after-init）。
//! 启动时带 --dev=reload,qweb,xml 实现文件修改自动重载：
//! - Python 代码修改 → inotify/watchdog 监听 → 自动 reload 模型注册表
//! - XML 视图修改 → --dev=xml 从文件读取而非数据库缓存
//! - QWeb 模板修改 → --dev=qweb 从文件读取
//!
//! Actions:
//! - `start`  — 启动 dev server（后台进程，热重载模式）
//! - `stop`   — 停止 dev server
//! - `status` — 查看运行状态（PID/端口/日志尾部）

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::{CoreError, Result};
use serde::Deserialize;
use std::process::Stdio;
use tokio::process::Command;

/// PID 文件路径：~/.dtcloud-code/dtcloud/.dtcode-server.pid
fn pid_file() -> std::path::PathBuf {
    dtcloud::dtcloud_base_path().join(".dtcode-server.pid")
}

/// 日志文件路径：~/.dtcloud-code/dtcloud/.dtcode-server.log
fn log_file() -> std::path::PathBuf {
    dtcloud::dtcloud_base_path().join(".dtcode-server.log")
}

/// DTCloud dev server 管理工具。
pub struct DtcloudServer;

impl DtcloudServer {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtcloudServer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 操作：start / stop / status / restart / logs
    action: String,
    /// 端口号（start 时可选，默认 8069）。
    #[serde(default)]
    port: Option<u16>,
    /// 数据库名（start 时可选，默认从 dtcloud.conf 读取）。
    #[serde(default)]
    database: Option<String>,
}

#[async_trait::async_trait]
impl dtcloud_code_core::tool::Tool for DtcloudServer {
    fn name(&self) -> &str {
        "dtcloud_server"
    }

    fn description(&self) -> &str {
        "Manage the DTCloud development server (persistent background process). \
         Actions: `start` — launch dev server with --dev=reload,qweb,xml (hot-reload); \
         `stop` — stop the running server; `restart` — stop + start (use after \
         adding/removing modules or changing manifest depends); \
         `status` — check if running + show recent logs; \
         `logs` — show last 50 log lines (check for errors after edits); \
         `db` — live PostgreSQL status (installed / service up / user & database ready). \
         Use `start` once at session begin, then edit code freely (auto-reload). \
         Use `restart` after structural changes (new fields/tables, manifest depends)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["start", "stop", "restart", "status", "logs", "db"],
                    "description": "start/stop/restart/status/logs/db"
                },
                "port": {
                    "type": "integer",
                    "description": "HTTP port (default 8069)"
                },
                "database": {
                    "type": "string",
                    "description": "Database name (default: from dtcloud.conf)"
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

        if !dtcloud::detect_dtcloud() {
            return Err(CoreError::ToolError(
                "DTCloud framework not installed. Run `dtcode init dtcloud` first.".into(),
            ));
        }

        match args.action.as_str() {
            "start" => start_server(args.port, args.database).await,
            "stop" => stop_server().await,
            "restart" => restart_server(args.port, args.database).await,
            "status" => server_status().await,
            "logs" => server_logs(50).await,
            // 数据库状态按需查询（原先进 system prompt 的静态快照，服务启停/
            // 建库后就不准了）。`database_info` 内含 psql 子进程与连接试探，
            // 属阻塞调用，放阻塞线程。
            "db" => {
                let info = tokio::task::spawn_blocking(dtcloud::database_info)
                    .await
                    .map_err(|e| {
                        CoreError::ToolError(format!("database probe task failed: {e}"))
                    })?;
                Ok(info.unwrap_or_else(|| {
                    "数据库状态未知：未检测到 PostgreSQL 安装或 dtcloud.conf 配置。".to_string()
                }))
            }
            other => Err(CoreError::ToolError(format!(
                "unknown action '{other}'. Use: start, stop, restart, status, logs, db"
            ))),
        }
    }
}

/// 读取已运行 server 的 PID（如果存在且进程活着）。
async fn read_running_pid() -> Option<u32> {
    let pid_str = tokio::fs::read_to_string(pid_file()).await.ok()?;
    let pid: u32 = pid_str.trim().parse().ok()?;
    // Linux /proc 检测进程是否存在
    if tokio::fs::try_exists(format!("/proc/{pid}"))
        .await
        .unwrap_or(false)
    {
        return Some(pid);
    }
    // macOS/其他: 尝试 kill -0（标准库不直接支持，用 Command 兜底）
    let alive = Command::new("kill")
        .args(["-0", &pid.to_string()])
        .output()
        .await
        .map(|o| o.status.success())
        .unwrap_or(false);
    if alive {
        return Some(pid);
    }
    // 进程已死，清理 stale PID 文件
    let _ = tokio::fs::remove_file(pid_file()).await;
    None
}

/// 启动 dev server。
async fn start_server(port: Option<u16>, database: Option<String>) -> Result<String> {
    // 检查是否已有 server 在运行
    if let Some(pid) = read_running_pid().await {
        return Ok(format!(
            "⚠ DTCloud dev server 已在运行 (PID: {pid})。\n\
             先用 `dtcloud_server(action=\"stop\")` 停止，或直接编辑代码（热重载已生效）。"
        ));
    }

    let framework = dtcloud::dtcloud_base_path();
    let venv_python = framework.join(".venv").join("bin").join("python");
    let odoo_bin = framework.join("odoo-bin");
    let port = port.unwrap_or(8069);
    let db_name = match database {
        Some(d) => d,
        None => read_db_name()
            .await
            .unwrap_or_else(|| "dtcloud_dev".to_string()),
    };

    // 清空旧日志
    let _ = tokio::fs::write(log_file(), "").await;

    // 启动参数：--dev=reload,qweb,xml 实现热重载
    let log_path = log_file();
    let child = Command::new(&venv_python)
        .arg(odoo_bin.to_string_lossy().as_ref())
        .arg("-d")
        .arg(&db_name)
        .arg("--addons-path")
        .arg("addons,addons_ai")
        .arg("--dev=reload,qweb,xml")
        .arg("--http-port")
        .arg(port.to_string())
        .arg("--db_host")
        .arg("127.0.0.1")
        .arg("--db_user")
        .arg("dtcloud")
        .arg("--db_password")
        .arg("dtcloud")
        .arg("--logfile")
        .arg(log_path.to_string_lossy().as_ref())
        .current_dir(&framework)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| CoreError::ToolError(format!("启动 dev server 失败: {e}")))?;

    let pid = child.id().unwrap_or(0);
    // 等待一段时间检查是否立即崩溃（DTCloud 加载大量模块需要几秒）
    tokio::time::sleep(tokio::time::Duration::from_secs(5)).await;

    // 检查进程是否还活着
    if tokio::fs::try_exists(format!("/proc/{pid}"))
        .await
        .unwrap_or(false)
        || pid == 0
    {
        // 写入 PID 文件
        tokio::fs::write(pid_file(), pid.to_string())
            .await
            .map_err(|e| CoreError::ToolError(format!("写入 PID 文件失败: {e}")))?;

        // detach 子进程（不 wait）
        std::mem::forget(child);

        Ok(format!(
            "✅ DTCloud dev server 已启动 (PID: {pid})\n\n\
             - **端口**: http://localhost:{port}\n\
             - **数据库**: {db_name}\n\
             - **热重载**: 已启用（--dev=reload,qweb,xml）\n\
             - **日志**: {log_path}\n\n\
             现在编辑代码后无需重启，服务器会自动检测文件变更并重载：\n\
             - Python 代码修改 → 自动重载模型注册表\n\
             - XML 视图修改 → 从文件读取（非数据库缓存）\n\
             - QWeb 模板修改 → 从文件读取\n\n\
             安装新模块: `dtcloud_validate(action=\"install\", module=\"xxx\")`\n\
             停止服务器: `dtcloud_server(action=\"stop\")`",
            log_path = log_path.display(),
        ))
    } else {
        // 进程已退出，读取日志
        let log = tokio::fs::read_to_string(log_file())
            .await
            .unwrap_or_default();
        let tail: String = log
            .chars()
            .rev()
            .take(2000)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        Err(CoreError::ToolError(format!(
            "dev server 启动后立即退出 (PID: {pid})。\n\
             可能原因: 数据库未启动、端口被占、模块加载错误。\n\n\
             日志尾部:\n{tail}"
        )))
    }
}

/// 停止 dev server。
async fn stop_server() -> Result<String> {
    match read_running_pid().await {
        Some(pid) => {
            // 用 kill 命令发 SIGTERM（跨平台兼容）
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .output()
                .await;
            // 等待进程退出
            tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;
            let _ = tokio::fs::remove_file(pid_file()).await;
            Ok(format!("✅ DTCloud dev server 已停止 (PID: {pid})"))
        }
        None => Ok("dev server 未在运行。".to_string()),
    }
}

/// 查看 server 状态。
async fn server_status() -> Result<String> {
    match read_running_pid().await {
        Some(pid) => {
            let log = tokio::fs::read_to_string(log_file())
                .await
                .unwrap_or_default();
            // 取最后 30 行
            let lines: Vec<&str> = log.lines().collect();
            let tail: String = if lines.len() > 30 {
                lines[lines.len() - 30..].join("\n")
            } else {
                log.clone()
            };
            // 检测日志中的错误
            let has_error = tail.to_lowercase().contains("traceback")
                || tail.to_lowercase().contains("error")
                || tail.to_lowercase().contains("critical");
            let status_line = if has_error {
                "⚠ 运行中，但日志检测到错误（建议查看 logs）"
            } else {
                "✅ 运行正常"
            };
            Ok(format!(
                "{status_line} (PID: {pid})\n\n\
                 **最近日志** (最后 30 行):\n```\n{tail}\n```"
            ))
        }
        None => Ok(
            "⏸ DTCloud dev server 未运行。\n用 `dtcloud_server(action=\"start\")` 启动。"
                .to_string(),
        ),
    }
}

/// 重启 server（stop + start）。
async fn restart_server(port: Option<u16>, database: Option<String>) -> Result<String> {
    // 如果 server 正在运行，先停止
    if read_running_pid().await.is_some() {
        stop_server().await?;
        tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
    }
    // 重新启动
    start_server(port, database).await
}

/// 查看最近日志（指定行数）。
async fn server_logs(lines: usize) -> Result<String> {
    let log = tokio::fs::read_to_string(log_file())
        .await
        .unwrap_or_default();
    let all_lines: Vec<&str> = log.lines().collect();
    let n = lines.min(all_lines.len());
    let tail = if all_lines.len() > n {
        all_lines[all_lines.len() - n..].join("\n")
    } else {
        log.clone()
    };
    // 高亮错误行
    let formatted: String = tail
        .lines()
        .map(|line| {
            let lower = line.to_lowercase();
            if lower.contains("error") || lower.contains("traceback") || lower.contains("critical")
            {
                format!("🔴 {line}")
            } else if lower.contains("warning") {
                format!("🟡 {line}")
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");

    Ok(format!("**最近 {n} 行日志**:\n```\n{formatted}\n```"))
}

/// 从 dtcloud.conf 读取数据库名。
async fn read_db_name() -> Option<String> {
    let conf = tokio::fs::read_to_string(dtcloud::dtcloud_base_path().join("dtcloud.conf"))
        .await
        .ok()?;
    for line in conf.lines() {
        let line = line.trim();
        if let Some((key, val)) = line.split_once('=') {
            if key.trim() == "db_name" {
                let v = val.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::tool::Tool;

    #[test]
    fn pid_file_lives_under_dtcloud_base_path() {
        let p = pid_file();
        let base = dtcloud_code_core::dtcloud::dtcloud_base_path();
        assert!(
            p.starts_with(&base),
            "pid_file 应在 dtcloud_base_path 下，实际 {p:?} vs base {base:?}"
        );
        assert_eq!(
            p.file_name().and_then(|n| n.to_str()),
            Some(".dtcode-server.pid")
        );
    }

    #[test]
    fn log_file_lives_under_dtcloud_base_path() {
        let p = log_file();
        let base = dtcloud_code_core::dtcloud::dtcloud_base_path();
        assert!(p.starts_with(&base));
        assert_eq!(
            p.file_name().and_then(|n| n.to_str()),
            Some(".dtcode-server.log")
        );
    }

    #[test]
    fn tool_schema_is_well_formed() {
        let t = DtcloudServer::new();
        let s = t.schema();
        assert!(s.is_object());
        let props = s
            .get("properties")
            .and_then(|p| p.as_object())
            .expect("properties");
        let action = props
            .get("action")
            .and_then(|p| p.as_object())
            .expect("action obj");
        let enums = action
            .get("enum")
            .and_then(|e| e.as_array())
            .expect("enum array");
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        for need in ["start", "stop", "restart", "status", "logs"] {
            assert!(
                names.contains(&need),
                "schema action 缺少 {need}，实际: {names:?}"
            );
        }
    }

    /// execute 的前置守卫：DTCloud 未安装时直接返回可诊断错误，
    /// 而不是 panic 或 spawn 一个找不到的子进程。
    #[tokio::test]
    async fn execute_without_dtcloud_installation_returns_clear_error() {
        // 本工作区没有 ~/.dtcloud-code/dtcloud/.git → detect_dtcloud() 为 false。
        // 如果恰好装了，断言会失败——提醒维护者换分支。
        if dtcloud_code_core::dtcloud::detect_dtcloud() {
            // 跳过本测试（环境已装 DTCloud）
            return;
        }
        let t = DtcloudServer::new();
        let args = serde_json::json!({"action": "status"});
        let err = t
            .execute(args)
            .await
            .expect_err("未装 DTCloud 时 status 必须报错");
        let msg = err.to_string();
        assert!(
            msg.contains("DTCloud") || msg.contains("dtcloud"),
            "错误信息应提到 DTCloud 引导用户装，实际: {msg}"
        );
    }

    #[test]
    fn unknown_action_rejected_at_schema_or_execute() {
        let t = DtcloudServer::new();
        let s = t.schema();
        // schema 没列 `frobnicate` → execute 路径会用 unknown action 错误兜底。
        // 我们在 schema 层断言，确保将来加新 action 时不忘更新枚举。
        let props = s.get("properties").and_then(|p| p.as_object()).unwrap();
        let action = props.get("action").and_then(|p| p.as_object()).unwrap();
        let enums = action.get("enum").and_then(|e| e.as_array()).unwrap();
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        assert!(!names.contains(&"frobnicate"));
    }
}
