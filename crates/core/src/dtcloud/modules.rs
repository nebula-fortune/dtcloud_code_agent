//! DTCloud 模块发现：扫描 addons、解析 __manifest__、提取模型。

use std::path::Path;

use super::dtcloud_base_path;

/// 一个 DTCloud 模块的信息摘要。
#[derive(Debug, Clone, Default)]
pub struct ModuleInfo {
    /// 模块技术名（目录名）。
    pub name: String,
    /// 模块显示名（manifest 的 name 字段）。
    pub display_name: String,
    /// 模块简短说明（manifest 的 summary 字段）。
    pub summary: String,
    /// 模块版本号。
    pub version: String,
    /// 依赖的其他模块技术名列表。
    pub depends: Vec<String>,
    /// 模块所在目录的完整路径。
    pub path: String,
    /// 模块来源："addons"（官方）或 "addons_ai"（AI 生成）。
    pub source: String,
}

/// 扫描 `addons/` 和 `addons_ai/` 下所有含 `__manifest__.py` 的子目录，
/// 返回可用的模块列表（按名称排序）。
pub fn list_available_modules() -> Vec<ModuleInfo> {
    let base = dtcloud_base_path();
    let scan_dirs = [
        ("addons", base.join("addons")),
        ("addons_ai", base.join("addons_ai")),
    ];

    let mut modules = Vec::new();
    for (source, dir) in &scan_dirs {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => continue, // 目录不存在，跳过
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest_path = path.join("__manifest__.py");
            if !manifest_path.exists() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            let info = parse_manifest_full(&path, &name, source);
            modules.push(info);
        }
    }

    modules.sort_by(|a, b| a.name.cmp(&b.name));
    modules
}

/// 解析 DTCloud 模块的 `__manifest__.py`（不执行 Python，纯文本解析）。
///
/// 提取 `name`/`summary`/`version`/`depends` 等关键字段。
/// `depends` 是列表类型，用简易状态机提取引号内的字符串元素。
pub fn parse_manifest_full(module_dir: &Path, tech_name: &str, source: &str) -> ModuleInfo {
    let manifest_path = module_dir.join("__manifest__.py");
    let content = std::fs::read_to_string(&manifest_path).unwrap_or_default();

    let display_name =
        extract_string_field(&content, "name").unwrap_or_else(|| tech_name.to_string());
    let summary = extract_string_field(&content, "summary").unwrap_or_default();
    let version = extract_string_field(&content, "version").unwrap_or_default();
    let depends = extract_list_field(&content, "depends");

    ModuleInfo {
        name: tech_name.to_string(),
        display_name,
        summary,
        version,
        depends,
        path: module_dir.display().to_string(),
        source: source.to_string(),
    }
}

/// 从 manifest 文本中提取字符串类型字段的值（`'key': 'value'`）。
fn extract_string_field(content: &str, key: &str) -> Option<String> {
    // 匹配 'key' 或 "key" 后跟冒号
    for quote in &['\'', '"'] {
        let pattern = format!("{quote}{key}{quote}");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            // 找到冒号后的值
            if let Some(colon) = after.find(':') {
                let val_part = after[colon + 1..].trim_start();
                if val_part.starts_with(*quote) {
                    let inner = &val_part[1..];
                    if let Some(end) = inner.find(*quote) {
                        return Some(inner[..end].to_string());
                    }
                }
            }
        }
    }
    None
}

/// 从 manifest 文本中提取列表类型字段的值（`'key': ['a', 'b']`）。
///
/// 返回列表中所有引号内的字符串元素。
fn extract_list_field(content: &str, key: &str) -> Vec<String> {
    for quote in &['\'', '"'] {
        let pattern = format!("{quote}{key}{quote}");
        if let Some(pos) = content.find(&pattern) {
            let after = &content[pos + pattern.len()..];
            if let Some(colon) = after.find(':') {
                let val_part = after[colon + 1..].trim_start();
                if let Some(bracket_start) = val_part.find('[') {
                    let bracket_content = &val_part[bracket_start + 1..];
                    if let Some(bracket_end) = bracket_content.find(']') {
                        let inner = &bracket_content[..bracket_end];
                        // 提取所有引号内的字符串
                        let mut items = Vec::new();
                        let mut chars = inner.chars().peekable();
                        while let Some(&ch) = chars.peek() {
                            if ch == *quote {
                                chars.next(); // 消费开引号
                                let mut item = String::new();
                                while let Some(&c) = chars.peek() {
                                    if c == *quote {
                                        chars.next(); // 消费闭引号
                                        break;
                                    }
                                    item.push(c);
                                    chars.next();
                                }
                                if !item.is_empty() {
                                    items.push(item);
                                }
                            } else {
                                chars.next();
                            }
                        }
                        return items;
                    }
                }
            }
        }
    }
    Vec::new()
}

/// 一个 DTCloud 模型的信息。
#[derive(Debug, Clone)]
pub struct ModelInfo {
    /// 模型技术名（`_name` 的值），如 `library.book`。
    pub name: String,
    /// 模型描述（`_description` 的值）。
    pub description: String,
    /// 如果是继承扩展，记录被继承的模型名（`_inherit` 的值）。
    pub inherits: Vec<String>,
    /// 定义该模型的文件路径。
    pub file: String,
}

/// 扫描模块 `models/` 目录下所有 `.py` 文件，提取模型声明。
///
/// 用正则提取 `_name = 'xxx'`、`_description = 'xxx'`、`_inherit = 'xxx'`。
/// 不执行 Python，速度快。
pub fn scan_module_models(module_dir: &Path) -> Vec<ModelInfo> {
    let models_dir = module_dir.join("models");
    let entries = match std::fs::read_dir(&models_dir) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut models = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("py") {
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => continue,
        };
        let file_str = path.display().to_string();

        // 提取 _name
        let name = extract_py_string_assign(&content, "_name");
        // 提取 _inherit（可能是字符串或列表）
        let inherits = extract_py_inherit(&content);
        // 提取 _description
        let description = extract_py_string_assign(&content, "_description").unwrap_or_default();

        if name.is_some() || !inherits.is_empty() {
            models.push(ModelInfo {
                name: name.unwrap_or_default(),
                description,
                inherits,
                file: file_str,
            });
        }
    }
    models
}

/// 从 Python 代码中提取 `name = 'value'` 形式的字符串赋值。
fn extract_py_string_assign(content: &str, var: &str) -> Option<String> {
    // 匹配 _name = 'xxx' 或 _name = "xxx"
    for quote in &['\'', '"'] {
        let pattern = format!("{var}{q} =", var = var, q = quote);
        // 也匹配 _name='xxx'（无空格）
        let pattern_nospace = format!("{}{}=", var, quote);
        for pat in &[pattern.as_str(), pattern_nospace.as_str()] {
            if let Some(pos) = content.find(pat) {
                let after = &content[pos + pat.len()..];
                let inner = &after[1..]; // 跳过开引号
                if let Some(end) = inner.find(*quote) {
                    return Some(inner[..end].to_string());
                }
            }
        }
        // 也匹配带空格的 _name = 'xxx'（= 在引号前有空格）
        let eq_pattern = format!("{} =", var);
        if let Some(pos) = content.find(&eq_pattern) {
            let after = &content[pos + eq_pattern.len()..];
            let trimmed = after.trim_start();
            if trimmed.starts_with(*quote) {
                let inner = &trimmed[1..];
                if let Some(end) = inner.find(*quote) {
                    return Some(inner[..end].to_string());
                }
            }
        }
    }
    None
}

/// 从 Python 代码中提取 `_inherit` 的值（字符串或列表）。
fn extract_py_inherit(content: &str) -> Vec<String> {
    // _inherit = 'xxx' 或 _inherit = ['xxx', 'yyy']
    let eq_pattern = "_inherit";
    let pos = match content.find(eq_pattern) {
        Some(p) => p,
        None => return Vec::new(),
    };
    let after = &content[pos + eq_pattern.len()..];
    // 找到 = 号
    let eq_pos = match after.find('=') {
        Some(p) => p,
        None => return Vec::new(),
    };
    let val_part = after[eq_pos + 1..].trim_start();

    // 列表形式
    if val_part.starts_with('[') {
        return extract_list_field(content, "_inherit");
    }

    // 单字符串形式
    for quote in &['\'', '"'] {
        if val_part.starts_with(*quote) {
            let inner = &val_part[1..];
            if let Some(end) = inner.find(*quote) {
                return vec![inner[..end].to_string()];
            }
        }
    }
    Vec::new()
}
