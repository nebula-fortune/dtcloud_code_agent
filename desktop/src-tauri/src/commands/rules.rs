//! Rules 规则管理命令。
//!
//! 薄壳：白名单路径解析与读写逻辑在 `dtcloud_code_core::rules`（与 serve
//! HTTP 端点共享），这里只做 home/cwd 解析与 `String` 错误适配（Tauri IPC
//! 约定）。命令签名与错误文案保持不变。

use dtcloud_code_core::rules::{self, RuleFile};
use dtcloud_code_core::util::home_dir;
use std::path::PathBuf;

fn project_root() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// 列出所有规则文件（AGENTS.md / CLAUDE.md / .cursorrules 等）。
#[tauri::command]
pub async fn list_rules() -> Result<Vec<RuleFile>, String> {
    Ok(rules::list_rules(home_dir().as_deref(), &project_root()).await)
}

/// 保存规则文件。
#[tauri::command]
pub async fn save_rule(path: String, content: String) -> Result<(), String> {
    rules::save_rule(home_dir().as_deref(), &project_root(), &path, &content)
        .await
        .map_err(|e| e.to_string())
}

/// 创建新规则文件。
#[tauri::command]
pub async fn create_rule(name: String, content: String) -> Result<(), String> {
    rules::create_rule(&project_root(), &name, &content)
        .await
        .map_err(|e| e.to_string())
}

/// 删除规则文件（仅项目级可删）。
#[tauri::command]
pub async fn delete_rule(path: String) -> Result<(), String> {
    rules::delete_rule(&project_root(), &path)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    // 白名单与读写语义的单测在 core::rules；这里只验证薄壳 wiring：
    // 命令经由 core 的同一个白名单判定。
    #[test]
    fn whitelist_logic_comes_from_core() {
        assert!(dtcloud_code_core::rules::is_project_rule("AGENTS.md"));
        assert!(!dtcloud_code_core::rules::is_project_rule("custom.md"));
        assert!(dtcloud_code_core::rules::validate_rule_path("../outside.md", None).is_err());
    }
}
