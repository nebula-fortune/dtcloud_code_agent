//! Aider watch-mode 式文件监听服务（`/watch` 的核心实现，CLI/serve 共用）。
//!
//! 监听工作区（递归，忽略 .git/target/node_modules/dist 等构建产物与隐藏
//! 目录），文件变更去抖（200ms 空闲窗口）后执行给定命令，产出
//! [`WatchRun`] 事件——CLI 把它实时回显到终端；serve 把它聚合为状态接口
//! 供 WebUI 轮询。与系统级验证闭环互补（一个是 agent 收尾时系统验证，
//! 一个是开发者持续盯跑）。
//!
//! 取消语义：[`WatchHandle`] 持有 `CancellationToken`，cancel 后监听循环、
//! 去抖等待与命令执行（内部走 `execute_verify_command` 的取消路径）全部
//! 即时退出。

use std::path::PathBuf;
use std::time::Duration;

use notify::Watcher;
use tokio_util::sync::CancellationToken;

/// 一次变更触发的命令执行记录。
#[derive(Debug, Clone, serde::Serialize)]
pub struct WatchRun {
    /// 触发序号（从 1 递增）。
    pub seq: u64,
    /// 执行的命令。
    pub command: String,
    /// 是否通过；`None` 表示命令未能执行（启动失败等）。
    pub passed: Option<bool>,
    /// 执行耗时（秒）。
    pub elapsed_secs: f32,
    /// 输出尾部（截断），供 UI 展示。
    pub output_tail: String,
    /// 无法执行时的错误描述。
    pub error: Option<String>,
}

/// 活跃 watch 的控制句柄：clone/cancel 共享状态，drop 不停止。
#[derive(Clone)]
pub struct WatchHandle {
    cancel: CancellationToken,
}

impl WatchHandle {
    /// 停止监听循环（幂等）。
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    /// 是否已停止。
    pub fn is_stopped(&self) -> bool {
        self.cancel.is_cancelled()
    }
}

/// 事件过滤：只关心真实源码文件的修改，跳过构建产物/版本库内部。
pub fn is_relevant_event(event: &notify::Event) -> bool {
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

/// 纯词法路径过滤（不触碰文件系统）。隐藏目录/构建产物全部忽略，
/// 仅 `.env` 例外。
pub fn is_relevant_path(path: &std::path::Path) -> bool {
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
                || seg.starts_with('.') && seg != ".env")
        })
}

/// 去抖窗口：200ms 内没有新的相关事件才结算一次触发。
const DEBOUNCE: Duration = Duration::from_millis(200);

/// 启动 watch 服务：监听 `cwd`（递归），变更去抖后执行 `command`，
/// 每次执行产出一条 [`WatchRun`] 推入返回的接收端。监听器创建失败/
/// 目录不可监听时同步返回错误；运行期错误以 `WatchRun.error` 事件表达。
pub fn spawn_watch(
    cwd: PathBuf,
    command: String,
) -> Result<(WatchHandle, tokio::sync::mpsc::UnboundedReceiver<WatchRun>), String> {
    // notify 的 handler 在独立线程调用 → 用 std mpsc 桥接到 tokio 任务。
    let (evt_tx, evt_rx) = std::sync::mpsc::channel::<notify::Result<notify::Event>>();
    let mut watcher = notify::recommended_watcher(move |res| {
        let _ = evt_tx.send(res);
    })
    .map_err(|e| format!("无法创建文件监听器（{e}）"))?;
    watcher
        .watch(&cwd, notify::RecursiveMode::Recursive)
        .map_err(|e| format!("无法监听 {}（{e}）", cwd.display()))?;

    let cancel = CancellationToken::new();
    let handle = WatchHandle {
        cancel: cancel.clone(),
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

    // 事件收集线程：持有 watcher 与 evt_rx（均为同步对象），做 200ms 去抖，
    // 有相关变更时经 fire 通道通知异步任务。stop_flag 由异步任务在取消时
    // 置位，本线程最多再等一个去抖窗口即退出。
    let stop_flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let thread_stop = std::sync::Arc::clone(&stop_flag);
    let (fire_tx, mut fire_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let thread_tx = tx.clone();
    std::thread::spawn(move || {
        // watcher 移进线程保活：drop 即停止操作系统层监听。
        let _watcher = watcher;
        while !thread_stop.load(std::sync::atomic::Ordering::SeqCst) {
            let mut pending = false;
            loop {
                match evt_rx.recv_timeout(DEBOUNCE) {
                    Ok(Ok(event)) => {
                        if is_relevant_event(&event) {
                            pending = true;
                        }
                    }
                    Ok(Err(e)) => {
                        let _ = thread_tx.send(WatchRun {
                            seq: 0,
                            command: String::new(),
                            passed: None,
                            elapsed_secs: 0.0,
                            output_tail: String::new(),
                            error: Some(format!("监听错误（{e}）")),
                        });
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            if pending && fire_tx.send(()).is_err() {
                return;
            }
        }
    });

    // 异步执行任务：等待触发/取消，命令执行走 execute_verify_command
    // 的取消路径。
    tokio::spawn(async move {
        let mut count: u64 = 0;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    stop_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
                _ = fire_rx.recv() => {}
            }
            count += 1;
            let started = std::time::Instant::now();
            let run = match crate::system_verify::execute_verify_command(
                &command,
                Duration::from_secs(300),
            )
            .await
            {
                Ok(outcome) => WatchRun {
                    seq: count,
                    command: command.clone(),
                    passed: Some(outcome.passed),
                    elapsed_secs: started.elapsed().as_secs_f32(),
                    output_tail: outcome.output_tail,
                    error: None,
                },
                Err(e) => WatchRun {
                    seq: count,
                    command: command.clone(),
                    passed: None,
                    elapsed_secs: started.elapsed().as_secs_f32(),
                    output_tail: String::new(),
                    error: Some(e.to_string()),
                },
            };
            // 接收端已关闭（CLI 退出/serve 停止跟踪）时直接结束。
            if tx.send(run).is_err() {
                cancel.cancel();
                return;
            }
        }
    });

    Ok((handle, rx))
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
            assert!(
                !is_relevant_path(std::path::Path::new(bad)),
                "must ignore {bad}"
            );
        }
        for good in [
            "src/main.rs",
            "crates/core/src/lib.rs",
            "webui/index.html",
            ".env",
        ] {
            assert!(
                is_relevant_path(std::path::Path::new(good)),
                "must watch {good}"
            );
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
