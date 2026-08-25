//! 系统级验证闭环：模型结束 turn 前强制执行的验证命令。
//!
//! 与提示式 verify nudge（`inject_verify_prompt`，让模型自己跑验证）不同，
//! 本模块由系统直接执行验证命令并把真实结果回灌给模型：
//! 失败 → 模型修复 → 再验证，轮次上限由 `VerifyConfig::max_rounds` 钳制，
//! 通过 → 模型收尾总结。无可用验证命令时调用方降级回 nudge，行为不变。

use std::path::Path;
use std::time::Duration;

/// 一次验证命令的执行结果。
#[derive(Debug, Clone)]
pub struct VerifyOutcome {
    /// 是否通过：退出码 0 且未超时。
    pub passed: bool,
    /// 是否因超时被强制终止（视为失败）。
    pub timed_out: bool,
    /// 合并 stdout/stderr 的尾部（utf8 lossy，已截断到上限内）。
    pub output_tail: String,
}

/// 执行单条验证命令，等待退出或超时。
///
/// Windows 走 `cmd /C <command>`，其余平台走 `sh -c <command>`——与 bash
/// 工具的参数注入防护同思路：命令本身是配置/推断出的常量，不经用户输入。
/// 超时后 kill 子进程并视为失败。stderr 与 stdout 合并后取尾部
/// [`MAX_VERIFY_OUTPUT`] 字符，避免大输出把上下文撑爆。
pub async fn execute_verify_command(
    command: &str,
    timeout: Duration,
) -> Result<VerifyOutcome, String> {
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    let (program, arg) = if cfg!(windows) {
        ("cmd", "/C")
    } else {
        ("sh", "-c")
    };
    let mut child = Command::new(program)
        .arg(arg)
        .arg(command)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to spawn verify command: {e}"))?;

    let mut stdout_task = None;
    let mut stderr_task = None;
    if let Some(mut stdout) = child.stdout.take() {
        stdout_task = Some(tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf).await;
            buf
        }));
    }
    if let Some(mut stderr) = child.stderr.take() {
        stderr_task = Some(tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = stderr.read_to_end(&mut buf).await;
            buf
        }));
    }

    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(e)) => return Err(format!("failed to wait for verify command: {e}")),
        Err(_) => {
            // 超时：kill 子进程。Windows 上 kill 只终止直接子进程，孙进程
            // （如 cmd /C 启动的 ping/powershell）可能继承管道句柄继续运行，
            // 导致 read_to_end 等不到 EOF —— 所以输出收集也要限时（2s），
            // 超时后放弃输出直接返回，避免验证流程被残留进程拖住。
            let _ = child.start_kill();
            let _ = child.wait().await;
            let tail = tokio::time::timeout(
                Duration::from_secs(2),
                collect_tail(stdout_task, stderr_task),
            )
            .await
            .unwrap_or_else(|_| {
                "(output collection timed out after kill; process tree may still be exiting)"
                    .to_string()
            });
            return Ok(VerifyOutcome {
                passed: false,
                timed_out: true,
                output_tail: tail,
            });
        }
    };

    let tail = collect_tail(stdout_task, stderr_task).await;
    Ok(VerifyOutcome {
        passed: status.success(),
        timed_out: false,
        output_tail: tail,
    })
}

/// 合并 stdout/stderr 的尾部输出（各自截断后再拼接，总长不超过上限）。
const MAX_VERIFY_OUTPUT: usize = 2000;

async fn collect_tail(
    stdout_task: Option<tokio::task::JoinHandle<Vec<u8>>>,
    stderr_task: Option<tokio::task::JoinHandle<Vec<u8>>>,
) -> String {
    let mut combined = Vec::new();
    if let Some(task) = stdout_task {
        combined.extend(task.await.unwrap_or_default());
    }
    if let Some(task) = stderr_task {
        combined.extend(task.await.unwrap_or_default());
    }
    let text = String::from_utf8_lossy(&combined);
    let tail: String = text
        .chars()
        .rev()
        .take(MAX_VERIFY_OUTPUT)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    tail
}

/// 从工作区推断默认验证命令（无显式配置时）。
///
/// 规则（保守，避免误伤）：
/// - `Cargo.toml` 存在 → `cargo check --workspace`（任何 Rust 项目均可，比
///   test/build 快且能覆盖类型/借用错误；非 workspace 的 `--workspace` 等价
///   于当前包，行为安全）。
/// - `package.json` 存在且 `scripts` 里有 `typecheck` → `npm run typecheck`；
///   否则有 `check` → `npm run check`（DTBuddy/主流 TS 项目的通用约定，避免
///   臆造不存在的脚本名）。
/// - 其他（Python/DTCloud 等）→ None，调用方回退到提示式 nudge（DTCloud
///   场景已有 `dtcloud_validate` 工具的专项提示注入）。
pub fn infer_verify_command(cwd: &Path) -> Option<String> {
    if cwd.join("Cargo.toml").is_file() {
        return Some("cargo check --workspace".to_string());
    }
    let pkg = cwd.join("package.json");
    if pkg.is_file() {
        if let Ok(text) = std::fs::read_to_string(&pkg) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(scripts) = json.get("scripts") {
                    if scripts.get("typecheck").is_some() {
                        return Some("npm run typecheck".to_string());
                    }
                    if scripts.get("check").is_some() {
                        return Some("npm run check".to_string());
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn verify_command_passes_on_zero_exit() {
        let out = execute_verify_command("echo ok", Duration::from_secs(10))
            .await
            .unwrap();
        assert!(out.passed, "exit 0 must pass");
        assert!(!out.timed_out);
        assert!(out.output_tail.contains("ok"));
    }

    #[tokio::test]
    async fn verify_command_fails_on_nonzero_exit() {
        let out = execute_verify_command("exit 1", Duration::from_secs(10))
            .await
            .unwrap();
        assert!(!out.passed);
        assert!(!out.timed_out);
    }

    #[tokio::test]
    async fn verify_command_fails_on_missing_program() {
        // 子 shell 里执行不存在的命令：退出码非 0 而不是 spawn 失败，
        // 这正好是"验证失败输出可见"的路径。
        let cmd = "definitely-not-a-real-command-xyz";
        let out = execute_verify_command(cmd, Duration::from_secs(10))
            .await
            .unwrap();
        assert!(!out.passed);
    }

    #[tokio::test]
    async fn verify_command_times_out_and_kills() {
        let cmd = if cfg!(windows) {
            "ping -n 30 127.0.0.1 >nul"
        } else {
            "sleep 30"
        };
        let start = std::time::Instant::now();
        let out = execute_verify_command(cmd, Duration::from_millis(500))
            .await
            .unwrap();
        assert!(out.timed_out);
        assert!(!out.passed);
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timeout must kill promptly"
        );
    }

    #[test]
    fn infer_rust_workspace_command() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(
            infer_verify_command(tmp.path()).as_deref(),
            Some("cargo check --workspace")
        );
    }

    #[test]
    fn infer_npm_typecheck_first() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts":{"check":"tsc --noEmit","typecheck":"tsc --noEmit"}}"#,
        )
        .unwrap();
        assert_eq!(
            infer_verify_command(tmp.path()).as_deref(),
            Some("npm run typecheck")
        );
    }

    #[test]
    fn infer_none_when_no_check_script() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("package.json"),
            r#"{"scripts":{"build":"vite build"}}"#,
        )
        .unwrap();
        assert_eq!(infer_verify_command(tmp.path()), None);
    }

    #[test]
    fn infer_none_for_unknown_project() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(infer_verify_command(tmp.path()), None);
        std::fs::write(tmp.path().join("package.json"), "{}").unwrap();
        assert_eq!(infer_verify_command(tmp.path()), None);
    }
}
