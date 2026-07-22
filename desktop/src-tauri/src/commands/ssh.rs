//! SSH 远程开发命令。

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
pub struct SshConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub name: String,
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
        // 密码认证：使用 sshpass
        std::process::Command::new("sshpass")
            .args([
                "-p",
                pwd,
                "ssh",
                "-p",
                &port.to_string(),
                "-o",
                "ConnectTimeout=5",
                "-o",
                "StrictHostKeyChecking=no",
                &target,
                "echo",
                "ok",
            ])
            .output()
            .map_err(|e| {
                format!("SSH 执行失败: {e}（如需密码认证，请先安装 sshpass: apt install sshpass）")
            })?
    } else {
        // 密钥认证
        std::process::Command::new("ssh")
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
    let output = std::process::Command::new("ssh")
        .args([
            "-p",
            &port.to_string(),
            "-o",
            "BatchMode=yes",
            &target,
            &command,
        ])
        .output()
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
    let dir = ".dtcloud-code/ssh";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let config = SshConfig {
        host,
        port,
        user,
        name: name.clone(),
    };
    let json = serde_json::to_string_pretty(&config).map_err(|e| format!("序列化失败: {e}"))?;
    std::fs::write(format!("{dir}/{name}.json"), json).map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 删除 SSH 配置。
#[tauri::command]
pub async fn ssh_delete(name: String) -> Result<(), String> {
    // 防止路径遍历攻击
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.is_empty() {
        return Err("无效的配置名称".to_string());
    }
    let dir = ".dtcloud-code/ssh";
    let path = format!("{dir}/{name}.json");
    if std::path::Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

/// 列出已保存的 SSH 配置。
#[tauri::command]
pub async fn ssh_list() -> Result<Vec<SshConfig>, String> {
    let dir = ".dtcloud-code/ssh";
    let mut configs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(content) = std::fs::read_to_string(entry.path()) {
                if let Ok(cfg) = serde_json::from_str::<SshConfig>(&content) {
                    configs.push(cfg);
                }
            }
        }
    }
    Ok(configs)
}
