//! 调试器命令（Python debugpy 集成）。

use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugBreakpoint {
    pub file: String,
    pub line: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugStackFrame {
    pub function: String,
    pub file: String,
    pub line: u32,
}

#[derive(Serialize, Deserialize, Clone)]
#[allow(dead_code)]
pub struct DebugVariable {
    pub name: String,
    pub value: String,
    pub var_type: String,
}

/// 启动 Python 调试会话。
#[tauri::command]
pub async fn debug_start_python(
    app: AppHandle,
    script_path: String,
    args: Vec<String>,
    cwd: Option<String>,
) -> Result<(), String> {
    let script = Path::new(&script_path);
    if !script.exists() {
        return Err(format!("脚本不存在: {script_path}"));
    }

    let mut cmd = tokio::process::Command::new("python3");
    cmd.arg(&script_path)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动调试失败: {e}"))?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let app_clone = app.clone();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit(
                        "debug-output",
                        serde_json::json!({ "channel": "stdout", "data": data }),
                    );
                }
                Err(_) => break,
            }
        }
    });

    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit(
                            "debug-output",
                            serde_json::json!({ "channel": "stderr", "data": data }),
                        );
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let status = child
        .wait()
        .await
        .map_err(|e| format!("等待进程失败: {e}"))?;
    let _ = app.emit(
        "debug-output",
        serde_json::json!({ "channel": "exit",
            "data": format!("进程退出，返回码: {}", status.code().unwrap_or(-1)) }),
    );
    Ok(())
}

/// 运行测试（pytest）。
#[tauri::command]
pub async fn debug_run_tests(
    app: AppHandle,
    test_path: String,
    cwd: Option<String>,
) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new("python3");
    cmd.args(["-m", "pytest", "-v", &test_path])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd.spawn().map_err(|e| format!("启动测试失败: {e}"))?;
    let stdout = child.stdout.take().ok_or("无法获取 stdout")?;
    let stderr = child.stderr.take();

    let app_clone = app.clone();
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        let mut reader = stdout;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    let data = String::from_utf8_lossy(&buf[..n]).to_string();
                    let _ = app_clone.emit(
                        "debug-output",
                        serde_json::json!({ "channel": "stdout", "data": data }),
                    );
                }
                Err(_) => break,
            }
        }
    });

    if let Some(mut stderr) = stderr {
        let app_clone2 = app.clone();
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            loop {
                match stderr.read(&mut buf).await {
                    Ok(0) => break,
                    Ok(n) => {
                        let data = String::from_utf8_lossy(&buf[..n]).to_string();
                        let _ = app_clone2.emit(
                            "debug-output",
                            serde_json::json!({ "channel": "stderr", "data": data }),
                        );
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let _ = child.wait().await;
    let _ = app.emit(
        "debug-output",
        serde_json::json!({ "channel": "exit", "data": "测试完成" }),
    );
    Ok(())
}
