//! `dtcloud_scaffold` 工具：一次性生成完整 DTCloud 模块骨架。
//!
//! 替代 agent 逐个 write_file 创建 6-8 个文件的低效流程。
//! 支持定义多个模型和字段，自动生成全部标准文件：
//! __manifest__.py / __init__.py / models/ / views/ / security/ / tests/

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::{CoreError, Result};
use std::result::Result as StdResult;
use serde::Deserialize;
use std::path::PathBuf;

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

#[derive(Deserialize)]
struct Args {
    /// 模块技术名（全小写下划线，如 library_book）。
    name: String,
    /// 模块显示名（如 图书管理）。
    #[serde(default)]
    summary: String,
    /// 依赖模块列表（默认 ["base"]）。
    #[serde(default)]
    depends: Vec<String>,
    /// 模型定义列表。
    models: Vec<ModelDef>,
    /// 是否包含 mail.thread mixin（消息追踪），默认 false。
    #[serde(default)]
    mail_thread: bool,
    /// 是否生成 DTCloud 前端代码（DTCloud-Plus），默认 false。
    #[serde(default)]
    generate_vue: bool,
    /// 是否生成 Flutter 移动端 API 代码，默认 false。
    #[serde(default)]
    generate_mobile_api: bool,
}

#[derive(Deserialize)]
struct ModelDef {
    /// 模型技术名（如 library.book）。
    name: String,
    /// 模型描述（如 图书）。
    description: String,
    /// 字段列表。
    fields: Vec<FieldDef>,
}

#[derive(Deserialize)]
struct FieldDef {
    /// 字段技术名（如 name, author_id）。
    name: String,
    /// 字段类型（Char/Text/Integer/Float/Monetary/Boolean/Date/Datetime/
    /// Selection/Many2one/One2many/Many2many/Html/Binary）。
    #[serde(rename = "type")]
    field_type: String,
    /// 字段标签（如 书名）。
    #[serde(default)]
    label: String,
    /// 是否必填。
    #[serde(default)]
    required: bool,
    /// Many2one 的目标模型（如 res.partner）。
    #[serde(default)]
    comodel: Option<String>,
    /// Selection 的选项列表（如 ["draft","done"]）。
    #[serde(default)]
    selection: Vec<String>,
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
                return Err(CoreError::ToolError(format!(
                    "[{}] {e}",
                    gen.name()
                )));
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

// ── Generator 抽象 ──
//
// 每个文件/视图/目录的产出都是一个独立的 Generator。所有 generator 共享
// `ModuleGenCtx`：模块元数据 + 已创建文件列表 + 输出文案；它们通过
// `run(&mut ctx)` 写入自己的那一部分。这种结构把原本 255 行的串行调度
// 拆成可独立阅读的小段，每段职责单一，添加新文件类型（例如 wireframe
// 工具、只读代码模板）只需 impl Generator 即可，无需改 dispatcher。

/// Shared context for a single scaffold run, threaded through every
/// generator. Owned data (`depends`, `models`) is taken from the parsed
/// `Args` once; downstream generators borrow from it.
struct ModuleGenCtx {
    /// 模块输出根目录，例如 `~/.dtcloud-code/dtcloud/addons_ai/<module>/`.
    pub out_dir: PathBuf,
    /// 模块技术名（如 `library_book`），已校验合法字符。
    pub module: String,
    /// 模块显示名/摘要（用户传入的 `summary` 参数，可能为空）。
    pub summary: String,
    /// 模块依赖列表，默认为 `["base"]`。
    pub depends: Vec<String>,
    /// 是否在所有模型中混入 `mail.thread`。
    pub mail_thread: bool,
    /// 是否生成 DTCloud-Plus 前端代码。
    pub generate_vue: bool,
    /// 是否生成 Flutter (Dart) API 客户端。
    pub generate_mobile_api: bool,
    /// 用户声明的所有模型。
    pub models: Vec<ModelDef>,
    /// 累计已写入磁盘的文件相对路径，供最终消息报告使用。
    pub created_files: Vec<String>,
    /// 前端生成结果摘要（\"N 个文件\"），空串 = 未生成。
    pub frontend_note: String,
    /// 移动端生成结果摘要，空串 = 未生成。
    pub mobile_note: String,
}

/// Each generator produces one slice of the module skeleton. Implementors
/// MUST be `Send + Sync` since they run sequentially inside an async
/// dispatcher without spawning.
#[async_trait::async_trait]
trait Generator: Send + Sync {
    /// Short identifier used in error tags, e.g. `[manifest]`.
    fn name(&self) -> &str;
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError>;
}

// ── 具体 generators ──

/// Creates the standard sub-directories (models/, views/, security/, …).
/// Must run first so subsequent `write_file` calls have parent dirs.
struct DirsGenerator;
#[async_trait::async_trait]
impl Generator for DirsGenerator {
    fn name(&self) -> &str {
        "dirs"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        let dirs = [
            "models",
            "views",
            "security",
            "tests",
            "data",
            "i18n",
            "controllers",
            "static/description",
        ];
        for d in &dirs {
            tokio::fs::create_dir_all(ctx.out_dir.join(d))
                .await
                .map_err(|e| CoreError::ToolError(format!("创建目录失败: {e}")))?;
        }
        // 在 static/description/ 放置 .gitkeep 占位（DTCloud 模块图标目录）
        tokio::fs::write(ctx.out_dir.join("static/description/.gitkeep"), "")
            .await
            .map_err(|e| CoreError::ToolError(format!("写入 .gitkeep 失败: {e}")))?;
        Ok(())
    }
}

/// Writes `<module>/__manifest__.py` with module name, depends, and data list.
struct ManifestGenerator;
#[async_trait::async_trait]
impl Generator for ManifestGenerator {
    fn name(&self) -> &str {
        "manifest"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        let manifest = generate_manifest(&ctx.module, &ctx.summary, &ctx.depends, &ctx.models);
        write_file(&ctx.out_dir, "__manifest__.py", &manifest, &mut ctx.created_files).await
    }
}

/// Writes `models/__init__.py` re-exporting every model file. Runs BEFORE
/// the model `.py` files so the top-level `__init__.py` (written by
/// `RootInitGenerator`) can import them.
struct ModelsInitGenerator;
#[async_trait::async_trait]
impl Generator for ModelsInitGenerator {
    fn name(&self) -> &str {
        "models_init"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        let model_imports: Vec<String> = ctx
            .models
            .iter()
            .map(|m| {
                let file_name = m
                    .name
                    .split('.')
                    .next_back()
                    .unwrap_or("model")
                    .replace('.', "_");
                format!("from . import {file_name}")
            })
            .collect();
        write_file(
            &ctx.out_dir.join("models"),
            "__init__.py",
            &format!("{}\n", model_imports.join("\n")),
            &mut ctx.created_files,
        )
        .await
    }
}

/// Writes one `models/<name>.py` AND one `views/<name>_views.xml` per
/// declared model. Each model is a single generator run internally.
struct PerModelGenerator;
#[async_trait::async_trait]
impl Generator for PerModelGenerator {
    fn name(&self) -> &str {
        "per_model"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        for model in &ctx.models {
            let file_name = model
                .name
                .split('.')
                .next_back()
                .unwrap_or("model")
                .replace('.', "_");
            let class_name = to_pascal_case(&file_name);

            // models/<name>.py
            let py = generate_model_py(model, &class_name, ctx.mail_thread);
            write_file(
                &ctx.out_dir.join("models"),
                &format!("{file_name}.py"),
                &py,
                &mut ctx.created_files,
            )
            .await?;

            // views/<name>_views.xml
            let xml = generate_views_xml(model);
            write_file(
                &ctx.out_dir.join("views"),
                &format!("{file_name}_views.xml"),
                &xml,
                &mut ctx.created_files,
            )
            .await?;
        }
        Ok(())
    }
}

/// Writes the JSON-RPC `controllers/controllers.py` plus its `__init__.py`.
/// Every model gains the four CRUD routes (`list/create/write/unlink`).
struct ControllersGenerator;
#[async_trait::async_trait]
impl Generator for ControllersGenerator {
    fn name(&self) -> &str {
        "controllers"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        let py = generate_controller_py(&ctx.module, &ctx.models);
        write_file(
            &ctx.out_dir.join("controllers"),
            "controllers.py",
            &py,
            &mut ctx.created_files,
        )
        .await?;
        write_file(
            &ctx.out_dir.join("controllers"),
            "__init__.py",
            "from . import controllers\n",
            &mut ctx.created_files,
        )
        .await
    }
}

/// Writes the top-level `<module>/__init__.py` importing models + controllers.
struct RootInitGenerator;
#[async_trait::async_trait]
impl Generator for RootInitGenerator {
    fn name(&self) -> &str {
        "root_init"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        write_file(
            &ctx.out_dir,
            "__init__.py",
            "from . import models\nfrom . import controllers\n",
            &mut ctx.created_files,
        )
        .await
    }
}

/// Writes `views/menus.xml` (only when at least one model exists). Each
/// model gets an `ir.actions.act_window` + `menuitem`.
struct MenusGenerator;
#[async_trait::async_trait]
impl Generator for MenusGenerator {
    fn name(&self) -> &str {
        "menus"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        if ctx.models.is_empty() {
            return Ok(());
        }
        let menus = generate_menus_xml(&ctx.module, &ctx.summary, &ctx.models);
        write_file(&ctx.out_dir.join("views"), "menus.xml", &menus, &mut ctx.created_files).await
    }
}

/// Writes `security/ir.model.access.csv` with one user + one manager row
/// per model.
struct AccessCsvGenerator;
#[async_trait::async_trait]
impl Generator for AccessCsvGenerator {
    fn name(&self) -> &str {
        "access_csv"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        let csv = generate_access_csv(&ctx.models);
        write_file(
            &ctx.out_dir.join("security"),
            "ir.model.access.csv",
            &csv,
            &mut ctx.created_files,
        )
        .await
    }
}

/// Writes `tests/__init__.py` + `tests/test_module.py` (uses the first
/// model in the list).
struct TestsGenerator;
#[async_trait::async_trait]
impl Generator for TestsGenerator {
    fn name(&self) -> &str {
        "tests"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        write_file(
            &ctx.out_dir.join("tests"),
            "__init__.py",
            "from . import test_module\n",
            &mut ctx.created_files,
        )
        .await?;
        let test_py = generate_test_py(&ctx.models);
        write_file(
            &ctx.out_dir.join("tests"),
            "test_module.py",
            &test_py,
            &mut ctx.created_files,
        )
        .await
    }
}

/// Optional: emits Vue3 page + API module files into DTCloud-Plus.
struct VueFrontendGenerator;
#[async_trait::async_trait]
impl Generator for VueFrontendGenerator {
    fn name(&self) -> &str {
        "vue_frontend"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        if !ctx.generate_vue {
            return Ok(());
        }
        if let Some(vue_files) = generate_vue_files(&ctx.module, &ctx.summary, &ctx.models) {
            let plus_dir = dtcloud::dtcloud_plus_path();
            for (rel_path, content) in &vue_files {
                let full_path = plus_dir.join(rel_path);
                if let Some(parent) = full_path.parent() {
                    tokio::fs::create_dir_all(parent).await.ok();
                }
                tokio::fs::write(&full_path, content).await.ok();
            }
            ctx.frontend_note = format!(
                "\n✅ DTCloud 前端代码已生成到 DTCloud-Plus（{} 个文件）",
                vue_files.len()
            );
        }
        Ok(())
    }
}

/// Optional: emits Dart (Flutter) API client + Model into `dtcloud_app/`.
struct DartMobileGenerator;
#[async_trait::async_trait]
impl Generator for DartMobileGenerator {
    fn name(&self) -> &str {
        "dart_mobile"
    }
    async fn run(&self, ctx: &mut ModuleGenCtx) -> StdResult<(), CoreError> {
        if !ctx.generate_mobile_api {
            return Ok(());
        }
        if let Some(dart_files) =
            generate_dart_api_files(&ctx.module, &ctx.summary, &ctx.models)
        {
            // `$HOME` unset: skip the optional mobile-API dart emit
            // instead of silently writing into cwd (round-2 regression).
            let Some(code_dir) = dtcloud::dtcloud_code_dir() else {
                return Ok(());
            };
            let app_dir = code_dir.join("dtcloud_app");
            for (rel_path, content) in &dart_files {
                let full_path = app_dir.join(rel_path);
                if let Some(parent) = full_path.parent() {
                    tokio::fs::create_dir_all(parent).await.ok();
                }
                tokio::fs::write(&full_path, content).await.ok();
            }
            ctx.mobile_note = format!(
                "\n✅ Flutter 移动端 API 代码已生成（{} 个文件）",
                dart_files.len()
            );
        }
        Ok(())
    }
}

/// Return the canonical generator chain. Order matters: DirsGenerator
/// must precede any file writer; PerModelGenerator must precede
/// RootInitGenerator so the import targets exist.
fn generators() -> Vec<Box<dyn Generator>> {
    vec![
        Box::new(DirsGenerator),
        Box::new(ManifestGenerator),
        Box::new(ModelsInitGenerator),
        Box::new(PerModelGenerator),
        Box::new(ControllersGenerator),
        Box::new(RootInitGenerator),
        Box::new(MenusGenerator),
        Box::new(AccessCsvGenerator),
        Box::new(TestsGenerator),
        Box::new(VueFrontendGenerator),
        Box::new(DartMobileGenerator),
    ]
}

// ── 生成函数 ──

fn generate_manifest(name: &str, summary: &str, depends: &[String], models: &[ModelDef]) -> String {
    let display_name = if summary.is_empty() {
        name.to_string()
    } else {
        summary.to_string()
    };
    // 显示名拼入 Python 字符串字面量，用 py_str 转义防注入
    let display_lit = py_str(&display_name);
    let deps_str = depends
        .iter()
        .map(|d| py_str(d))
        .collect::<Vec<_>>()
        .join(", ");

    // 构建 data 列表：security + 每个模型的视图 + 菜单
    let mut data_entries: Vec<String> = vec![py_str("security/ir.model.access.csv")];
    for model in models {
        let file_name = model
            .name
            .split('.')
            .next_back()
            .unwrap_or("model")
            .replace('.', "_");
        data_entries.push(py_str(&format!("views/{file_name}_views.xml")));
    }
    data_entries.push(py_str("views/menus.xml"));
    let data_str = data_entries
        .iter()
        .map(|d| format!("        {d},"))
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

{{
    'name': {display_lit},
    'version': '1.0.0',
    'summary': {display_lit},
    'description': {display_lit},
    'author': 'DTCloud',
    'website': 'https://www.dtcloud360.com',
    'license': 'LGPL-3',
    'category': 'Uncategorized',
    'depends': [{deps_str}],
    'data': [
{data_str}
    ],
    'installable': True,
    'application': True,
}}
"#,
        display_lit = display_lit,
        deps_str = deps_str,
        data_str = data_str,
    )
}

fn generate_model_py(model: &ModelDef, class_name: &str, mail_thread: bool) -> String {
    let mut inherits = String::new();
    if mail_thread {
        inherits.push_str("    _inherit = ['mail.thread', 'mail.activity.mixin']\n");
    }

    // 如果模型有 name 字段，自动设 _rec_name = 'name'
    let rec_name = if model.fields.iter().any(|f| f.name == "name") {
        "    _rec_name = 'name'\n"
    } else {
        ""
    };

    let mut fields_code = String::new();
    for f in &model.fields {
        fields_code.push_str(&generate_field_py(f));
        fields_code.push('\n');
    }

    // 追加 active 字段（归档支持）
    if !model.fields.iter().any(|f| f.name == "active") {
        fields_code.push_str("    active = fields.Boolean(string='启用', default=True)\n");
    }

    format!(
        r#"# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

from dtcloud import models, fields, api
from dtcloud.exceptions import UserError, ValidationError


class {class_name}(models.Model):
    """{desc_doc}"""

    _name = {name_lit}
    _description = {desc_lit}
    _order = 'id desc'
{rec_name}{inherits}
{fields_code}
"#,
        class_name = class_name,
        desc_doc = py_text(&model.description),
        name_lit = py_str(&model.name),
        desc_lit = py_str(&model.description),
        rec_name = rec_name,
        inherits = inherits,
        fields_code = fields_code,
    )
}

fn generate_field_py(f: &FieldDef) -> String {
    let required = if f.required { ", required=True" } else { "" };
    let label_raw = if f.label.is_empty() {
        f.name.clone()
    } else {
        f.label.clone()
    };
    // 标签拼入 Python 字符串字面量，用 py_str 转义防注入
    let label = py_str(&label_raw);

    match f.field_type.as_str() {
        "Many2one" | "Many2oneReference" => {
            let comodel = py_str(f.comodel.as_deref().unwrap_or("res.partner"));
            format!(
                "    {name} = fields.{ftype}({comodel}, string={label}{required})",
                name = f.name,
                ftype = f.field_type,
                comodel = comodel,
                label = label,
                required = required
            )
        }
        "One2many" => {
            let comodel = py_str(f.comodel.as_deref().unwrap_or("res.partner"));
            let inverse = py_str(&format!("{}_id", f.name));
            format!(
                "    {name} = fields.One2many({comodel}, {inverse}, string={label})",
                name = f.name,
                comodel = comodel,
                inverse = inverse,
                label = label
            )
        }
        "Many2many" => {
            let comodel = py_str(f.comodel.as_deref().unwrap_or("res.partner"));
            format!(
                "    {name} = fields.Many2many({comodel}, string={label})",
                name = f.name,
                comodel = comodel,
                label = label
            )
        }
        "Selection" => {
            let opts: String = f
                .selection
                .iter()
                .map(|s| format!("({}, {})", py_str(s), py_str(s)))
                .collect::<Vec<_>>()
                .join(", ");
            if opts.is_empty() {
                format!("    {name} = fields.Selection([(\"draft\", \"草稿\")], string={label}{required})", name = f.name, label = label, required = required)
            } else {
                format!(
                    "    {name} = fields.Selection([{opts}], string={label}{required})",
                    name = f.name,
                    opts = opts,
                    label = label,
                    required = required
                )
            }
        }
        _ => {
            format!(
                "    {name} = fields.{ftype}(string={label}{required})",
                name = f.name,
                ftype = f.field_type,
                label = label,
                required = required
            )
        }
    }
}

fn generate_views_xml(model: &ModelDef) -> String {
    let model_name = &model.name;
    let file_name = model_name.split('.').next_back().unwrap_or("model");
    let _label = if model.description.is_empty() {
        file_name
    } else {
        &model.description
    };

    // 收集简单字段用于 tree/form 视图
    let simple_fields: Vec<&FieldDef> = model
        .fields
        .iter()
        .filter(|f| {
            !matches!(
                f.field_type.as_str(),
                "One2many" | "Many2many" | "Html" | "Binary"
            )
        })
        .take(6)
        .collect();

    let tree_fields: String = simple_fields
        .iter()
        .map(|f| {
            format!(
                "                    <field name=\"{}\"/>",
                xml_escape(&f.name)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let form_fields: String = simple_fields
        .iter()
        .map(|f| {
            format!(
                "                        <field name=\"{}\"/>",
                xml_escape(&f.name)
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    let o2m_fields: String = model.fields.iter()
        .filter(|f| matches!(f.field_type.as_str(), "One2many"))
        .map(|f| {
            let label = if f.label.is_empty() { f.name.clone() } else { f.label.clone() };
            format!(
                "                        <notebook><page name=\"{name}\" string=\"{label}\"><field name=\"{name}\"/></page></notebook>",
                name = xml_escape(&f.name),
                label = xml_escape(&label),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <!-- 列表视图 -->
    <record id="view_{mod}_list" model="ir.ui.view">
        <field name="name">{mod}.list</field>
        <field name="model">{model}</field>
        <field name="arch" type="xml">
            <list>
{tree_fields}
            </list>
        </field>
    </record>

    <!-- 表单视图 -->
    <record id="view_{mod}_form" model="ir.ui.view">
        <field name="name">{mod}.form</field>
        <field name="model">{model}</field>
        <field name="arch" type="xml">
            <form>
                <sheet>
                    <group>
{form_fields}
                    </group>
{o2m_fields}
                </sheet>
            </form>
        </field>
    </record>

    <!-- 搜索视图 -->
    <record id="view_{mod}_search" model="ir.ui.view">
        <field name="name">{mod}.search</field>
        <field name="model">{model}</field>
        <field name="arch" type="xml">
            <search>
                <field name="{search_field}"/>
            </search>
        </field>
    </record>
</dtcloud>
"#,
        mod = xml_escape(file_name),
        model = xml_escape(model_name),
        tree_fields = tree_fields,
        form_fields = form_fields,
        o2m_fields = if o2m_fields.is_empty() { String::new() } else { format!("\n{o2m_fields}\n") },
        search_field = simple_fields.first().map_or("id", |f| f.name.as_str()),
    )
}

fn generate_menus_xml(module: &str, _summary: &str, models: &[ModelDef]) -> String {
    let root_id = format!("menu_{module}_root");

    let mut menu_items = String::new();
    for model in models {
        let mod_short = model.name.split('.').next_back().unwrap_or("model");
        let label_raw = if model.description.is_empty() {
            mod_short.to_string()
        } else {
            model.description.clone()
        };
        let action_id = format!("action_{mod_short}");
        let menu_id = format!("menu_{mod_short}");

        menu_items.push_str(&format!(
            r#"    <record id="{action_id}" model="ir.actions.act_window">
        <field name="name">{label}</field>
        <field name="res_model">{model_name}</field>
        <field name="view_mode">list,form</field>
    </record>
    <menuitem id="{menu_id}" name="{label}" parent="{root_id}" action="{action_id}" sequence="10"/>

"#,
            action_id = xml_escape(&action_id),
            label = xml_escape(&label_raw),
            model_name = xml_escape(&model.name),
            menu_id = xml_escape(&menu_id),
            root_id = xml_escape(&root_id),
        ));
    }

    let root_label_raw = if _summary.is_empty() {
        module.to_string()
    } else {
        _summary.to_string()
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <menuitem id="{root_id}" name="{root_label}" sequence="10"/>

{menu_items}</dtcloud>
"#,
        root_id = xml_escape(&root_id),
        root_label = xml_escape(&root_label_raw),
        menu_items = menu_items,
    )
}

fn generate_access_csv(models: &[ModelDef]) -> String {
    let mut rows = String::from(
        "id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink\n",
    );
    for model in models {
        let mod_short = model.name.split('.').next_back().unwrap_or("model");
        let model_xml_id = model.name.replace('.', "_");
        rows.push_str(&format!(
            "access_{mod_short}_user,{mod_short} user,model_{model_xml_id},base.group_user,1,0,0,0\n",
            mod_short = mod_short,
            model_xml_id = model_xml_id,
        ));
        rows.push_str(&format!(
            "access_{mod_short}_manager,{mod_short} manager,model_{model_xml_id},base.group_system,1,1,1,1\n",
            mod_short = mod_short,
            model_xml_id = model_xml_id,
        ));
    }
    rows
}

/// 生成 JSON-RPC Controller（对外 API），与 Vue/Dart API 模块对应。
///
/// 为每个模型生成 CRUD 路由：list / create / write / unlink + 业务方法占位。
fn generate_controller_py(module_name: &str, models: &[ModelDef]) -> String {
    let pascal = to_pascal_case(module_name);
    let mut routes = String::new();

    for model in models {
        let model_dot = &model.name;
        let mod_short = model_dot.split('.').next_back().unwrap_or("model");
        // URL 基路径包含模型短名，避免多模型路由冲突：
        // /api/library/management/book/list vs /api/library/management/loan/list
        let api_base = format!("/api/{}/{}", module_name.replace('_', "/"), mod_short);
        let label_raw = if model.description.is_empty() {
            mod_short.to_string()
        } else {
            model.description.clone()
        };
        // 标签用于 Python 注释 / 文档字符串，用 py_text 转义防越界
        let label = py_text(&label_raw);

        // 收集字段名（排除 One2many/Many2many 关系字段）
        let field_names: Vec<&str> = model
            .fields
            .iter()
            .filter(|f| !matches!(f.field_type.as_str(), "One2many" | "Many2many"))
            .map(|f| f.name.as_str())
            .collect();
        let fields_py = field_names
            .iter()
            .map(|f| py_str(f))
            .collect::<Vec<_>>()
            .join(", ");

        // 路由路径 / 模型名拼入 Python 字符串字面量，用 py_str 转义防注入
        let route_list = py_str(&format!("{}/list", api_base));
        let route_create = py_str(&format!("{}/create", api_base));
        let route_write = py_str(&format!("{}/write", api_base));
        let route_unlink = py_str(&format!("{}/unlink", api_base));
        let dot = py_str(model_dot);

        routes.push_str(&format!(
            r#"    # === {label} CRUD ===
    @http.route({route_list}, type='json', auth='user')
    def {short}_list(self, **kw):
        """获取{label}列表（分页）"""
        page = kw.get('page', 1)
        limit = kw.get('limit', 20)
        domain = kw.get('domain', [])
        Model = request.env[{dot}]
        total = Model.search_count(domain)
        records = Model.search(domain, offset=(page - 1) * limit, limit=limit, order='id desc')
        data = records.read([{fields}])
        return {{"list": data, "total": total}}

    @http.route({route_create}, type='json', auth='user')
    def {short}_create(self, **kw):
        """创建{label}"""
        record = request.env[{dot}].create(kw)
        return {{"id": record.id}}

    @http.route({route_write}, type='json', auth='user')
    def {short}_write(self, **kw):
        """更新{label}"""
        rec_id = kw.pop('id', None)
        request.env[{dot}].browse(rec_id).write(kw)
        return {{"success": True}}

    @http.route({route_unlink}, type='json', auth='user')
    def {short}_unlink(self, **kw):
        """删除{label}"""
        request.env[{dot}].browse(kw.get('id')).unlink()
        return {{"success": True}}

"#,
            route_list = route_list,
            route_create = route_create,
            route_write = route_write,
            route_unlink = route_unlink,
            short = mod_short.replace('.', "_"),
            dot = dot,
            label = label,
            fields = fields_py,
        ));
    }

    format!(
        r#"# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import logging
from dtcloud import http
from dtcloud.http import request

_logger = logging.getLogger(__name__)


class {Pascal}Controller(http.Controller):
    """{module_name} 模块对外 API（JSON-RPC）

    与前端 DTCloud / Flutter 移动端 API 模块对应。
    URL 规范: /api/<模块名>/<模型名>/<操作>
    """

{routes}
"#,
        Pascal = pascal,
        module_name = module_name,
        routes = routes,
    )
}

fn generate_test_py(models: &[ModelDef]) -> String {
    if models.is_empty() {
        return "# -*- coding: utf-8 -*-\nfrom dtcloud.tests.common import TransactionCase\n"
            .to_string();
    }
    let model = &models[0];
    let model_name = &model.name;
    let file_name = model_name.split('.').next_back().unwrap_or("model");
    let class_name = to_pascal_case(file_name);

    format!(
        r#"# -*- coding: utf-8 -*-
from dtcloud.tests.common import TransactionCase


class Test{ClassName}(TransactionCase):
    """{model_doc} 模型测试"""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.{file_name} = cls.env[{model_lit}].create({{
            'name': '测试记录',
        }})

    def test_create(self):
        """测试创建记录"""
        self.assertEqual(self.{file_name}.name, '测试记录')
"#,
        ClassName = class_name,
        model_doc = py_text(model_name),
        model_lit = py_str(model_name),
        file_name = file_name,
    )
}

// ── 工具函数 ──

// ── 转义辅助：防止用户可控串注入到生成的代码（Python / XML / TS / Dart）中 ──

/// 生成双引号字符串字面量（JSON 编码）。
/// JSON 字符串同时也是合法的 Python / TypeScript / JavaScript 双引号字符串字面量，
/// 可彻底消除引号 / 反斜杠 / 换行造成的代码注入。
fn py_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// 转义用户串，使其可安全出现在 Python 注释（`#`）或三引号文档字符串正文中：
/// 转义反斜杠、中和三引号、移除换行（防止注释越界或文档字符串提前结束）。
fn py_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace("\"\"\"", "\\\"\\\"\\\"")
        .replace(['\n', '\r'], " ")
}

/// 转义用户串使其可安全出现在单行注释（TS `//` / Dart `///`）中：仅移除换行。
fn comment_text(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}

/// 生成单引号字符串字面量（Dart），转义反斜杠 / 单引号 / 控制字符。
fn dart_str(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// XML 属性值 / 文本节点转义（`&` 必须最先转义）。
fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

fn to_pascal_case(s: &str) -> String {
    s.split('_')
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

async fn write_file(
    dir: &std::path::Path,
    name: &str,
    content: &str,
    created: &mut Vec<String>,
) -> Result<()> {
    let path = dir.join(name);
    tokio::fs::write(&path, content)
        .await
        .map_err(|e| CoreError::ToolError(format!("写入 {} 失败: {e}", path.display())))?;
    let rel = path
        .strip_prefix(dtcloud::dtcloud_addons_ai_dir())
        .unwrap_or(&path)
        .display()
        .to_string();
    created.push(rel);
    Ok(())
}

// ---------------------------------------------------------------------------
// DTCloud 前端代码生成（DTCloud-Plus）
// ---------------------------------------------------------------------------

/// 生成 DTCloud 前端代码（页面 + API 模块），返回 (相对路径, 内容) 列表。
fn generate_vue_files(
    module_name: &str,
    _summary: &str,
    models: &[ModelDef],
) -> Option<Vec<(String, String)>> {
    if models.is_empty() {
        return None;
    }

    let view_name = to_camel_case(module_name); // library_book → libraryBook
    let mut files = Vec::new();

    // 1. API 模块: src/api/modules/<module>.ts — 为每个模型生成 CRUD API
    let mut api_entries = Vec::new();
    for model in models {
        let mod_short = model.name.split('.').next_back().unwrap_or("model");
        let api_base = format!("/api/{}/{}", module_name.replace('_', "/"), mod_short);
        let label_raw = if model.description.is_empty() {
            mod_short.to_string()
        } else {
            model.description.clone()
        };
        // 标签用于 TS 单行注释，用 comment_text 转义防越界
        let label = comment_text(&label_raw);
        // 路由路径拼入 TS 双引号字符串，用 py_str（JSON 串）转义防注入
        let route_list = py_str(&format!("{}/list", api_base));
        let route_create = py_str(&format!("{}/create", api_base));
        let route_write = py_str(&format!("{}/write", api_base));
        let route_unlink = py_str(&format!("{}/unlink", api_base));

        api_entries.push(format!(
            r#"// 获取{label}列表
export const get{View}ListApi = (params: any) => {{
  return http.post({route_list}, params);
}};

// 创建{label}
export const create{View}Api = (params: any) => {{
  return http.post({route_create}, params);
}};

// 更新{label}
export const edit{View}Api = (params: any) => {{
  return http.post({route_write}, params);
}};

// 删除{label}
export const delete{View}Api = (id: number) => {{
  return http.post({route_unlink}, {{ id }});
}};
"#,
            View = to_pascal_case(mod_short),
            route_list = route_list,
            route_create = route_create,
            route_write = route_write,
            route_unlink = route_unlink,
            label = label,
        ));
    }
    let api_ts = format!("import http from \"@/api\";\n\n{}", api_entries.join("\n"));
    files.push((format!("src/api/modules/{module_name}.ts"), api_ts));

    // 2. 页面: src/views/<module>/index.vue — 用第一个模型的主视图
    let primary_model = &models[0];
    let columns: String = {
        let mut cols = Vec::new();
        for f in primary_model.fields.iter().take(6) {
            let label_raw = if f.label.is_empty() {
                f.name.clone()
            } else {
                f.label.clone()
            };
            // 字段名 / 标签拼入 TS 双引号字符串，用 py_str 转义防注入
            cols.push(format!(
                r#"    {{ prop: {name}, label: {label} }},"#,
                name = py_str(&f.name),
                label = py_str(&label_raw),
            ));
        }
        cols.push(
            r#"    { prop: "operation", label: "操作", width: 180, fixed: "right" },"#.to_string(),
        );
        cols.join("\n")
    };

    let vue_file = format!(
        r#"<template>
  <div class="main-box">
    <ProTable
      ref="proTable"
      :columns="columns"
      :request-api="getListApi"
    >
      <template #tableHeader>
        <el-button type="primary" :icon="CirclePlus" @click="openDrawer('新增')">新增</el-button>
      </template>
      <template #operation="scope">
        <el-button type="primary" link :icon="EditPen" @click="openDrawer('编辑', scope.row)">编辑</el-button>
        <el-button type="primary" link :icon="Delete" @click="handleDelete(scope.row)">删除</el-button>
      </template>
    </ProTable>
  </div>
</template>

<script setup lang="ts" name="{view_name}">
import {{ ref, reactive }} from "vue";
import {{ ElMessage, ElMessageBox }} from "element-plus";
import ProTable from "@/components/ProTable/index.vue";
import {{ ColumnProps }} from "@/components/ProTable/interface";
import {{ CirclePlus, Delete, EditPen }} from "@element-plus/icons-vue";
import {{ get{PascalModel}ListApi, delete{PascalModel}Api }} from "@/api/modules/{module_name}";

// ProTable 实例
const proTable = ref();

// 表格配置
const columns = reactive<ColumnProps[]>([
{columns}
]);

// 删除
const handleDelete = async (row: any) => {{
  await ElMessageBox.confirm("确认删除该记录？", "提示");
  await delete{PascalModel}Api(row.id);
  ElMessage.success("删除成功");
  proTable.value?.getTableList();
}};

// 新增/编辑弹窗（简化版，实际用 Drawer/Dialog 组件）
const openDrawer = (type: string, row?: any) => {{
  ElMessage.info(type + "功能待实现");
}};
</script>
"#,
        view_name = view_name,
        PascalModel = to_pascal_case(primary_model.name.split('.').next_back().unwrap_or("model")),
        module_name = module_name,
        columns = columns,
    );
    files.push((format!("src/views/{view_name}/index.vue"), vue_file));

    Some(files)
}

// ---------------------------------------------------------------------------
// Flutter 移动端 API 代码生成（Dart）
// ---------------------------------------------------------------------------

/// 生成 Flutter (Dart) API 客户端代码，返回 (相对路径, 内容) 列表。
fn generate_dart_api_files(
    module_name: &str,
    summary: &str,
    models: &[ModelDef],
) -> Option<Vec<(String, String)>> {
    if models.is_empty() {
        return None;
    }

    let pascal = to_pascal_case(module_name); // LibraryBook
    let _model_dot = &models[0].name; // library.book
    let mod_short = _model_dot.split('.').next_back().unwrap_or("model");
    let api_base = format!("/api/{}/{}", module_name.replace('_', "/"), mod_short);

    let mut files = Vec::new();

    // 1. API 类: lib/common/api/<module>.dart
    // summary 用于 Dart 文档注释（///），用 comment_text 转义防越界
    let summary_doc = comment_text(summary);
    // 路由路径拼入 Dart 单引号字符串，用 dart_str 转义防注入
    let route_list = dart_str(&format!("{}/list", api_base));
    let route_create = dart_str(&format!("{}/create", api_base));
    let route_write = dart_str(&format!("{}/write", api_base));
    let route_unlink = dart_str(&format!("{}/unlink", api_base));

    let api_dart = format!(
        r#"/// {summary_doc} API
/// 自动生成——与后端 Controller JSON-RPC 接口对应。

import 'package:dio/dio.dart';
import 'package:flutter_base/common/services/ai_http.dart';
import 'package:flutter_base/global.dart';
import '../models/api/{module_name}/{module_name}_model.dart';

class {Pascal}Api {{
  static final _http = Global.getIt<AiHttp>();

  /// 获取{summary_doc}列表（分页）
  static Future<{Pascal}PageResult> list({{
    int page = 1,
    int limit = 20,
    List<dynamic>? domain,
  }}) async {{
    final res = await _http.post({route_list}, data: {{
      'page': page,
      'limit': limit,
      if (domain != null) 'domain': domain,
    }});
    return {Pascal}PageResult.fromJson(res.data ?? {{}});
  }}

  /// 创建{summary_doc}
  static Future<int> create(Map<String, dynamic> values) async {{
    final res = await _http.post({route_create}, data: values);
    return res.data?['id'] ?? 0;
  }}

  /// 更新{summary_doc}
  static Future<bool> write(int id, Map<String, dynamic> values) async {{
    values['id'] = id;
    await _http.post({route_write}, data: values);
    return true;
  }}

  /// 删除{summary_doc}
  static Future<bool> unlink(int id) async {{
    await _http.post({route_unlink}, data: {{'id': id}});
    return true;
  }}
}}
"#,
        Pascal = pascal,
        module_name = module_name,
        summary_doc = summary_doc,
        route_list = route_list,
        route_create = route_create,
        route_write = route_write,
        route_unlink = route_unlink,
    );
    files.push((format!("lib/common/api/{module_name}.dart"), api_dart));

    // 2. Model 类: lib/common/models/api/<module>/<module>_model.dart
    let fields_dart: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let dart_type = match f.field_type.as_str() {
                "Integer" | "Float" | "Monetary" => "int?",
                "Boolean" => "bool?",
                "Many2one" | "Many2oneReference" => "int?",
                _ => "String?",
            };
            lines.push(format!(
                "  final {dart_type} {name};",
                dart_type = dart_type,
                name = f.name
            ));
        }
        lines.join("\n")
    };

    let from_json: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let dart_type = match f.field_type.as_str() {
                "Integer" | "Float" | "Monetary" => "int?",
                "Boolean" => "bool?",
                "Many2one" | "Many2oneReference" => "int?",
                _ => "String?",
            };
            // 字段名拼入 Dart 单引号字符串字面量，用 dart_str 转义防注入
            let name_lit = dart_str(&f.name);
            lines.push(format!(
                "      {name}: json[{name_lit}] as {dart_type},",
                name = f.name,
                name_lit = name_lit,
                dart_type = dart_type
            ));
        }
        lines.join("\n")
    };

    let to_json: String = {
        let mut lines = Vec::new();
        for f in &models[0].fields {
            let name_lit = dart_str(&f.name);
            lines.push(format!(
                "        {name_lit}: {name},",
                name_lit = name_lit,
                name = f.name
            ));
        }
        lines.join("\n")
    };

    let model_dart = format!(
        r#"/// {summary_doc} 数据模型
/// 自动生成。

class {Pascal}Model {{
{fields}

  {Pascal}Model({{
{constructor_args}
  }});

  factory {Pascal}Model.fromJson(Map<String, dynamic> json) {{
    return {Pascal}Model(
{from_json}
    );
  }}

  Map<String, dynamic> toJson() => {{
{to_json}
  }};
}}

/// 分页结果
class {Pascal}PageResult {{
  final List<{Pascal}Model> list;
  final int total;
  final int page;
  final int limit;

  {Pascal}PageResult({{
    required this.list,
    required this.total,
    required this.page,
    required this.limit,
  }});

  factory {Pascal}PageResult.fromJson(Map<String, dynamic> json) {{
    final rawList = json['list'] as List? ?? [];
    return {Pascal}PageResult(
      list: rawList.map((e) => {Pascal}Model.fromJson(e as Map<String, dynamic>)).toList(),
      total: json['total'] as int? ?? 0,
      page: json['page'] as int? ?? 1,
      limit: json['limit'] as int? ?? 20,
    );
  }}
}}
"#,
        Pascal = pascal,
        summary_doc = summary_doc,
        fields = fields_dart,
        constructor_args = models[0]
            .fields
            .iter()
            .map(|f| format!("    this.{name},", name = f.name))
            .collect::<Vec<_>>()
            .join("\n"),
        from_json = from_json,
        to_json = to_json,
    );
    files.push((
        format!("lib/common/models/api/{module_name}/{module_name}_model.dart"),
        model_dart,
    ));

    Some(files)
}

/// snake_case → camelCase（library_book → libraryBook）
fn to_camel_case(s: &str) -> String {
    let mut result = String::new();
    let mut upper_next = false;
    for ch in s.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            result.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            result.push(ch);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    //! 单元测试：直接调用生成函数（私有但同模块可见），不依赖 `Tool::execute`，
    //! 也不依赖 `dtcloud::detect_dtcloud()` 或 `~/.dtcloud-code/dtcloud/` 路径。
    //! 这样测试在任意开发机上都能跑，且速度快、无副作用。

    use super::*;

    fn make_book_model() -> ModelDef {
        ModelDef {
            name: "library.book".to_string(),
            description: "图书".to_string(),
            fields: vec![
                FieldDef {
                    name: "name".to_string(),
                    field_type: "Char".to_string(),
                    label: "书名".to_string(),
                    required: true,
                    comodel: None,
                    selection: vec![],
                },
                FieldDef {
                    name: "author_id".to_string(),
                    field_type: "Many2one".to_string(),
                    label: "作者".to_string(),
                    required: false,
                    comodel: Some("res.partner".to_string()),
                    selection: vec![],
                },
                FieldDef {
                    name: "state".to_string(),
                    field_type: "Selection".to_string(),
                    label: "状态".to_string(),
                    required: false,
                    comodel: None,
                    selection: vec!["draft".to_string(), "published".to_string()],
                },
            ],
        }
    }

    fn make_loan_model() -> ModelDef {
        ModelDef {
            name: "library.loan".to_string(),
            description: "借阅".to_string(),
            fields: vec![FieldDef {
                name: "name".to_string(),
                field_type: "Char".to_string(),
                label: "借阅号".to_string(),
                required: true,
                comodel: None,
                selection: vec![],
            }],
        }
    }

    #[test]
    fn generates_manifest_with_correct_keys() {
        // 最简合法输入：模块名 + 一个模型 → 期望生成符合 DTCloud 规范的 manifest。
        let models = vec![make_book_model()];
        let deps = vec!["base".to_string()];
        let manifest = generate_manifest("library", "图书管理", &deps, &models);

        // 关键键必须都在；display_lit 用 py_str（JSON 编码）生成，中文无需转义
        assert!(
            manifest.contains("'name': \"图书管理\""),
            "manifest 必须包含 'name': \"图书管理\"，实际:\n{manifest}"
        );
        assert!(
            manifest.contains("'version': '1.0.0'"),
            "manifest 必须固定为 1.0.0:\n{manifest}"
        );
        assert!(
            manifest.contains("'depends': [\"base\"]"),
            "manifest depends 应包含 base:\n{manifest}"
        );
        assert!(
            manifest.contains("'installable': True"),
            "manifest installable 必须为 True:\n{manifest}"
        );
        assert!(
            manifest.contains("'license': 'LGPL-3'"),
            "manifest license 必须为 LGPL-3:\n{manifest}"
        );
        // data 列表应自动包含 security CSV + 每个模型的视图 + 菜单
        assert!(
            manifest.contains("\"security/ir.model.access.csv\""),
            "data 必须包含 access csv:\n{manifest}"
        );
        assert!(
            manifest.contains("\"views/book_views.xml\""),
            "data 必须包含 book_views.xml:\n{manifest}"
        );
        assert!(
            manifest.contains("\"views/menus.xml\""),
            "data 必须包含 menus.xml:\n{manifest}"
        );
    }

    #[test]
    fn generates_view_xml_with_dtcloud_root() {
        // 生成模型视图 XML → 必须用 <dtcloud> 根标签（DTCloud 5.x）
        let model = make_book_model();
        let xml = generate_views_xml(&model);

        // DTCloud 合规：根标签必须是 <dtcloud>
        assert!(
            xml.contains("<dtcloud>"),
            "视图根标签必须是 <dtcloud>:\n{xml}"
        );
        assert!(
            !xml.contains("<openerp"),
            "DTCloud 不允许旧版 <openerp> 根标签:\n{xml}"
        );
        // XML 声明
        assert!(
            xml.contains("<?xml version=\"1.0\" encoding=\"utf-8\"?>"),
            "XML 头缺失:\n{xml}"
        );
        // 模型字段必须出现在 tree/form 视图中
        assert!(
            xml.contains("<field name=\"name\"/>"),
            "视图应包含 name 字段:\n{xml}"
        );
        assert!(
            xml.contains("<field name=\"author_id\"/>"),
            "视图应包含 author_id 字段:\n{xml}"
        );
        // 必须声明三个标准视图（tree / form / search）
        assert!(xml.contains("view_book_list"), "缺少 list 视图:\n{xml}");
        assert!(xml.contains("view_book_form"), "缺少 form 视图:\n{xml}");
        assert!(
            xml.contains("view_book_search"),
            "缺少 search 视图:\n{xml}"
        );
    }

    #[test]
    fn generates_ir_model_access_csv_with_all_models() {
        // access CSV 必须为每个模型同时生成 user/manager 两条权限记录。
        let models = vec![make_book_model()];
        let csv = generate_access_csv(&models);

        // CSV 表头固定
        assert!(
            csv.starts_with(
                "id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink\n"
            ),
            "CSV 表头必须为标准 8 列:\n{csv}"
        );
        // 模型 library.book → 文件名 book，xml_id library_book
        assert!(
            csv.contains("access_book_user,book user,model_library_book,base.group_user,1,0,0,0"),
            "缺少 user 权限行:\n{csv}"
        );
        assert!(
            csv.contains(
                "access_book_manager,book manager,model_library_book,base.group_system,1,1,1,1"
            ),
            "缺少 manager 权限行:\n{csv}"
        );
    }

    #[test]
    fn generates_with_two_models_produces_four_csv_rows() {
        // 两个模型 → 每模型 user + manager 共 4 行数据 + 1 行表头 = 5 行。
        let models = vec![make_book_model(), make_loan_model()];
        let csv = generate_access_csv(&models);
        // 统计 access_*_user 行数（每个模型恰好 1 行 user 权限），
        // 应当 == 输入模型数。
        let user_rows = csv
            .lines()
            .filter(|l| l.starts_with("access_") && l.contains("_user,"))
            .count();
        let manager_rows = csv
            .lines()
            .filter(|l| l.starts_with("access_") && l.contains("_manager,"))
            .count();
        assert_eq!(
            user_rows, 2,
            "两个模型应产生 2 条 user 权限行，实际 {user_rows}:\n{csv}"
        );
        assert_eq!(
            manager_rows, 2,
            "两个模型应产生 2 条 manager 权限行，实际 {manager_rows}:\n{csv}"
        );
        // 两个模型各自的 model xml_id 都应在 CSV 里出现
        assert!(
            csv.contains("model_library_book"),
            "缺少 library_book 模型 xml_id:\n{csv}"
        );
        assert!(
            csv.contains("model_library_loan"),
            "缺少 library_loan 模型 xml_id:\n{csv}"
        );
    }

    #[test]
    fn access_csv_escapes_special_chars_in_model_descriptions() {
        // 模型描述中的双引号 / 反斜杠可能进入元组第二列的显示名位置，
        // 通过 py_str（JSON 编码）转义后可安全嵌入 Python 字符串。
        let model = ModelDef {
            name: "weird.model".to_string(),
            description: r#"测试 "quote" 与 \ 反斜杠"#.to_string(),
            fields: vec![FieldDef {
                name: "name".to_string(),
                field_type: "Char".to_string(),
                label: "label".to_string(),
                required: false,
                comodel: None,
                selection: vec![],
            }],
        };
        let csv = generate_access_csv(std::slice::from_ref(&model));
        // access 行必须存在 — 描述不直接进入 CSV，但生成过程不能 panic
        assert!(
            csv.contains("access_model_user"),
            "描述含特殊字符不应破坏 CSV 生成:\n{csv}"
        );
        assert!(
            csv.contains("model_weird_model"),
            "model xml_id 必须用下划线替换点:\n{csv}"
        );
    }

    #[test]
    fn generates_model_py_with_correct_imports_and_class() {
        // 生成的模型 Python 代码必须用 from dtcloud import（不是 from odoo import）
        let model = make_book_model();
        let py = generate_model_py(&model, "LibraryBook", false);
        assert!(
            py.contains("from dtcloud import"),
            "模型代码必须用 from dtcloud import:\n{py}"
        );
        assert!(
            !py.contains("from odoo import"),
            "模型代码不能使用 from odoo import:\n{py}"
        );
        assert!(
            py.contains("class LibraryBook"),
            "模型代码必须包含正确的类名:\n{py}"
        );
        assert!(
            py.contains("_name = "),
            "模型代码必须包含 _name:\n{py}"
        );
        assert!(
            py.contains("fields.Char"),
            "模型代码必须包含字段定义:\n{py}"
        );
    }

    #[test]
    fn generates_model_py_with_mail_thread() {
        // mail_thread=True 时应包含 _inherit = ['mail.thread']
        let model = make_book_model();
        let py = generate_model_py(&model, "LibraryBook", true);
        assert!(
            py.contains("mail.thread"),
            "mail_thread=True 时应包含 mail.thread mixin:\n{py}"
        );
    }

    #[test]
    fn generates_controller_py_with_json_rpc_endpoints() {
        // 控制器必须生成 JSON-RPC 端点 (type='json', auth='user')
        let models = vec![make_book_model()];
        let py = generate_controller_py("library_book", &models);
        assert!(
            py.contains("type='json'"),
            "控制器必须用 type='json':\n{py}"
        );
        assert!(
            py.contains("auth='user'"),
            "控制器必须用 auth='user':\n{py}"
        );
        assert!(
            py.contains("/api/"),
            "控制器必须生成 /api/ 端点:\n{py}"
        );
        assert!(
            py.contains("http.Controller"),
            "控制器必须继承 http.Controller:\n{py}"
        );
    }

    #[test]
    fn generates_menus_xml_with_dtcloud_root_and_actions() {
        // 菜单 XML 必须用 <dtcloud> 根标签 + ir.actions.act_window
        let models = vec![make_book_model()];
        let xml = generate_menus_xml("library_book", "图书管理", &models);
        assert!(
            xml.contains("<dtcloud>"),
            "菜单 XML 必须用 <dtcloud> 根标签:\n{xml}"
        );
        assert!(
            xml.contains("ir.actions.act_window"),
            "菜单 XML 必须包含 act_window 动作:\n{xml}"
        );
        assert!(
            xml.contains("list,form"),
            "菜单 XML view_mode 必须用 list,form:\n{xml}"
        );
        assert!(
            !xml.contains("tree,form"),
            "菜单 XML 不能用 tree,form:\n{xml}"
        );
    }
}
