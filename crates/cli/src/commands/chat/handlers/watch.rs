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
use notify::Watcher;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// 进程中唯一活跃的 watch 任务（sender 被 drop 即通知后台任务停止）。
static ACTIVE_WATCH: std::sync::OnceLock<Mutex<Option<tokio::sync::watch::Sender<bool>>>> =
    std::sync::OnceLock::new();

fn active_watch() -> &'static Mutex<Option<tokio::sync::watch::Sender<bool>>> {
    ACTIVE_WATCH.get_or_init(|| Mutex::new(None))
}

/// 事件过滤：只关心真实源码文件的修改，跳过构建产物/版本库内部。
/// 独立纯函数便于单测。
fn is_relevant_event(event: &notify::Event) -> bool {
    use notify::EventKind;
    let relevant_kind = matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    );
    if !relevant_kind {
        return false;
    }
    event.paths.iter().any(|p| is_relevant_path(p))
}

fn is_relevant_path(path: &Path) -> bool {
    // 纯词法过滤（不触碰文件系统——单测与真实事件路径都适用）；
    // 真实事件路径基本都是文件，目录创建等目录事件由事件类型兜底。
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .all(|seg| {
            !(seg == ".git"
                || seg == "target"
                || seg == "node_modules"
                || seg == "dist"
                || seg == "build"
                || seg == ".openclaw"
                || seg == ".opencode"
                || seg.starts_with(".") && seg != ".env")
        })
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
        *active_watch().lock().unwrap_or_else(|e| e.into_inner()) = None;
        eprintln!("\x1b[36m已停止 watch。\x1b[0m");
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

    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    *active_watch().lock().unwrap_or_else(|e| e.into_inner()) = Some(cancel_tx);

    eprintln!(
        "\x1b[36mwatch 已启动：{}（文件变更自动执行 `{command}`，/watch off 停止）\x1b[0m",
        cwd.display()
    );

    tokio::spawn(async move {
        // notify 的 handler 在独立线程调用 → 用 std mpsc 桥接到 tokio。
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = match notify::recommended_watcher(move |res| {
            let _ = evt_tx.send(res);
        }) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("\x1b[31mwatch: 无法创建文件监听器（{e}）\x1b[0m");
                return;
            }
        };
        if let Err(e) = watcher.watch(&cwd, notify::RecursiveMode::Recursive) {
            eprintln!("\x1b[31mwatch: 无法监听 {}（{e}）\x1b[0m", cwd.display());
            return;
        }

        let cancel_rx = cancel_rx;
        let mut count: u64 = 0;
        loop {
            // 停止信号优先。
            if cancel_rx.has_changed().unwrap_or(true) && *cancel_rx.borrow() {
                return;
            }
            // 去抖窗口：200ms 内没有新相关事件才结算一次触发。
            let mut pending = false;
            loop {
                match evt_rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(Ok(event)) => {
                        if is_relevant_event(&event) {
                            pending = true;
                        }
                    }
                    Ok(Err(e)) => {
                        eprintln!("\x1b[31mwatch: 监听错误（{e}）\x1b[0m");
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            if pending {
                count += 1;
                eprintln!("\x1b[2m[watch #{count}] 检测到文件变更，执行：{command}\x1b[0m");
                let started = std::time::Instant::now();
                match dtcloud_code_core::system_verify::execute_verify_command(
                    &command,
                    Duration::from_secs(300),
                )
                .await
                {
                    Ok(outcome) => {
                        let status = if outcome.passed { "通过" } else { "失败" };
                        let elapsed = started.elapsed().as_secs_f32();
                        eprintln!(
                            "\x1b[{}m[watch #{count}] 命令{status}（{elapsed:.1}s）\x1b[0m",
                            if outcome.passed { "32" } else { "31" },
                        );
                        if !outcome.output_tail.trim().is_empty() {
                            eprintln!("{}", outcome.output_tail);
                        }
                    }
                    Err(e) => {
                        eprintln!("\x1b[31m[watch #{count}] 命令执行失败：{e}\x1b[0m");
                    }
                }
            }
        }
    });

    SlashCommandResult::Continue
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_build_and_vcs_paths() {
        for bad in [
            "target/debug/dtcode.exe",
            "node_modules/pkg/index.js",
            ".git/objects/abc",
            "webui/dist/assets/x.js",
            ".openclaw/tmp/x.txt",
            "some/dir/build/app.py",
        ] {
            assert!(!is_relevant_path(Path::new(bad)), "must ignore {bad}");
        }
        for good in [
            "src/main.rs",
            "crates/core/src/lib.rs",
            "webui/index.html",
            ".env",
        ] {
            assert!(is_relevant_path(Path::new(good)), "must watch {good}");
        }
    }

    #[test]
    fn filters_non_modify_kinds() {
        use notify::EventKind;
        let access = notify::Event {
            kind: EventKind::Access(notify::event::AccessKind::Read),
            paths: vec![std::path::PathBuf::from("src/main.rs")],
            ..Default::default()
        };
        assert!(!is_relevant_event(&access));
        let modify = notify::Event {
            kind: EventKind::Modify(notify::event::ModifyKind::Data(
                notify::event::DataChange::Content,
            )),
            paths: vec![std::path::PathBuf::from("src/main.rs")],
            ..Default::default()
        };
        assert!(is_relevant_event(&modify));
    }
}
