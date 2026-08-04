//! `dtcloud_scaffold` 工具：一次性生成完整 DTCloud 模块骨架。
//!
//! 替代 agent 逐个 write_file 创建 6-8 个文件的低效流程。
//! 支持定义多个模型和字段，自动生成全部标准文件：
//! __manifest__.py / __init__.py / models/ / views/ / security/ / tests/

mod frontend;
mod generators;
mod helpers;
mod templates;
mod types;

#[cfg(test)]
mod tests;

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::{CoreError, Result};
use std::path::PathBuf;

use generators::{generators, ModuleGenCtx};
use types::Args;

/// DTCloud 模块骨架生成工具。
pub struct DtcloudScaffold;

impl DtcloudScaffold {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtcloudScaffold {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl dtcloud_code_core::tool::Tool for DtcloudScaffold {
    fn name(&self) -> &str {
        "dtcloud_scaffold"
    }

    fn description(&self) -> &str {
        "Generate a complete DTCloud module skeleton in one call. \
         Creates __manifest__.py, __init__.py, models/, views/, security/, \
         and tests/ with all standard files. Define models and fields, and \
         the tool generates properly formatted Python + XML automatically. \
         Modules are placed in addons_ai/ directory. \
         Optional: generate_vue=true also creates DTCloud pages for DTCloud-Plus; \
         generate_mobile_api=true also creates Flutter (Dart) API client code."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Module technical name (lowercase with underscores, e.g. library_book)"
                },
                "summary": {
                    "type": "string",
                    "description": "Module display name / summary"
                },
                "depends": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Dependency modules (default: [\"base\"])"
                },
                "mail_thread": {
                    "type": "boolean",
                    "description": "Include mail.thread mixin (message tracking)"
                },
                "generate_vue": {
                    "type": "boolean",
                    "description": "Generate DTCloud frontend code for DTCloud-Plus (pages + API modules)"
                },
                "generate_mobile_api": {
                    "type": "boolean",
                    "description": "Generate Flutter (Dart) mobile API client code"
                },
                "models": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "description": "Model technical name (e.g. library.book)"},
                            "description": {"type": "string", "description": "Model description (e.g. 图书)"},
                            "fields": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "name": {"type": "string"},
                                        "type": {"type": "string", "description": "Char/Text/Integer/Float/Boolean/Date/Selection/Many2one/..."},
                                        "label": {"type": "string"},
                                        "required": {"type": "boolean"},
                                        "comodel": {"type": "string", "description": "For Many2one: target model"},
                                        "selection": {"type": "array", "items": {"type": "string"}}
                                    },
                                    "required": ["name", "type"]
                                }
                            }
                        },
                        "required": ["name", "fields"]
                    }
                }
            },
            "required": ["name", "models"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        if !dtcloud::detect_dtcloud() {
            return Err(CoreError::ToolError(
                "DTCloud framework not installed. Run `dtcode init dtcloud` first.".into(),
            ));
        }

        // 验证模块名
        let module_name = args.name.trim();
        if module_name.is_empty()
            || !module_name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())
        {
            return Err(CoreError::ToolError(format!(
                "模块名 '{module_name}' 不合法（仅允许小写字母、数字、下划线）"
            )));
        }

        let addons_ai = dtcloud::dtcloud_addons_ai_dir();
        let module_dir: PathBuf = addons_ai.join(module_name);

        // 检查模块是否已存在
        if tokio::fs::try_exists(module_dir.join("__manifest__.py"))
            .await
            .unwrap_or(false)
        {
            return Err(CoreError::ToolError(format!(
                "模块 '{module_name}' 已存在于 {}，请先删除或改名",
                module_dir.display()
            )));
        }

        let depends = if args.depends.is_empty() {
            vec!["base".to_string()]
        } else {
            args.depends.clone()
        };

        let mut ctx = ModuleGenCtx {
            out_dir: module_dir,
            module: module_name.to_string(),
            summary: args.summary,
            depends,
            mail_thread: args.mail_thread,
            generate_vue: args.generate_vue,
            generate_mobile_api: args.generate_mobile_api,
            models: args.models,
            created_files: Vec::new(),
            frontend_note: String::new(),
            mobile_note: String::new(),
        };

        // 每个 generator 独立运行；第一个错误立即返回（保留原 fail-fast 语义）。
        for gen in generators() {
            if let Err(e) = gen.run(&mut ctx).await {
                return Err(CoreError::ToolError(format!("[{}] {e}", gen.name())));
            }
        }

        let file_list: String = ctx
            .created_files
            .iter()
            .map(|f| format!("  ✅ {f}"))
            .collect::<Vec<_>>()
            .join("\n");

        Ok(format!(
            "模块 '{module}' 骨架已生成（{count} 个文件）:\n{file_list}\n\n\
             路径: {module_path}\n\n\
             下一步:\n\
             1. 编辑模型字段、视图 XML 满足具体需求\n\
             2. 运行 `dtcloud_validate(action=\"install\", module=\"{module}\")` 安装模块\n\
             3. 运行 `dtcloud_validate(action=\"test\", module=\"{module}\")` 测试模块{frontend_note}{mobile_note}",
            module = ctx.module,
            count = ctx.created_files.len(),
            module_path = ctx.out_dir.display(),
            frontend_note = ctx.frontend_note,
            mobile_note = ctx.mobile_note,
        ))
    }
}
