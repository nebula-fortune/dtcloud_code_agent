//! 项目环境命令。

use dtcloud_code_core::util::{dtcloud_data_dir, normalize_display_path};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

const LAST_PROJECT_PATH_FILE: &str = "last_project_path";

/// 返回保存上次项目路径的文件路径（`~/.dtcloud-code/last_project_path`）。
fn last_project_path_file() -> Option<PathBuf> {
    dtcloud_data_dir().map(|d| d.join(LAST_PROJECT_PATH_FILE))
}

/// 持久化上次成功打开的项目路径，下次启动时自动恢复。
async fn save_last_project_path(path: &str) {
    if let Some(file) = last_project_path_file() {
        if let Some(parent) = file.parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let _ = tokio::fs::write(&file, path).await;
    }
}

/// 读取上次成功打开的项目路径（同步版本，供启动恢复使用）。
fn load_last_project_path_sync() -> Option<String> {
    let file = last_project_path_file()?;
    let bytes = std::fs::read(&file).ok()?;
    let path = String::from_utf8(bytes).ok()?;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.to_string())
}

/// 启动时尝试恢复上次打开的项目路径。
/// 仅在当前工作目录无法识别为有效项目目录时执行（避免覆盖 CLI/脚本显式指定的 cwd）。
pub fn restore_last_project_path() {
    if let Some(path) = load_last_project_path_sync() {
        if std::fs::metadata(&path)
            .map(|m| m.is_dir())
            .unwrap_or(false)
        {
            let _ = std::env::set_current_dir(&path);
        }
    }
}

/// 获取当前工作目录（用于 # 上下文引用）。
/// 返回前经 `normalize_display_path` 去掉 Windows `\\?\` verbatim 前缀，
/// 否则切换过项目后状态栏/资源管理器会显示 `\\?\D:\...` 的怪路径。
#[tauri::command]
pub async fn get_project_path() -> Result<String, String> {
    std::env::current_dir()
        .map(|p| normalize_display_path(&p))
        .map_err(|e| format!("无法获取工作目录: {e}"))
}

/// 切换项目根目录（资源管理器「打开项目」）：校验后把进程工作目录切到所选路径。
/// agent 沙箱 / chat / solo / # 上下文引用都在构建时惰性读 current_dir()，
/// 切换后下一条消息起自动锚定到新项目；返回去掉 verbatim 前缀的新根路径。
#[tauri::command]
pub async fn set_project_path(path: String) -> Result<String, String> {
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|e| format!("无法访问目录 {path}: {e}"))?;
    if !meta.is_dir() {
        return Err(format!("{path} 不是目录"));
    }
    let canonical = tokio::fs::canonicalize(&path)
        .await
        .map_err(|e| format!("解析路径失败 {path}: {e}"))?;
    std::env::set_current_dir(&canonical).map_err(|e| format!("切换工作目录失败: {e}"))?;
    let display = normalize_display_path(&canonical);
    save_last_project_path(&display).await;
    Ok(display)
}

/// 生成当前工作区的内容指纹，供 Plan -> Build 交接前检测上下文是否过期。
///
/// Git 仓库以 HEAD、完整状态和相对 HEAD 的二进制 diff 为主体；未跟踪文件额外
/// 哈希内容，避免文件名和大小不变时漏检。非 Git 目录返回明确错误，不让调用方
/// 在无法证明上下文一致时继续写入。
#[tauri::command]
pub async fn workspace_fingerprint() -> Result<String, String> {
    tokio::task::spawn_blocking(|| {
        let root = std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
        workspace_fingerprint_at(&root)
    })
    .await
    .map_err(|e| format!("计算工作区指纹失败: {e}"))?
}

pub(crate) fn workspace_fingerprint_at(root: &Path) -> Result<String, String> {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .map_err(|e| format!("无法运行 git: {e}"))
    };

    let inside = git(&["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() || inside.stdout != b"true\n" {
        return Err("当前目录不是 Git 工作区，无法安全应用计划".into());
    }

    let head = git(&["rev-parse", "--verify", "HEAD"])?;
    let status = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
    let unstaged = git(&["diff", "--binary", "--"])?;
    let staged = git(&["diff", "--cached", "--binary", "--"])?;
    if !status.status.success() || !unstaged.status.success() || !staged.status.success() {
        return Err("读取 Git 工作区状态失败".into());
    }

    let mut hasher = Sha256::new();
    hasher.update(b"dtcloud-plan-workspace-v1\0");
    hasher.update(&head.stdout);
    hasher.update(&status.stdout);
    hasher.update(&unstaged.stdout);
    hasher.update(&staged.stdout);

    for entry in status.stdout.split(|byte| *byte == 0) {
        if !entry.starts_with(b"?? ") {
            continue;
        }
        let relative = String::from_utf8_lossy(&entry[3..]);
        let path = root.join(relative.as_ref());
        if path.is_file() {
            let content = std::fs::read(&path)
                .map_err(|e| format!("读取未跟踪文件 {} 失败: {e}", path.display()))?;
            hasher.update(relative.as_bytes());
            hasher.update([0]);
            hasher.update(content);
        }
    }

    Ok(hex::encode(hasher.finalize()))
}

/// 检查 DTCloud 环境状态（PostgreSQL + 框架 + venv）。
#[tauri::command]
pub async fn check_dtcloud_environment() -> Result<serde_json::Value, String> {
    tokio::task::spawn_blocking(|| {
        let dtcloud_installed = dtcloud_code_core::dtcloud::detect_dtcloud();
        let db_status = dtcloud_code_core::dtcloud::detect_database();
        let venv_ok = dtcloud_code_core::dtcloud::dtcloud_base_path()
            .join(".venv")
            .join("bin")
            .join("python")
            .exists();

        serde_json::json!({
            "dtcloud_installed": dtcloud_installed,
            "db_available": db_status.psql_available,
            "db_running": db_status.service_running,
            "db_user_exists": db_status.user_exists,
            "db_exists": db_status.database_exists,
            "db_ready": db_status.is_ready(),
            "venv_ok": venv_ok,
        })
    })
    .await
    .map_err(|e| format!("检查 DTCloud 环境失败: {e}"))
}

/// 配置 DTCloud 数据库连接。
/// 支持三种模式：
///   - config: 用户提供已有的数据库连接信息
///   - auto: 自动安装 PostgreSQL
///   - skip: 跳过数据库设置（仅限只读操作）
#[tauri::command]
pub async fn setup_dtcloud_database(
    mode: String,
    db_host: Option<String>,
    db_port: Option<String>,
    db_user: Option<String>,
    db_password: Option<String>,
    db_name: Option<String>,
) -> Result<String, String> {
    match mode.as_str() {
        "config" => {
            // 用户提供已有数据库信息 → 写入 dtcloud.conf
            let conf_path = dtcloud_code_core::dtcloud::dtcloud_base_path().join("dtcloud.conf");
            let existing = tokio::fs::read_to_string(&conf_path)
                .await
                .unwrap_or_default();
            let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();

            // 更新或追加配置
            let updates = [
                ("db_host", db_host.as_deref().unwrap_or("127.0.0.1")),
                ("db_port", db_port.as_deref().unwrap_or("5432")),
                ("db_user", db_user.as_deref().unwrap_or("dtcloud")),
                ("db_password", db_password.as_deref().unwrap_or("dtcloud")),
                ("db_name", db_name.as_deref().unwrap_or("dtcloud_dev")),
            ];
            for (key, val) in &updates {
                let found = lines.iter_mut().find(|l| l.trim().starts_with(key));
                if let Some(line) = found {
                    *line = format!("{key} = {val}");
                } else {
                    lines.push(format!("{key} = {val}"));
                }
            }
            tokio::fs::write(&conf_path, lines.join("\n"))
                .await
                .map_err(|e| format!("写入数据库配置失败: {e}"))?;
            Ok("✅ 数据库连接信息已保存".into())
        }
        "auto" => {
            // 自动安装 PostgreSQL + 创建用户和数据库
            tokio::task::spawn_blocking(|| {
                if dtcloud_code_core::dtcloud::try_install_postgresql() {
                    let _ = dtcloud_code_core::dtcloud::create_database_user();
                    Ok("✅ PostgreSQL 已安装并配置完成".into())
                } else {
                    Err("❌ 自动安装 PostgreSQL 失败，请手动安装后重试".into())
                }
            })
            .await
            .map_err(|e| format!("安装 PostgreSQL 任务失败: {e}"))?
        }
        "skip" => {
            Ok("⏸ 已跳过数据库设置。部分功能（模块安装/更新）不可用，只读操作不受影响。".into())
        }
        _ => Err(format!("未知模式: {mode}，支持: config / auto / skip")),
    }
}

/// 配置 DTCloud 框架路径。
/// 支持三种模式：
///   - config: 用户指定已有的框架路径
///   - auto: 自动克隆 DTCloud 框架
///   - skip: 跳过框架设置（仅限普通代码编辑）
#[tauri::command]
pub async fn setup_dtcloud_framework(mode: String, path: Option<String>) -> Result<String, String> {
    match mode.as_str() {
        "config" => {
            let framework_path = path.ok_or("请提供框架路径")?;
            let p = std::path::Path::new(&framework_path);
            if !tokio::fs::try_exists(p.join("odoo-bin"))
                .await
                .unwrap_or(false)
                && !tokio::fs::try_exists(p.join("__manifest__.py"))
                    .await
                    .unwrap_or(false)
            {
                return Err(
                    "指定路径下未找到 DTCloud 框架（缺少 odoo-bin 或 __manifest__.py）".into(),
                );
            }
            // 写入 dtcloud.conf 或创建 symlink 指向框架路径
            let code_dir = dtcloud_code_core::dtcloud::dtcloud_code_dir_required();
            tokio::fs::write(code_dir.join("framework_path"), &framework_path)
                .await
                .map_err(|e| format!("写入框架路径失败: {e}"))?;
            Ok(format!("✅ DTCloud 框架路径已配置: {framework_path}"))
        }
        "auto" => tokio::task::spawn_blocking(|| {
            dtcloud_code_core::dtcloud::clone_dtcloud()?;
            dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();
            Ok::<_, String>("✅ DTCloud 框架已自动安装完成".into())
        })
        .await
        .map_err(|e| format!("安装 DTCloud 框架任务失败: {e}"))?,
        "skip" => Ok(
            "⏸ 已跳过 DTCloud 框架设置。仅支持普通代码编辑，DTCloud 模块开发功能不可用。".into(),
        ),
        _ => Err(format!("未知模式: {mode}，支持: config / auto / skip")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 成功路径会 set_current_dir 改进程全局状态，并行测试下不安全；
    // 这里只覆盖校验逻辑（都在改 cwd 之前返回）。
    #[tokio::test]
    async fn set_project_path_rejects_missing_dir() {
        let err = set_project_path("/nonexistent/dtcloud-should-not-exist-9x7".into())
            .await
            .unwrap_err();
        assert!(err.contains("无法访问目录"));
    }

    #[tokio::test]
    async fn set_project_path_rejects_file() {
        let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml").to_string();
        let err = set_project_path(manifest).await.unwrap_err();
        assert!(err.contains("不是目录"));
    }

    #[test]
    fn workspace_fingerprint_detects_same_size_untracked_content_change() {
        let tmp = tempfile::TempDir::new().unwrap();
        let init = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(tmp.path())
            .status()
            .unwrap();
        assert!(init.success());

        let file = tmp.path().join("draft.txt");
        std::fs::write(&file, "alpha").unwrap();
        let before = workspace_fingerprint_at(tmp.path()).unwrap();
        std::fs::write(&file, "bravo").unwrap();
        let after = workspace_fingerprint_at(tmp.path()).unwrap();

        assert_ne!(before, after);
    }
}
