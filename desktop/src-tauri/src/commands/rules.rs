//! Rules 规则管理命令。

use serde::{Deserialize, Serialize};
use std::path::Path;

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
    let home = std::env::var("HOME").unwrap_or_default();

    // 全局规则
    let global_candidates = [
        (format!("{home}/.dtcloud-code/AGENTS.md"), "global"),
        (format!("{home}/.dtcloud-code/CLAUDE.md"), "global"),
    ];

    for (path, source) in &global_candidates {
        let p = Path::new(path);
        if p.exists() {
            let content = std::fs::read_to_string(p).unwrap_or_default();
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
    let project_candidates = [
        ("AGENTS.md", "project"),
        ("CLAUDE.md", "project"),
        (".cursorrules", "project"),
        (".dtcloud-code.md", "project"),
    ];

    for (name, source) in &project_candidates {
        let p = Path::new(name);
        if p.exists() {
            let content = std::fs::read_to_string(p).unwrap_or_default();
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
    std::fs::write(&path, content).map_err(|e| format!("保存失败: {e}"))?;
    Ok(())
}

/// 创建新规则文件。
#[tauri::command]
pub async fn create_rule(name: String, content: String) -> Result<(), String> {
    let path = if name.ends_with(".md") {
        name.clone()
    } else {
        format!("{name}.md")
    };
    if Path::new(&path).exists() {
        return Err(format!("规则文件已存在: {path}"));
    }
    std::fs::write(&path, content).map_err(|e| format!("创建失败: {e}"))?;
    Ok(())
}

/// 删除规则文件（仅项目级可删）。
#[tauri::command]
pub async fn delete_rule(path: String) -> Result<(), String> {
    if Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}
