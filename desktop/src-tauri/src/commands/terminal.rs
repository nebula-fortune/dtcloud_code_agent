//! 集成终端命令。

use std::process::Stdio;
use tauri::{AppHandle, Emitter};

/// 终端 writer 存储。
static TERMINAL_WRITERS: once_cell::sync::Lazy<
    tokio::sync::RwLock<
        std::collections::HashMap<
            u32,
            std::sync::Arc<tokio::sync::Mutex<Option<tokio::process::ChildStdin>>>,
        >,
    >,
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
    let stdin_arc = std::sync::Arc::new(tokio::sync::Mutex::new(Some(stdin)));

    TERMINAL_WRITERS.write().await.insert(id, stdin_arc.clone());

    // 后台读取 stdout 并发到前端
    let app_clone = app.clone();
    let id_clone = id;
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
    let writers = TERMINAL_WRITERS.read().await;
    if let Some(stdin_arc) = writers.get(&id) {
        let mut guard = stdin_arc.lock().await;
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
    TERMINAL_WRITERS.write().await.remove(&id);
    Ok(())
}
