//! `dtcloud_modules` 工具：查询 DTCloud 可复用模块。
//!
//! 让 agent 在创建新模块前按需查询现有模块的依赖、manifest 和暴露的模型，
//! 避免重复造轮子。三种 action：
//! - `list`：列出所有可用模块的摘要
//! - `detail`：查看单个模块的完整 manifest 信息（含 depends 列表）
//! - `models`：扫描模块的 models/*.py，返回暴露/继承的模型清单

use dtcloud_code_core::error::{CoreError, Result};
use serde::Deserialize;

/// DTCloud 模块查询工具。
pub struct DtcloudModules;

impl DtcloudModules {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtcloudModules {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 查询动作：list / detail / models / search
    action: String,
    /// 模块技术名（detail/models 时必填）。
    #[serde(default)]
    module: Option<String>,
    /// 搜索关键词（search 时必填，匹配模块名/说明/模型名）。
    #[serde(default)]
    keyword: Option<String>,
}

#[async_trait::async_trait]
impl dtcloud_code_core::tool::Tool for DtcloudModules {
    fn name(&self) -> &str {
        "dtcloud_modules"
    }

    fn description(&self) -> &str {
        "Query available DTCloud modules for reuse. Actions: \
         `list` — list all modules with summary; \
         `detail` — show a module's manifest (depends, version, etc.); \
         `models` — scan a module's models/*.py for _name/_inherit declarations; \
         `search` — search modules by keyword (matches name/summary/model names). \
         Use this before creating a new module to find reusable models and dependencies."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "detail", "models", "search"],
                    "description": "Query action: list all, detail one module, scan models, or search by keyword"
                },
                "module": {
                    "type": "string",
                    "description": "Module technical name (required for action=detail/models)"
                },
                "keyword": {
                    "type": "string",
                    "description": "Search keyword (required for action=search, matches module name/summary/model names)"
                }
            },
            "required": ["action"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        // 检测 DTCloud 框架是否已安装
        if !dtcloud_code_core::dtcloud::detect_dtcloud() {
            return Err(CoreError::ToolError(
                "DTCloud framework not installed. Run `dtcode init dtcloud` first.".into(),
            ));
        }

        match args.action.as_str() {
            "list" => Ok(format_module_list()),
            "detail" => {
                let module = args.module.as_deref().ok_or_else(|| {
                    CoreError::ToolError("action=detail requires `module`".into())
                })?;
                Ok(format_module_detail(module))
            }
            "models" => {
                let module = args.module.as_deref().ok_or_else(|| {
                    CoreError::ToolError("action=models requires `module`".into())
                })?;
                Ok(format_module_models(module))
            }
            "search" => {
                let keyword = args.keyword.as_deref().ok_or_else(|| {
                    CoreError::ToolError("action=search requires `keyword`".into())
                })?;
                Ok(format_search_results(keyword))
            }
            other => Err(CoreError::ToolError(format!(
                "unknown action '{other}'. Use: list, detail, models, search"
            ))),
        }
    }
}

/// 格式化模块列表为 Markdown 表格。
fn format_module_list() -> String {
    let modules = dtcloud_code_core::dtcloud::list_available_modules();
    if modules.is_empty() {
        return "没有找到任何已安装的 DTCloud 模块。\n\
                 请确保 addons/ 或 addons_ai/ 目录下有模块。"
            .to_string();
    }

    let mut out = String::new();
    out.push_str(&format!("共 {} 个可用模块：\n\n", modules.len()));
    out.push_str("| 模块名 | 显示名 | 说明 | 版本 | 依赖 | 来源 |\n");
    out.push_str("|--------|--------|------|------|------|------|\n");
    for m in &modules {
        let summary: String = if m.summary.is_empty() {
            "-".to_string()
        } else {
            m.summary.chars().take(50).collect()
        };
        let display = if m.display_name.is_empty() {
            &m.name
        } else {
            &m.display_name
        };
        let deps = if m.depends.is_empty() {
            "-".to_string()
        } else {
            m.depends.join(", ")
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            m.name, display, summary, m.version, deps, m.source
        ));
    }
    out.push_str(
        "\n用 `dtcloud_modules(action=\"detail\", module=\"模块名\")` 查看详情，\n\
         用 `dtcloud_modules(action=\"models\", module=\"模块名\")` 查看模型清单。",
    );
    out
}

/// 按关键词搜索模块（匹配模块名、显示名、说明、模型名）。
fn format_search_results(keyword: &str) -> String {
    let modules = dtcloud_code_core::dtcloud::list_available_modules();
    let kw = keyword.to_lowercase();

    let mut results: Vec<(String, String, Vec<String>)> = Vec::new(); // (name, summary, matched_models)

    for m in &modules {
        let mut matched = false;
        let mut matched_models: Vec<String> = Vec::new();

        // 匹配模块名 / 显示名 / 说明
        if m.name.to_lowercase().contains(&kw)
            || m.display_name.to_lowercase().contains(&kw)
            || m.summary.to_lowercase().contains(&kw)
        {
            matched = true;
        }

        // 扫描模型名
        use std::path::Path;
        let models = dtcloud_code_core::dtcloud::scan_module_models(Path::new(&m.path));
        for model in &models {
            if model.name.to_lowercase().contains(&kw)
                || model.description.to_lowercase().contains(&kw)
            {
                matched = true;
                matched_models.push(model.name.clone());
            }
        }

        if matched {
            results.push((m.name.clone(), m.summary.clone(), matched_models));
        }
    }

    if results.is_empty() {
        return format!(
            "未找到与 '{keyword}' 匹配的模块。\n\
             尝试 `dtcloud_modules(action=\"list\")` 查看全部模块。"
        );
    }

    let mut out = String::new();
    out.push_str(&format!(
        "找到 {} 个匹配 '{keyword}' 的模块：\n\n",
        results.len()
    ));
    for (name, summary, models) in &results {
        out.push_str(&format!("**{name}**"));
        if !summary.is_empty() {
            out.push_str(&format!(" — {summary}"));
        }
        if !models.is_empty() {
            out.push_str(&format!("\n  匹配模型: {}", models.join(", ")));
        }
        out.push('\n');
    }
    out
}

/// 格式化单个模块的完整 manifest 信息。
fn format_module_detail(module: &str) -> String {
    let modules = dtcloud_code_core::dtcloud::list_available_modules();
    let info = modules.iter().find(|m| m.name == module).or_else(|| {
        // 模糊匹配（忽略大小写）
        modules.iter().find(|m| m.name.eq_ignore_ascii_case(module))
    });

    let info = match info {
        Some(i) => i,
        None => {
            let available: Vec<&str> = modules.iter().map(|m| m.name.as_str()).collect();
            return format!(
                "未找到模块 '{module}'。\n可用模块: {}",
                available.join(", ")
            );
        }
    };

    let mut out = String::new();
    out.push_str(&format!("# 模块: {}\n\n", info.name));
    out.push_str(&format!("- **显示名**: {}\n", info.display_name));
    out.push_str(&format!("- **说明**: {}\n", info.summary));
    out.push_str(&format!("- **版本**: {}\n", info.version));
    out.push_str(&format!("- **来源**: {}\n", info.source));
    out.push_str(&format!("- **路径**: {}\n", info.path));
    if info.depends.is_empty() {
        out.push_str("- **依赖**: (无)\n");
    } else {
        out.push_str(&format!("- **依赖**: {}\n", info.depends.join(", ")));
    }

    // 递归查找反向依赖（哪些模块依赖了本模块）
    let reverse_deps: Vec<&str> = modules
        .iter()
        .filter(|m| m.depends.iter().any(|d| d == &info.name))
        .map(|m| m.name.as_str())
        .collect();
    if !reverse_deps.is_empty() {
        out.push_str(&format!(
            "- **被依赖**: {}（这些模块复用了本模块）\n",
            reverse_deps.join(", ")
        ));
    }

    out.push_str(&format!(
        "\n复用方式：在新模块的 __manifest__.py 中声明 'depends': ['{}']，\n\
         即可继承本模块的模型并扩展其功能。",
        info.name
    ));
    out
}

/// 格式化模块的模型清单。
fn format_module_models(module: &str) -> String {
    use std::path::Path;

    let modules = dtcloud_code_core::dtcloud::list_available_modules();
    let info = modules
        .iter()
        .find(|m| m.name == module)
        .or_else(|| modules.iter().find(|m| m.name.eq_ignore_ascii_case(module)));

    let info = match info {
        Some(i) => i,
        None => {
            return format!(
                "未找到模块 '{module}'，无法扫描模型。\
                 用 dtcloud_modules(action=\"list\") 查看可用模块。"
            );
        }
    };

    let models = dtcloud_code_core::dtcloud::scan_module_models(Path::new(&info.path));
    if models.is_empty() {
        return format!(
            "模块 '{module}' 的 models/ 目录下没有找到模型声明。\n\
             （可能是空模块或模型定义在其他位置）"
        );
    }

    let mut out = String::new();
    out.push_str(&format!(
        "模块 '{}' 暴露的模型（{} 个）：\n\n",
        module,
        models.len()
    ));
    out.push_str("| 模型名 | 描述 | 继承 | 定义文件 |\n");
    out.push_str("|--------|------|------|----------|\n");
    for m in &models {
        let desc: String = if m.description.is_empty() {
            "-".to_string()
        } else {
            m.description.chars().take(40).collect()
        };
        let inherits = if m.inherits.is_empty() {
            "-".to_string()
        } else {
            m.inherits.join(", ")
        };
        // 只显示文件名，不显示完整路径
        let file_short = Path::new(&m.file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(&m.file);
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            m.name, desc, inherits, file_short
        ));
    }

    // 统计独立模型 vs 扩展模型
    let standalone = models.iter().filter(|m| !m.name.is_empty()).count();
    let extensions = models
        .iter()
        .filter(|m| !m.inherits.is_empty() && m.name.is_empty())
        .count();
    out.push_str(&format!(
        "\n其中 {standalone} 个独立模型，{extensions} 个扩展模型（继承已有模型）。"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::tool::Tool;

    #[test]
    fn format_module_list_handles_empty_or_nonempty() {
        // 本仓有 addons_ai 实际模块（运行时会列出来）；空与非空两条路径
        // 都需要清晰文案。这里只断言关键标识（标题行 + 计数），
        // 不绑死具体模块名（环境相关）。
        let out = format_module_list();
        if out.contains("没有找到任何已安装") {
            assert!(
                out.contains("addons/"),
                "空列表应给出目录提示，实际: {out:?}"
            );
        } else {
            assert!(out.contains("可用模块"), "应含表头标题，实际: {out:?}");
            assert!(
                out.contains("| 模块名 |"),
                "应含 markdown 表头，实际: {out:?}"
            );
            assert!(out.contains(" 个"), "应给出模块计数，实际: {out:?}");
        }
    }

    #[test]
    fn format_search_results_empty_when_no_match() {
        // 搜一个不可能存在的关键词，期望「未找到」文案。
        let out = format_search_results("__definitely_no_such_module_xyz__");
        assert!(out.contains("未找到") || out.contains("没有") || out.contains("0 个"));
    }

    #[test]
    fn format_module_detail_handles_unknown_module() {
        let out = format_module_detail("__nonexistent__");
        assert!(
            out.contains("未找到") || out.contains("不存在"),
            "unknown module 应有清晰错误，实际: {out:?}"
        );
    }

    #[test]
    fn format_module_models_handles_unknown_module() {
        let out = format_module_models("__nonexistent__");
        assert!(
            out.contains("未找到"),
            "unknown module 应有清晰错误，实际: {out:?}"
        );
    }

    #[test]
    fn tool_schema_is_well_formed() {
        let t = DtcloudModules::new();
        let s = t.schema();
        // schema 必须是合法 JSON object 且含 action 枚举
        assert!(s.is_object());
        let props = s
            .get("properties")
            .and_then(|p| p.as_object())
            .expect("properties");
        assert!(props.contains_key("action"));
        let action = props
            .get("action")
            .and_then(|p| p.as_object())
            .expect("action obj");
        assert!(action.get("enum").is_some(), "action 应有 enum 约束");
        let enums = action
            .get("enum")
            .and_then(|e| e.as_array())
            .expect("enum array");
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        // 核心动作必须存在
        for need in ["list", "detail", "search", "models"] {
            assert!(
                names.contains(&need),
                "schema action 缺少 {need}，实际: {names:?}"
            );
        }
    }
}
