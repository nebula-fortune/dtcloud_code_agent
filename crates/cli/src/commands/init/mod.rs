//! `dtcode init`: analyze the project and generate `AGENTS.md` with
//! conventions (language / build / test / lint / style / workspace
//! structure / entry points / protected files).
//!
//! Special mode: `dtcode init dtcloud` initializes a DTCloud project with
//! framework download, Python environment setup, and module skeleton.
//!
//! Writes the ecosystem-standard `AGENTS.md` filename so it is picked up by
//! other agentic tools (Codex / Cursor / Cline / ZCode / OpenCode) and by
//! our own `project_instructions.rs` workspace layer (which prefers
//! `AGENTS.md` over the legacy `.dtcloud-code.md`). If only the legacy
//! `.dtcloud-code.md` exists we still write `AGENTS.md` and print a hint to
//! remove the legacy file; we never delete user files.
//!
//! All detection logic is split into pure functions (taking `&[String]` /
//! `&str`) so they are unit-testable without touching disk; the only I/O
//! lives in `init`, `analyze_project`, `list_files` and
//! `read_root_text`.

mod analyze;

use analyze::analyze_project;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

/// The new standard instructions filename (ecosystem-wide).
const TARGET: &str = "AGENTS.md";
/// The legacy dtcloud-code filename, kept only for migration messaging.
const LEGACY: &str = ".dtcloud-code.md";

/// Run the init subcommand.
///
/// When `mode` is `Some("dtcloud")`, runs the DTCloud project initialization
/// wizard (clone framework, set up Python env, generate AGENTS.md).
/// Otherwise, analyzes the current project and generates AGENTS.md.
///
/// `force` overwrites an existing `AGENTS.md`; without it, a pre-existing
/// `AGENTS.md` is left untouched and a hint to run `dtcode update` is printed.
pub fn init(mode: Option<&str>, force: bool) -> anyhow::Result<()> {
    match mode {
        Some("dtcloud") | Some("odoo") => init_dtcloud(force),
        Some(other) => {
            anyhow::bail!("init 不支持的模式: {other}。支持: dtcloud");
        }
        None => {
            // Original behavior: analyze project and generate AGENTS.md.
            let cwd = std::env::current_dir()?;
            let target: PathBuf = cwd.join(TARGET);
            if target.exists() && !force {
                eprintln!(
                    "{TARGET} 已存在，跳过（加 --force 覆盖，或用 `dtcode update` 单独更新）。"
                );
                return Ok(());
            }

            let instructions = analyze_project(&cwd);
            std::fs::write(&target, &instructions)?;
            eprintln!("✅ Generated {TARGET} ({} bytes)", instructions.len());

            // Migration hint: if the legacy file also exists, advise the user to
            // remove it.
            let legacy_path = cwd.join(LEGACY);
            if legacy_path.exists() && legacy_path != target {
                eprintln!(
                    "ℹ️  发现 legacy {LEGACY}。{TARGET} 已被加载器优先采用，建议删除 {LEGACY} 避免重复维护。"
                );
            }
            Ok(())
        }
    }
}

/// Initialize a DTCloud project: ensure framework is available, clone
/// company-ai-rules, generate AGENTS.md with DTCloud conventions, and
/// optionally create a module skeleton.
///
/// When `force` is true, an existing `AGENTS.md` is overwritten; otherwise
/// it is left untouched (the rest of the init flow still runs).
fn init_dtcloud(force: bool) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;

    eprintln!("\x1b[1m╔══════════════════════════════════════╗\x1b[0m");
    eprintln!("\x1b[1m║   DTCloud 项目初始化                   ║\x1b[0m");
    eprintln!("\x1b[1m╚══════════════════════════════════════╝\x1b[0m\n");

    eprintln!("🔧 [1/3] 准备 DTCloud 框架环境...");
    eprintln!("   将自动完成以下操作：");
    eprintln!("   • 检测/克隆 DTCloud 框架（https://gitee.com/dtcloud360/dtcloud.git）");
    eprintln!("   • 检测/克隆企业级 AI 开发规范");
    eprintln!("   • 设置 Python 虚拟环境并安装依赖");
    // 内含 git clone / 系统包安装（可能 30s+），放 spawn_blocking 避免阻塞 executor。
    // 本函数由同步 `init` 调用（无 executor），保持同步执行即可。
    let dtcloud_ready = dtcloud_code_core::dtcloud::ensure_dtcloud_environment()
        .map_err(|e| anyhow::anyhow!("DTCloud 环境准备失败: {e}"))?;

    if !dtcloud_ready {
        eprintln!("⚠ 用户选择跳过 DTCloud 环境设置。");
        return Ok(());
    }

    eprintln!("\n📝 [2/3] 生成项目约定文件...");
    let agents_path = cwd.join(TARGET);
    let agents_content = if agents_path.exists() {
        if !force {
            eprintln!(
                "   {TARGET} 已存在，跳过（用 `dtcode update` 单独更新，或加 --force 覆盖）。"
            );
            None
        } else {
            eprintln!("   {TARGET} 已存在，使用 --force 覆盖。");
            Some(dtcloud_code_core::dtcloud::generate_dtcloud_agents_md())
        }
    } else {
        eprintln!("   将生成 AGENTS.md（含 DTCloud 技术栈、命令、代码规范）");
        Some(dtcloud_code_core::dtcloud::generate_dtcloud_agents_md())
    };

    if let Some(content) = agents_content {
        std::fs::write(&agents_path, &content)
            .map_err(|e| anyhow::anyhow!("写入 {TARGET} 失败: {e}"))?;
        eprintln!("   ✅ 已生成: {}", agents_path.display());
    }

    eprintln!("\n🏗️  [3/3] 是否创建 DTCloud 模块骨架？");
    eprint!("   模块名（回车跳过）: ");
    io::stderr()
        .flush()
        .map_err(|e| anyhow::anyhow!("flush 失败: {e}"))?;
    let mut module_name = String::new();
    io::stdin()
        .lock()
        .read_line(&mut module_name)
        .map_err(|e| anyhow::anyhow!("读输入失败: {e}"))?;
    let module_name = module_name.trim();

    if !module_name.is_empty() {
        create_module_skeleton(&cwd, module_name)?;
    }

    let dtcloud_path = dtcloud_code_core::dtcloud::dtcloud_base_path();
    eprintln!("\n\x1b[1m✅ DTCloud 项目初始化完成！\x1b[0m\n");
    eprintln!("   DTCloud 框架: {}", dtcloud_path.display());
    eprintln!("   项目约定:   {}", agents_path.display());
    eprintln!();
    eprintln!("   下一步: dtcode");

    // DTCloud 缺失时提示 `dtcode update` 是首选的版本管理入口。
    if !dtcloud_code_core::dtcloud::detect_dtcloud() {
        eprintln!("💡 DTCloud 未安装。建议运行: dtcode update dtcloud  （或 dtcode init dtcloud 重新触发克隆）");
    }

    Ok(())
}

/// Create a DTCloud module skeleton with all required directories and files.
fn create_module_skeleton(project_dir: &Path, module_name: &str) -> anyhow::Result<()> {
    // AI 生成的模块放到 addons_ai/ 目录，与官方 addons/ 区分。
    let addons_dir = project_dir.join("addons_ai").join(module_name);
    let dirs = [
        "models",
        "views",
        "security",
        "data",
        "wizards",
        "report",
        "static/description",
        "static/src/css",
        "static/src/js",
        "static/src/scss",
        "i18n",
        "tests",
    ];

    for dir in &dirs {
        std::fs::create_dir_all(addons_dir.join(dir))
            .map_err(|e| anyhow::anyhow!("创建目录失败: {e}"))?;
    }

    // __manifest__.py
    let manifest = format!(
        r#"# -*- coding: utf-8 -*-
{{
    'name': "{module_name}",
    'version': "1.0.0",
    'category': "Uncategorized",
    'summary': "模块简短描述",
    'description': "模块详细描述",
    'author': "DTCloud",
    'website': "https://www.dtcloud360.com",
    'depends': ['base'],
    'data': [
        'security/ir.model.access.csv',
        'views/menu.xml',
        'views/{module_name}_view.xml',
    ],
    'demo': [],
    'installable': True,
    'application': False,
    'auto_install': False,
    'license': 'LGPL-3',
}}
"#
    );
    std::fs::write(addons_dir.join("__manifest__.py"), &manifest)
        .map_err(|e| anyhow::anyhow!("写入 __manifest__.py 失败: {e}"))?;

    // __init__.py
    std::fs::write(
        addons_dir.join("__init__.py"),
        "# -*- coding: utf-8 -*-\n\nfrom . import models\n",
    )
    .map_err(|e| anyhow::anyhow!("写入 __init__.py 失败: {e}"))?;

    // models/__init__.py
    let models_init = format!("# -*- coding: utf-8 -*-\n\nfrom . import {module_name}\n");
    std::fs::write(addons_dir.join("models").join("__init__.py"), &models_init)
        .map_err(|e| anyhow::anyhow!("写入 models/__init__.py 失败: {e}"))?;

    // models/{module_name}.py
    let dot_name = module_name.replace('_', ".");
    let model_file = format!(
        r#"# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class {module_name}(models.Model):
    _name = '{dot_name}'
    _description = '{module_name}'

    name = fields.Char(string='Name', required=True)
"#,
    );
    std::fs::write(
        addons_dir.join("models").join(format!("{module_name}.py")),
        &model_file,
    )
    .map_err(|e| anyhow::anyhow!("写入 models/{module_name}.py 失败: {e}"))?;

    // views/menu.xml
    let menu_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <menuitem id="menu_{module_name}_root" name="{module_name}" sequence="10"/>
    <menuitem id="menu_{module_name}_base" name="{module_name}" parent="menu_{module_name}_root" sequence="10"/>
    <record id="action_{module_name}_list" model="ir.actions.act_window">
        <field name="name">{module_name}</field>
        <field name="res_model">{dot_name}</field>
        <field name="view_mode">list,form</field>
    </record>
    <menuitem id="menu_{module_name}_action" name="{module_name}" parent="menu_{module_name}_base" action="action_{module_name}_list" sequence="10"/>
</dtcloud>
"#,
    );
    std::fs::write(addons_dir.join("views").join("menu.xml"), &menu_xml)
        .map_err(|e| anyhow::anyhow!("写入 views/menu.xml 失败: {e}"))?;

    // views/{module_name}_view.xml
    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<dtcloud>
    <record id="view_{module_name}_list" model="ir.ui.view">
        <field name="name">{module_name}.list</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml"><list><field name="name"/></list></field>
    </record>
    <record id="view_{module_name}_form" model="ir.ui.view">
        <field name="name">{module_name}.form</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml"><form><sheet><group><field name="name"/></group></sheet></form></field>
    </record>
    <record id="view_{module_name}_search" model="ir.ui.view">
        <field name="name">{module_name}.search</field>
        <field name="model">{dot_name}</field>
        <field name="arch" type="xml"><search><field name="name"/></search></field>
    </record>
</dtcloud>
"#,
    );
    std::fs::write(
        addons_dir
            .join("views")
            .join(format!("{module_name}_view.xml")),
        &view_xml,
    )
    .map_err(|e| anyhow::anyhow!("写入 views/{module_name}_view.xml 失败: {e}"))?;

    // security/ir.model.access.csv
    let csv = format!(
        "id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink\n\
         access_{module_name}_user,{module_name}.user,model_{dot_name},base.group_user,1,1,1,1\n\
         access_{module_name}_manager,{module_name}.manager,model_{dot_name},base.group_system,1,1,1,1\n",
    );
    std::fs::write(
        addons_dir.join("security").join("ir.model.access.csv"),
        &csv,
    )
    .map_err(|e| anyhow::anyhow!("写入 security/ir.model.access.csv 失败: {e}"))?;

    // tests/__init__.py
    std::fs::write(
        addons_dir.join("tests").join("__init__.py"),
        "# -*- coding: utf-8 -*-\n",
    )
    .map_err(|e| anyhow::anyhow!("写入 tests/__init__.py 失败: {e}"))?;

    // static/description/index.html
    let index_html = format!(
        r#"<section class="oe_container">
    <div class="oe_row oe_spaced">
        <h2 class="oe_slogan">{module_name}</h2>
        <div class="oe_span12"><p class="oe_mt32">模块描述</p></div>
    </div>
</section>
"#
    );
    std::fs::write(
        addons_dir.join("static/description/index.html"),
        &index_html,
    )
    .map_err(|e| anyhow::anyhow!("写入 static/description/index.html 失败: {e}"))?;

    eprintln!("   ✅ 模块骨架已创建: {}", addons_dir.display());
    eprintln!("      - __manifest__.py");
    eprintln!("      - models/{module_name}.py");
    eprintln!("      - views/menu.xml, {module_name}_view.xml");
    eprintln!("      - security/ir.model.access.csv");
    eprintln!("      - tests/");
    Ok(())
}
