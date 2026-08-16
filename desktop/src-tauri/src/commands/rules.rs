//! Rules 规则管理命令。

use super::config::home_str;
use serde::{Deserialize, Serialize};
use std::path::Path;

const PROJECT_RULE_FILES: [&str; 4] =
    ["AGENTS.md", "CLAUDE.md", ".cursorrules", ".dtcloud-code.md"];

fn is_project_rule(path: &str) -> bool {
    PROJECT_RULE_FILES.contains(&path)
}

/// 只允许运行时会加载的全局规则或项目根目录下的规则，不能由 IPC 写入任意路径。
fn validate_rule_path(path: &str) -> Result<(), String> {
    if is_project_rule(path) {
        return Ok(());
    }
    let home = home_str();
    let global_rules = [
        format!("{home}/.dtcloud-code/AGENTS.md"),
        format!("{home}/.dtcloud-code/CLAUDE.md"),
    ];
    if global_rules.iter().any(|candidate| candidate == path) {
        return Ok(());
    }
    Err("只能操作受支持的全局或项目规则文件".to_string())
}

#[derive(Serialize, Deserialize, Clone)]
pub struct RuleFile {
    pub name: String,
    pub path: String,
    pub source: String,
    pub content: String,
}

/// 列出所有规则文件（AGENTS.md / CLAUDE.md / .cursorrules 等）。
#[tauri::command]
pub async fn list_rules() -> Result<Vec<RuleFile>, String> {
    let mut rules = Vec::new();
    let home = home_str();

    // 全局规则
    let global_candidates = [
        (format!("{home}/.dtcloud-code/AGENTS.md"), "global"),
        (format!("{home}/.dtcloud-code/CLAUDE.md"), "global"),
    ];

    for (path, source) in &global_candidates {
        let p = Path::new(path);
        if tokio::fs::try_exists(p).await.unwrap_or(false) {
            let content = tokio::fs::read_to_string(p).await.unwrap_or_default();
            rules.push(RuleFile {
                name: p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
                path: path.clone(),
                source: source.to_string(),
                content,
            });
        }
    }

    // 项目规则
    let project_candidates = PROJECT_RULE_FILES.map(|name| (name, "project"));

    for (name, source) in &project_candidates {
        let p = Path::new(name);
        if tokio::fs::try_exists(p).await.unwrap_or(false) {
            let content = tokio::fs::read_to_string(p).await.unwrap_or_default();
            rules.push(RuleFile {
                name: name.to_string(),
                path: name.to_string(),
                source: source.to_string(),
                content,
            });
        }
    }

    Ok(rules)
}

/// 保存规则文件。
#[tauri::command]
pub async fn save_rule(path: String, content: String) -> Result<(), String> {
    validate_rule_path(&path)?;
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 创建新规则文件。
#[tauri::command]
pub async fn create_rule(name: String, content: String) -> Result<(), String> {
    if !is_project_rule(&name) {
        return Err("只能创建受支持的项目规则文件".to_string());
    }
    let path = name;
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        return Err(format!("规则文件已存在: {path}"));
    }
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| format!("创建失败: {e}"))?;
    Ok(())
}

/// 删除规则文件（仅项目级可删）。
#[tauri::command]
pub async fn delete_rule(path: String) -> Result<(), String> {
    if !is_project_rule(&path) {
        return Err("只能删除项目规则文件".to_string());
    }
    if tokio::fs::try_exists(&path).await.unwrap_or(false) {
        tokio::fs::remove_file(&path)
            .await
            .map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_project_rule, validate_rule_path};

    #[test]
    fn rules_only_allow_recognized_project_names() {
        assert!(is_project_rule("AGENTS.md"));
        assert!(!is_project_rule("custom.md"));
        assert!(validate_rule_path("../outside.md").is_err());
    }
}
