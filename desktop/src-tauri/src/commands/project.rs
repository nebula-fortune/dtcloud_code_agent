//! 项目环境命令。

/// 获取当前工作目录（用于 # 上下文引用）。
#[tauri::command]
pub async fn get_project_path() -> Result<String, String> {
    std::env::current_dir()
        .map(|p| p.display().to_string())
        .map_err(|e| format!("无法获取工作目录: {e}"))
}

/// 检查 DTCloud 环境状态（PostgreSQL + 框架 + venv）。
#[tauri::command]
pub async fn check_dtcloud_environment() -> Result<serde_json::Value, String> {
    let dtcloud_installed = dtcloud_code_core::dtcloud::detect_dtcloud();
    let db_status = dtcloud_code_core::dtcloud::detect_database();
    let venv_ok = dtcloud_code_core::dtcloud::dtcloud_base_path()
        .join(".venv")
        .join("bin")
        .join("python")
        .exists();

    Ok(serde_json::json!({
        "dtcloud_installed": dtcloud_installed,
        "db_available": db_status.psql_available,
        "db_running": db_status.service_running,
        "db_user_exists": db_status.user_exists,
        "db_exists": db_status.database_exists,
        "db_ready": db_status.is_ready(),
        "venv_ok": venv_ok,
    }))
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
            let existing = std::fs::read_to_string(&conf_path).unwrap_or_default();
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
                    *line = format!("{} = {}", key, val);
                } else {
                    lines.push(format!("{} = {}", key, val));
                }
            }
            std::fs::write(&conf_path, lines.join("\n"))
                .map_err(|e| format!("写入数据库配置失败: {e}"))?;
            Ok("✅ 数据库连接信息已保存".into())
        }
        "auto" => {
            // 自动安装 PostgreSQL + 创建用户和数据库
            if dtcloud_code_core::dtcloud::try_install_postgresql() {
                let _ = dtcloud_code_core::dtcloud::create_database_user();
                Ok("✅ PostgreSQL 已安装并配置完成".into())
            } else {
                Err("❌ 自动安装 PostgreSQL 失败，请手动安装后重试".into())
            }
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
            if !p.join("odoo-bin").exists() && !p.join("__manifest__.py").exists() {
                return Err(
                    "指定路径下未找到 DTCloud 框架（缺少 odoo-bin 或 __manifest__.py）".into(),
                );
            }
            // 写入 dtcloud.conf 或创建 symlink 指向框架路径
            let code_dir = dtcloud_code_core::dtcloud::dtcloud_code_dir_required();
            std::fs::write(
                code_dir.join("framework_path"),
                &framework_path,
            )
            .map_err(|e| format!("写入框架路径失败: {e}"))?;
            Ok(format!("✅ DTCloud 框架路径已配置: {framework_path}"))
        }
        "auto" => {
            dtcloud_code_core::dtcloud::clone_dtcloud()?;
            dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();
            Ok("✅ DTCloud 框架已自动安装完成".into())
        }
        "skip" => Ok(
            "⏸ 已跳过 DTCloud 框架设置。仅支持普通代码编辑，DTCloud 模块开发功能不可用。".into(),
        ),
        _ => Err(format!("未知模式: {mode}，支持: config / auto / skip")),
    }
}
