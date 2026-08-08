//! SSH 远程开发命令。

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub name: String,
}

/// SSH 配置存储目录：基于用户主目录的固定路径（`~/.dtcloud-code/ssh`），
/// 不依赖进程 CWD。与 config crate 的 `dtcloud_data_dir()` 路径保持一致。
fn ssh_config_dir() -> Result<std::path::PathBuf, String> {
    let home = crate::commands::config::home_str();
    if home.is_empty() {
        return Err("无法确定用户主目录（$HOME / %USERPROFILE% 均未设置）".into());
    }
    Ok(std::path::PathBuf::from(home).join(".dtcloud-code").join("ssh"))
}

/// 校验配置名，防止路径穿越（`../`、绝对路径等）。
fn validate_config_name(name: &str) -> Result<(), String> {
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.is_empty() {
        return Err("无效的配置名称".to_string());
    }
    Ok(())
}

/// 测试 SSH 连接。
#[tauri::command]
pub async fn ssh_test(
    host: String,
    port: u16,
    user: String,
    password: Option<String>,
) -> Result<String, String> {
    let target = if user.is_empty() {
        host.clone()
    } else {
        format!("{user}@{host}")
    };

    let output = if let Some(ref pwd) = password {
        // 密码认证：使用 sshpass。密码通过 SSHPASS 环境变量传递（-e），
        // 不出现在命令行参数中，避免被 `ps` 窥探。
        // StrictHostKeyChecking=accept-new：首次连接接受新主机密钥，之后校验，
        // 避免 MITM 同时不至于连不上新主机。
        tokio::process::Command::new("sshpass")
            .env("SSHPASS", pwd)
            .args([
                "-e",
                "ssh",
                "-p",
                &port.to_string(),
                "-o",
                "ConnectTimeout=5",
                "-o",
                "StrictHostKeyChecking=accept-new",
                &target,
                "echo",
                "ok",
            ])
            .output()
            .await
            .map_err(|e| {
                format!("SSH 执行失败: {e}（如需密码认证，请先安装 sshpass: apt install sshpass）")
            })?
    } else {
        // 密钥认证
        tokio::process::Command::new("ssh")
            .args([
                "-p",
                &port.to_string(),
                "-o",
                "ConnectTimeout=5",
                "-o",
                "BatchMode=yes",
                &target,
                "echo",
                "ok",
            ])
            .output()
            .await
            .map_err(|e| format!("SSH 执行失败: {e}（请确保已安装 ssh 客户端）"))?
    };

    if output.status.success() {
        Ok("连接成功".into())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        if stderr.contains("Permission denied") {
            Err("认证失败（密码错误或密钥未配置）".into())
        } else if stderr.contains("Connection refused") {
            Err("连接被拒绝（请检查主机和端口）".into())
        } else if stderr.contains("Connection timed out") {
            Err("连接超时（请检查网络）".into())
        } else {
            Err(format!("连接失败: {stderr}"))
        }
    }
}

/// 在远程主机上执行命令。
#[tauri::command]
pub async fn ssh_exec(
    host: String,
    port: u16,
    user: String,
    command: String,
) -> Result<String, String> {
    let target = if user.is_empty() {
        host.clone()
    } else {
        format!("{user}@{host}")
    };
    // 30 秒超时：远端挂起时返回错误而不是永久占住。
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        tokio::process::Command::new("ssh")
            .args([
                "-p",
                &port.to_string(),
                "-o",
                "BatchMode=yes",
                &target,
                &command,
            ])
            .output(),
    )
    .await
    .map_err(|_| "SSH 执行超时（30 秒）".to_string())?
    .map_err(|e| format!("SSH 执行失败: {e}"))?;

    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();

    if output.status.success() {
        Ok(stdout)
    } else {
        Err(format!("stderr: {stderr}"))
    }
}

/// 保存 SSH 配置。
#[tauri::command]
pub async fn ssh_save(name: String, host: String, port: u16, user: String) -> Result<(), String> {
    validate_config_name(&name)?;
    let dir = ssh_config_dir()?;
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("创建目录失败: {e}"))?;
    let config = SshConfig {
        host,
        port,
        user,
        name: name.clone(),
    };
    let json = serde_json::to_string_pretty(&config).map_err(|e| format!("序列化失败: {e}"))?;
    tokio::fs::write(dir.join(format!("{name}.json")), json)
        .await
        .map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 删除 SSH 配置。
#[tauri::command]
pub async fn ssh_delete(name: String) -> Result<(), String> {
    validate_config_name(&name)?;
    let path = ssh_config_dir()?.join(format!("{name}.json"));
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        tokio::fs::remove_file(&path)
            .await
            .map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

/// 列出已保存的 SSH 配置。
#[tauri::command]
pub async fn ssh_list() -> Result<Vec<SshConfig>, String> {
    let dir = ssh_config_dir()?;
    // 目录遍历 + 文件读取是同步阻塞 IO，移出 tokio worker。
    tokio::task::spawn_blocking(move || {
        let mut configs = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    if let Ok(cfg) = serde_json::from_str::<SshConfig>(&content) {
                        configs.push(cfg);
                    }
                }
            }
        }
        Ok::<_, String>(configs)
    })
    .await
    .map_err(|e| format!("读取 SSH 配置失败: {e}"))?
}
