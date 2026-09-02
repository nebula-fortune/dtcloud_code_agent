//! `/watch <命令>`：Aider watch-mode 式文件监听。
//!
//! 监听当前工作区（递归，忽略 .git/target/node_modules/dist 等），文件变更
//! 去抖（200ms 空闲窗口）后自动执行给定命令并把输出实时回显到终端——典型
//! 用法：`/watch cargo test`，agent 每改一次文件测试自动重跑，形成
//! "编辑 → 自动验证"的开发循环；与 core 的系统级验证闭环互补（一个是
//! agent 收尾时系统验证，一个是开发者持续盯跑）。
//!
//! `/watch off` 停止。CLI 单进程单实例（进程级状态）。

use super::*;
use std::sync::Mutex;

/// 进程中唯一活跃的 watch 任务句柄（CLI 单进程单实例）。
static ACTIVE_WATCH: std::sync::OnceLock<Mutex<Option<dtcloud_code_core::watch::WatchHandle>>> =
    std::sync::OnceLock::new();

fn active_watch() -> &'static Mutex<Option<dtcloud_code_core::watch::WatchHandle>> {
    ACTIVE_WATCH.get_or_init(|| Mutex::new(None))
}

pub(super) async fn handle_watch(_ctx: &SlashCtx<'_>, args: &str) -> SlashCommandResult {
    let args = args.trim();
    if args.is_empty() {
        eprintln!(
            "\x1b[33m用法：/watch <命令>（监听工作区文件变更，去抖后执行命令）；/watch off（停止）\x1b[0m"
        );
        return SlashCommandResult::Continue;
    }
    if args == "off" {
        if let Some(handle) = active_watch()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            handle.stop();
            eprintln!("\x1b[36m已停止 watch。\x1b[0m");
        } else {
            eprintln!("\x1b[33m没有运行中的 watch。\x1b[0m");
        }
        return SlashCommandResult::Continue;
    }
    if active_watch()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some()
    {
        eprintln!("\x1b[33m已有 watch 在运行：先 /watch off 再启动新的。\x1b[0m");
        return SlashCommandResult::Continue;
    }

    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => {
            eprintln!("\x1b[31m无法获取当前目录：{e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    let command = args.to_string();

    // 核心循环在 core::watch（与 serve 共用）；CLI 只负责终端回显。
    let display_command = command.clone();
    let (handle, mut rx) = match dtcloud_code_core::watch::spawn_watch(cwd.clone(), command) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("\x1b[31mwatch: {e}\x1b[0m");
            return SlashCommandResult::Continue;
        }
    };
    *active_watch().lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);

    eprintln!(
        "\x1b[36mwatch 已启动：{}（文件变更自动执行 `{display_command}`，/watch off 停止）\x1b[0m",
        cwd.display()
    );

    tokio::spawn(async move {
        while let Some(run) = rx.recv().await {
            if run.seq == 0 {
                eprintln!("\x1b[31mwatch: {}\x1b[0m", run.error.unwrap_or_default());
                continue;
            }
            let status = if run.passed == Some(true) {
                "通过"
            } else {
                "失败"
            };
            eprintln!(
                "\x1b[{}m[watch #{}] 命令{status}（{:.1}s）\x1b[0m",
                if run.passed == Some(true) { "32" } else { "31" },
                run.seq,
                run.elapsed_secs,
            );
            if !run.output_tail.trim().is_empty() {
                eprintln!("{}", run.output_tail);
            }
        }
    });
    SlashCommandResult::Continue
}
