//! Generator 抽象与具体 generator：每个文件/视图/目录的产出是一个独立的 Generator。

use std::path::PathBuf;
use std::result::Result as StdResult;

use dtcloud_code_core::dtcloud;
use dtcloud_code_core::error::CoreError;

use super::frontend::{generate_dart_api_files, generate_vue_files};
use super::helpers::{to_pascal_case, write_file};
use super::templates::{
    generate_access_csv, generate_controller_py, generate_manifest, generate_menus_xml,
    generate_model_py, generate_test_py, generate_views_xml,
};
use super::types::ModelDef;

/// Shared context for a single scaffold run, threaded through every
/// generator. Owned data (`depends`, `models`) is taken from the parsed
/// `Args` once; downstream generators borrow from it.
pub(super) struct ModuleGenCtx {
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
pub(super) trait Generator: Send + Sync {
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
        write_file(
            &ctx.out_dir,
            "__manifest__.py",
            &manifest,
            &mut ctx.created_files,
        )
        .await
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
        write_file(
            &ctx.out_dir.join("views"),
            "menus.xml",
            &menus,
            &mut ctx.created_files,
        )
        .await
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
        if let Some(dart_files) = generate_dart_api_files(&ctx.module, &ctx.summary, &ctx.models) {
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
pub(super) fn generators() -> Vec<Box<dyn Generator>> {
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
