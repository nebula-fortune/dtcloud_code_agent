//! DTCloud 专属命令。

use std::path::Path;

/// 校验模块名，防止路径穿越（`../`、绝对路径、路径分隔符等）。
fn validate_module_name(name: &str) -> Result<(), String> {
    if name.contains('/') || name.contains('\\') || name.contains("..") || name.is_empty() {
        return Err("无效的模块名称".to_string());
    }
    Ok(())
}

/// 创建 DTCloud 模块骨架。
#[tauri::command]
pub async fn dtcloud_create_module(
    module_name: String,
    target_dir: Option<String>,
) -> Result<String, String> {
    validate_module_name(&module_name)?;
    // 默认放到 DTCloud 框架的 addons_ai/ 目录，与官方 addons/ 区分。
    let target = target_dir.unwrap_or_else(|| {
        dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir()
            .to_string_lossy()
            .to_string()
    });
    let base = Path::new(&target).join(&module_name);
    let dirs = [
        "models",
        "views",
        "security",
        "data",
        "wizards",
        "report",
        "tests",
        "i18n",
        "static/description",
    ];
    for d in &dirs {
        tokio::fs::create_dir_all(base.join(d))
            .await
            .map_err(|e| format!("创建目录失败: {e}"))?;
    }

    let dot_name = module_name.replace('_', ".");
    let manifest = format!(
        r#"# -*- coding: utf-8 -*-
{{
    'name': '{mod}',
    'version': '1.0.0',
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/{mod}_view.xml',
    ],
    'installable': True,
}}
"#, mod = module_name
    );
    tokio::fs::write(base.join("__manifest__.py"), manifest)
        .await
        .map_err(|e| format!("{e}"))?;
    tokio::fs::write(base.join("__init__.py"), "from . import models\n")
        .await
        .map_err(|e| format!("{e}"))?;
    tokio::fs::write(
        base.join("models").join("__init__.py"),
        format!("from . import {mod}\n", mod = module_name),
    )
    .await
    .map_err(|e| format!("{e}"))?;

    let model_code = format!(
        r#"# -*- coding: utf-8 -*-
from dtcloud import models, fields


class {ClassName}(models.Model):
    _name = '{dot}'
    _description = '{mod}'

    name = fields.Char(string='Name', required=True)
"#, ClassName = to_pascal_case(&module_name), dot = dot_name, mod = module_name
    );
    tokio::fs::write(
        base.join("models").join(format!("{module_name}.py")),
        model_code,
    )
    .await
    .map_err(|e| format!("{e}"))?;

    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <record id="view_{mod}_list" model="ir.ui.view">
        <field name="name">{mod}.list</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><list><field name="name"/></list></field>
    </record>
    <record id="view_{mod}_form" model="ir.ui.view">
        <field name="name">{mod}.form</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><form><sheet><group><field name="name"/></group></sheet></form></field>
    </record>
</dtcloud>
"#, mod = module_name, dot = dot_name
    );
    tokio::fs::write(
        base.join("views").join(format!("{module_name}_view.xml")),
        view_xml,
    )
    .await
    .map_err(|e| format!("{e}"))?;

    let csv = format!(
        "id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink\n\
         access_{mod}_user,{mod}.user,model_{mod},base.group_user,1,1,1,1\n",
        mod = module_name
    );
    tokio::fs::write(base.join("security").join("ir.model.access.csv"), csv)
        .await
        .map_err(|e| format!("{e}"))?;

    tokio::fs::write(
        base.join("tests").join("__init__.py"),
        "# -*- coding: utf-8 -*-\n",
    )
    .await
    .map_err(|e| format!("{e}"))?;

    Ok(base.display().to_string())
}

/// 模块名转 PascalCase 类名（`library_book` → `LibraryBook`）。
fn to_pascal_case(snake: &str) -> String {
    snake
        .split('_')
        .filter(|seg| !seg.is_empty())
        .map(|seg| {
            let mut chars = seg.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

/// 解析 DTCloud 模块的 manifest。
#[tauri::command]
pub async fn dtcloud_parse_manifest(module_path: String) -> Result<serde_json::Value, String> {
    let manifest_path = Path::new(&module_path).join("__manifest__.py");
    if !tokio::fs::try_exists(&manifest_path).await.unwrap_or(false) {
        return Err("找不到 __manifest__.py".into());
    }
    let content = tokio::fs::read_to_string(&manifest_path)
        .await
        .map_err(|e| format!("读取失败: {e}"))?;

    // 简单解析关键字段（不执行 Python）
    let extract = |key: &str| -> String {
        let pattern = format!("'{key}':");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            let trimmed = after.trim();
            if trimmed.starts_with('"') || trimmed.starts_with("'") {
                let quote = trimmed.chars().next().unwrap();
                let end = trimmed[1..].find(quote).map(|i| i + 1).unwrap_or(0);
                return trimmed[1..end].to_string();
            }
        }
        String::new()
    };

    Ok(serde_json::json!({
        "name": extract("name"),
        "version": extract("version"),
        "description": extract("description"),
        "author": extract("author"),
        "path": module_path,
    }))
}

/// 删除 DTCloud 模块。
#[tauri::command]
pub async fn dtcloud_delete_module(module_name: String) -> Result<(), String> {
    // 防止路径遍历攻击
    validate_module_name(&module_name)?;
    let base = dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir().join(&module_name);
    if !tokio::fs::try_exists(&base).await.unwrap_or(false) {
        return Err(format!("模块 '{}' 不存在", module_name));
    }
    tokio::fs::remove_dir_all(&base)
        .await
        .map_err(|e| format!("删除失败: {e}"))?;
    Ok(())
}

/// 列出所有 DTCloud 模块。
#[tauri::command]
pub async fn dtcloud_list_modules() -> Result<Vec<serde_json::Value>, String> {
    let addons_dir = dtcloud_code_core::dtcloud::dtcloud_addons_ai_dir();
    let mut modules = Vec::new();

    if !tokio::fs::try_exists(&addons_dir).await.unwrap_or(false) {
        return Ok(modules);
    }

    if let Ok(mut entries) = tokio::fs::read_dir(&addons_dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            if tokio::fs::try_exists(&path).await.unwrap_or(false) {
                let manifest_path = path.join("__manifest__.py");
                if tokio::fs::try_exists(&manifest_path).await.unwrap_or(false) {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_string();

                    // 简单读取版本和描述
                    let content = tokio::fs::read_to_string(&manifest_path)
                        .await
                        .unwrap_or_default();
                    let version = extract_manifest_field(&content, "version");
                    let description = extract_manifest_field(&content, "description");

                    modules.push(serde_json::json!({
                        "name": name,
                        "path": path.display().to_string(),
                        "version": version,
                        "description": description,
                    }));
                }
            }
        }
    }

    modules.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(modules)
}

fn extract_manifest_field(content: &str, field: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with(&format!("'{field}':")) || line.starts_with(&format!("\"{field}\":")) {
            let value = line.splitn(2, ':').nth(1)?.trim();
            let value = value.trim_matches(|c| c == '\'' || c == '\"' || c == ',');
            return Some(value.to_string());
        }
    }
    None
}
