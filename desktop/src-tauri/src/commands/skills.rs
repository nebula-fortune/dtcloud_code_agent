//! Skills 技能管理命令。

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Serialize, Deserialize, Clone)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub namespace: String,
    pub source: String,
    pub content: String,
}

/// 列出所有已加载的 Skills。
#[tauri::command]
pub async fn list_skills() -> Result<Vec<SkillInfo>, String> {
    let mut skills = Vec::new();

    // 1. 内置技能（编译时嵌入）
    let builtin = dtcloud_code_core::builtin_skills::BuiltinSkills::get_all();
    for (path, content) in builtin {
        // 路径格式: "dtcloud-module-dev/SKILL.md"
        let name = path.trim_end_matches("/SKILL.md").replace('/', ".");
        let desc = parse_skill_description(&content);
        skills.push(SkillInfo {
            name,
            description: desc,
            namespace: "builtin".to_string(),
            source: "builtin".to_string(),
            content,
        });
    }

    // 2. 文件系统技能（global + project）
    let home = std::env::var("HOME").unwrap_or_default();
    let skill_dirs = [
        (format!("{home}/.dtcloud-code/skills"), "global"),
        (".dtcloud-code/skills".to_string(), "project"),
    ];
    for (dir, source) in &skill_dirs {
        let dir_path = Path::new(dir);
        if !dir_path.is_dir() {
            continue;
        }
        scan_skills_dir(dir_path, source, "", &mut skills);
    }

    Ok(skills)
}

/// 递归扫描 skills 目录。
fn scan_skills_dir(dir: &Path, source: &str, prefix: &str, out: &mut Vec<SkillInfo>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();

            if path.is_dir() {
                let new_prefix = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                scan_skills_dir(&path, source, &new_prefix, out);
            } else if name.ends_with(".md") {
                let skill_name = name.trim_end_matches(".md");
                let full_name = if prefix.is_empty() {
                    skill_name.to_string()
                } else {
                    format!("{prefix}/{skill_name}")
                };
                let content = std::fs::read_to_string(&path).unwrap_or_default();
                let desc = parse_skill_description(&content);
                out.push(SkillInfo {
                    name: full_name,
                    description: desc,
                    namespace: prefix.to_string(),
                    source: source.to_string(),
                    content,
                });
            }
        }
    }
}

/// 从 SKILL.md 内容提取描述（frontmatter 的 description 字段）。
fn parse_skill_description(content: &str) -> String {
    if content.starts_with("---") {
        let parts: Vec<&str> = content.splitn(3, "---").collect();
        if parts.len() >= 3 {
            let frontmatter = parts[1];
            for line in frontmatter.lines() {
                if let Some(v) = line.trim().strip_prefix("description:") {
                    return v.trim().trim_matches('"').to_string();
                }
            }
        }
    }
    // 第一段非空行作为描述
    content
        .lines()
        .skip_while(|l| l.trim().is_empty() || l.starts_with("---"))
        .next()
        .unwrap_or("")
        .trim_start_matches("# ")
        .to_string()
}

/// 创建新 Skill。
#[tauri::command]
pub async fn create_skill(
    name: String,
    description: String,
    content: String,
) -> Result<(), String> {
    let dir = ".dtcloud-code/skills";
    std::fs::create_dir_all(dir).map_err(|e| format!("创建目录失败: {e}"))?;

    let path = format!("{dir}/{name}.md");
    let full = format!("---\ndescription: \"{description}\"\n---\n\n{content}");
    std::fs::write(&path, full).map_err(|e| format!("写入失败: {e}"))?;
    Ok(())
}

/// 删除 Skill。
#[tauri::command]
pub async fn delete_skill(name: String) -> Result<(), String> {
    let path = format!(".dtcloud-code/skills/{name}.md");
    if Path::new(&path).exists() {
        std::fs::remove_file(&path).map_err(|e| format!("删除失败: {e}"))?;
    }
    Ok(())
}
