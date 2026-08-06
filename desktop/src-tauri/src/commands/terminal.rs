//! 集成终端命令。

use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter};

struct TerminalProcess {
    stdin: Arc<tokio::sync::Mutex<Option<tokio::process::ChildStdin>>>,
    child: Arc<tokio::sync::Mutex<tokio::process::Child>>,
}

/// 终端进程存储，关闭标签页时需要同时关闭输入流并回收子进程。
static TERMINAL_PROCESSES: once_cell::sync::Lazy<
    tokio::sync::RwLock<std::collections::HashMap<u32, TerminalProcess>>,
> = once_cell::sync::Lazy::new(|| tokio::sync::RwLock::new(std::collections::HashMap::new()));

static TERMINAL_COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 启动终端会话。
#[tauri::command]
pub async fn terminal_create(app: AppHandle, cwd: Option<String>) -> Result<u32, String> {
    use tokio::io::AsyncReadExt;

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into());

    let mut cmd = tokio::process::Command::new(&shell);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .arg("-i");

    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动 shell 失败: {e}"))?;

    let stdin = child.stdin.take().ok_or("无法获取 stdin")?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let id = TERMINAL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let stdin = Arc::new(tokio::sync::Mutex::new(Some(stdin)));
    let child = Arc::new(tokio::sync::Mutex::new(child));

    TERMINAL_PROCESSES.write().await.insert(
        id,
        TerminalProcess {
            stdin: Arc::clone(&stdin),
            child: Arc::clone(&child),
        },
    );

    // 后台读取 stdout 并发到前端
    let app_clone = app.clone();
    let id_clone = id;
    let child_clone = Arc::clone(&child);
    tokio::spawn(async move {
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit(
                        "terminal-output",
                        serde_json::json!({ "id": id_clone, "data": data }),
                    );
                }
                Err(_) => break,
            }
        }
        // stdout EOF 说明 shell 已自行退出（用户敲 exit 等）：从注册表移除
        // 并回收子进程，否则条目和僵尸进程会永久残留（此前只有
        // terminal_kill 路径会清理）。此后 terminal_kill 对该 id 是 no-op。
        if TERMINAL_PROCESSES.write().await.remove(&id_clone).is_some() {
            let _ = child_clone.lock().await.wait().await;
            let _ = app_clone.emit(
                "terminal-exit",
                serde_json::json!({ "id": id_clone }),
            );
        }
    });

    // 后台读取 stderr
    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        let id_clone2 = id;
        tokio::spawn(async move {
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit(
                            "terminal-output",
                            serde_json::json!({ "id": id_clone2, "data": data }),
                        );
                    }
                    Err(_) => break,
                }
            }
        });
    }

    Ok(id)
}

/// 向终端写入数据。
#[tauri::command]
pub async fn terminal_write(id: u32, data: String) -> Result<(), String> {
    let stdin = TERMINAL_PROCESSES
        .read()
        .await
        .get(&id)
        .map(|process| Arc::clone(&process.stdin));
    if let Some(stdin) = stdin {
        let mut guard = stdin.lock().await;
        if let Some(stdin) = guard.as_mut() {
            use tokio::io::AsyncWriteExt;
            stdin
                .write_all(data.as_bytes())
                .await
                .map_err(|e| format!("写入终端失败: {e}"))?;
            stdin.flush().await.ok();
        }
    }
    Ok(())
}

/// 调整终端大小（占位——tokio::process 不支持 PTY resize）。
#[tauri::command]
pub async fn terminal_resize(_id: u32, _cols: u16, _rows: u16) -> Result<(), String> {
    Ok(())
}

/// 关闭终端。
#[tauri::command]
pub async fn terminal_kill(id: u32) -> Result<(), String> {
    let Some(process) = TERMINAL_PROCESSES.write().await.remove(&id) else {
        return Ok(());
    };

    process.stdin.lock().await.take();
    let mut child = process.child.lock().await;
    if child
        .try_wait()
        .map_err(|e| format!("检查终端进程失败: {e}"))?
        .is_none()
    {
        child
            .kill()
            .await
            .map_err(|e| format!("终止终端进程失败: {e}"))?;
    }
    child
        .wait()
        .await
        .map_err(|e| format!("回收终端进程失败: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn killing_unknown_terminal_is_idempotent() {
        terminal_kill(u32::MAX).await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminal_kill_reaps_child_process() {
        let mut command = tokio::process::Command::new("sleep");
        command
            .arg("30")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command.spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let id = TERMINAL_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;

        TERMINAL_PROCESSES.write().await.insert(
            id,
            TerminalProcess {
                stdin: Arc::new(tokio::sync::Mutex::new(Some(stdin))),
                child: Arc::clone(&child),
            },
        );

        terminal_kill(id).await.unwrap();

        assert!(TERMINAL_PROCESSES.read().await.get(&id).is_none());
        assert!(child.lock().await.try_wait().unwrap().is_some());
    }
}
