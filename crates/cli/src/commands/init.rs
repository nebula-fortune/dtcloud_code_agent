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
    'name': "{}",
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
        'views/{0}_view.xml',
    ],
    'demo': [],
    'installable': True,
    'application': False,
    'auto_install': False,
    'license': 'LGPL-3',
}}
"#,
        module_name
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
    let models_init = format!(
        "# -*- coding: utf-8 -*-\n\nfrom . import {0}\n",
        module_name
    );
    std::fs::write(addons_dir.join("models").join("__init__.py"), &models_init)
        .map_err(|e| anyhow::anyhow!("写入 models/__init__.py 失败: {e}"))?;

    // models/{module_name}.py
    let dot_name = module_name.replace('_', ".");
    let model_file = format!(
        r#"# -*- coding: utf-8 -*-

from dtcloud import models, fields, api


class {ClassName}(models.Model):
    _name = '{dot_name}'
    _description = '{ModuleTitle}'

    name = fields.Char(string='Name', required=True)
"#,
        ClassName = module_name,
        dot_name = dot_name,
        ModuleTitle = module_name,
    );
    std::fs::write(
        addons_dir.join("models").join(format!("{module_name}.py")),
        &model_file,
    )
    .map_err(|e| anyhow::anyhow!("写入 models/{module_name}.py 失败: {e}"))?;

    // views/menu.xml
    let menu_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <menuitem id="menu_{mod}_root" name="{mod}" sequence="10"/>
    <menuitem id="menu_{mod}_base" name="{mod}" parent="menu_{mod}_root" sequence="10"/>
    <action id="action_{mod}_list" name="{mod}" model="{dot}" res_model="{dot}" view_mode="tree,form"/>
    <menuitem id="menu_{mod}_action" name="{mod}" parent="menu_{mod}_base" action="action_{mod}_list" sequence="10"/>
</odoo>
"#,
        mod = module_name,
        dot = dot_name,
    );
    std::fs::write(addons_dir.join("views").join("menu.xml"), &menu_xml)
        .map_err(|e| anyhow::anyhow!("写入 views/menu.xml 失败: {e}"))?;

    // views/{module_name}_view.xml
    let view_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<odoo>
    <record id="view_{mod}_tree" model="ir.ui.view">
        <field name="name">{mod}.tree</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><tree><field name="name"/></tree></field>
    </record>
    <record id="view_{mod}_form" model="ir.ui.view">
        <field name="name">{mod}.form</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><form><sheet><group><field name="name"/></group></sheet></form></field>
    </record>
    <record id="view_{mod}_search" model="ir.ui.view">
        <field name="name">{mod}.search</field>
        <field name="model">{dot}</field>
        <field name="arch" type="xml"><search><field name="name"/></search></field>
    </record>
</odoo>
"#,
        mod = module_name,
        dot = dot_name,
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
         access_{mod}_user,{mod}.user,model_{dot},base.group_user,1,1,1,1\n\
         access_{mod}_manager,{mod}.manager,model_{dot},base.group_system,1,1,1,1\n",
        mod = module_name,
        dot = dot_name,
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
        <h2 class="oe_slogan">{mod}</h2>
        <div class="oe_span12"><p class="oe_mt32">模块描述</p></div>
    </div>
</section>
"#,
        mod = module_name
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

/// Analyze the project and assemble the instruction file body.
///
/// Disk I/O is confined to [`list_files`] / [`read_root_text`] /
/// [`detect_entry_points`]; everything else delegates to pure functions.
fn analyze_project(root: &Path) -> String {
    let files = list_files(root);
    let lang = detect_language(&files);
    let build = detect_build_cmd(lang, &files);
    let test_cmd = detect_test_cmd(lang, &files);
    let lint_cmd = detect_lint_cmd(lang, &files);
    let style = style_guide(lang);
    let protected = protected_files(&files, lang);

    let mut sections: Vec<String> = Vec::new();

    sections.push(
        "# Project Conventions\n\n\
         This file was auto-generated by `dtcode init`.\n\
         Edit it to match your project's specific conventions.\n"
            .to_string(),
    );

    sections.push(format!("## Tech Stack\n\n- **Language**: {lang}"));

    // Workspace structure: surface workspace members (so the agent knows the
    // crate/package layout) and entry points (so it knows where main lives).
    let mut structure_lines: Vec<String> = Vec::new();
    if lang.contains("Rust") {
        if let Some(toml) = read_root_text(root, "Cargo.toml") {
            let members = detect_workspace_members(&toml);
            if !members.is_empty() {
                structure_lines.push("Workspace members (from `[workspace] members`):".to_string());
                for m in &members {
                    structure_lines.push(format!("- `{m}`"));
                }
            }
        }
    } else if lang.contains("TypeScript") || lang.contains("JavaScript") {
        if let Some(pkg) = read_root_text(root, "package.json") {
            let ws = detect_node_workspaces(&pkg);
            if !ws.is_empty() {
                structure_lines.push("Node workspaces (from `package.json`):".to_string());
                for m in &ws {
                    structure_lines.push(format!("- `{m}`"));
                }
            }
        }
    }
    let entries = detect_entry_points(root, lang);
    if !entries.is_empty() {
        structure_lines.push("Entry points:".to_string());
        for e in &entries {
            structure_lines.push(format!("- `{e}`"));
        }
    }
    if !structure_lines.is_empty() {
        sections.push(format!(
            "## Workspace Structure\n\n{}",
            structure_lines.join("\n")
        ));
    }

    // Commands block.
    let mut cmd_block = format!("## Commands\n\n```\n## Build\n{build}");
    if let Some(c) = test_cmd {
        cmd_block.push_str(&format!("\n\n## Test\n{c}"));
    }
    if let Some(c) = lint_cmd {
        cmd_block.push_str(&format!("\n\n## Lint / Check\n{c}"));
    }
    cmd_block.push_str("\n```");
    sections.push(cmd_block);

    sections.push(format!("## Code Style\n\n{style}"));

    if !protected.is_empty() {
        let list = protected
            .iter()
            .map(|p| format!("- `{p}`"))
            .collect::<Vec<_>>()
            .join("\n");
        sections.push(format!(
            "## Protected Files\n\nAvoid modifying these files without explicit user approval:\n\n{list}"
        ));
    }

    sections.join("\n\n")
}

// ---- pure detection functions -------------------------------------------

fn has(files: &[String], name: &str) -> bool {
    files.iter().any(|f| f == name)
}

/// Detect the primary language / build system from root-level files.
fn detect_language(files: &[String]) -> &'static str {
    if has(files, "Cargo.toml") {
        "Rust (Cargo workspace)"
    } else if has(files, "package.json") {
        if files
            .iter()
            .any(|f| f.ends_with(".ts") || f.ends_with(".tsx"))
            || has(files, "tsconfig.json")
        {
            "TypeScript (Node.js)"
        } else {
            "JavaScript (Node.js)"
        }
    } else if has(files, "pyproject.toml") || has(files, "setup.py") {
        "Python"
    } else if has(files, "go.mod") {
        "Go"
    } else if has(files, "pom.xml") || has(files, "build.gradle") {
        "Java / JVM"
    } else if has(files, "CMakeLists.txt") {
        "C / C++ (CMake)"
    } else {
        "Unknown (generic)"
    }
}

fn detect_build_cmd(lang: &str, files: &[String]) -> &'static str {
    if lang.contains("Rust") {
        "cargo build --workspace"
    } else if lang.contains("TypeScript") {
        if has(files, "tsconfig.json") {
            "npx tsc --noEmit"
        } else {
            "npm run build"
        }
    } else if lang.contains("JavaScript") {
        "npm run build"
    } else if lang.contains("Python") {
        "pip install -e .  # or: python -m build"
    } else if lang.contains("Go") {
        "go build ./..."
    } else if lang.contains("Java") {
        "mvn package  # or: gradle build"
    } else if lang.contains("CMake") {
        "cmake --build build"
    } else {
        "# No build command detected"
    }
}

fn detect_test_cmd(lang: &str, files: &[String]) -> Option<&'static str> {
    if lang.contains("Rust") {
        Some("cargo test --workspace")
    } else if lang.contains("TypeScript") || lang.contains("JavaScript") {
        if has(files, "vitest.config.ts") || has(files, "vitest.config.js") {
            Some("npx vitest run")
        } else if has(files, "jest.config.ts") || has(files, "jest.config.js") {
            Some("npx jest")
        } else if has(files, ".mocharc.yml") || has(files, ".mocharc.js") {
            Some("npx mocha")
        } else {
            None
        }
    } else if lang.contains("Python") {
        Some("pytest  # or: python -m pytest")
    } else if lang.contains("Go") {
        Some("go test ./...")
    } else {
        None
    }
}

fn detect_lint_cmd(lang: &str, files: &[String]) -> Option<&'static str> {
    if lang.contains("Rust") {
        Some("cargo clippy --workspace --all-targets")
    } else if lang.contains("TypeScript") || lang.contains("JavaScript") {
        if [
            "eslintrc.js",
            "eslintrc.json",
            "eslintrc.cjs",
            "eslintrc.mjs",
        ]
        .iter()
        .any(|n| files.iter().any(|f| f == n || f == &format!(".{n}")))
        {
            Some("npx eslint .")
        } else {
            None
        }
    } else if lang.contains("Python") {
        if has(files, "ruff.toml") || has(files, ".ruff.toml") {
            Some("ruff check .")
        } else {
            Some("python -m flake8  # or: ruff check .")
        }
    } else if lang.contains("Go") {
        Some("gofmt -l . && go vet ./...")
    } else {
        None
    }
}

fn style_guide(lang: &str) -> &'static str {
    if lang.contains("Rust") {
        "- Follow Rust 2021 edition idioms\n\
         - Use `thiserror` for library errors, `anyhow` for application errors\n\
         - Run `cargo fmt` before committing\n\
         - Prefer `map_err` + `?` over `.unwrap()` / `.expect()`\n\
         - Document all public items with doc comments (///)"
    } else if lang.contains("TypeScript") {
        "- Use strict TypeScript with `strict: true` in tsconfig\n\
         - Prefer `const` over `let`, avoid `var`\n\
         - Use async/await over raw promises\n\
         - Document public APIs with JSDoc\n\
         - Run `npx eslint .` for linting"
    } else if lang.contains("JavaScript") {
        "- Use ESM (`import`/`export`) over CommonJS where possible\n\
         - Prefer `const` over `let`, avoid `var`\n\
         - Use async/await over raw promises\n\
         - Run `npx eslint .` for linting"
    } else if lang.contains("Python") {
        "- Follow PEP 8; format with `black` or `ruff format`\n\
         - Type hints on all public functions\n\
         - Prefer `pathlib` over `os.path`\n\
         - One virtual environment per project (`.venv`)"
    } else if lang.contains("Go") {
        "- Run `gofmt -s -w .` before committing\n\
         - `go vet ./...` clean\n\
         - Check every error value; never discard\n\
         - Follow Effective Go idioms"
    } else {
        "- Follow the project's established patterns\n\
         - Keep functions small and focused\n\
         - Write tests for new functionality\n\
         - Update documentation with changes"
    }
}

/// Protected lockfile / manifest files that actually exist at the root.
fn protected_files(files: &[String], lang: &str) -> Vec<&'static str> {
    let candidates: &[&str] = if lang.contains("Rust") {
        &[
            "Cargo.lock",
            "Cargo.toml",
            "rust-toolchain",
            "rust-toolchain.toml",
        ]
    } else if lang.contains("TypeScript") || lang.contains("JavaScript") {
        &[
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "package.json",
        ]
    } else if lang.contains("Python") {
        &["poetry.lock", "Pipfile.lock", "uv.lock"]
    } else if lang.contains("Go") {
        &["go.sum", "go.mod"]
    } else {
        &[]
    };
    candidates
        .iter()
        .copied()
        .filter(|c| has(files, c))
        .collect()
}

// ---- Cargo / Node workspace member parsing (regex-free) -----------------

/// Parse `members = [...]` from the `[workspace]` section of a Cargo.toml.
///
/// Handles both single-line (`members = ["a", "b"]`) and multi-line forms.
/// Only the `[workspace]` table is inspected — `[workspace.dependencies]`,
/// `[dependencies]`, etc. are skipped so version strings don't leak in.
/// Globs (`crates/*`) are kept verbatim (they describe the layout).
fn detect_workspace_members(cargo_toml: &str) -> Vec<String> {
    let mut members = Vec::new();
    let mut in_workspace = false;
    let mut collecting = false;
    for line in cargo_toml.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace = trimmed == "[workspace]";
            collecting = false;
            continue;
        }
        if !in_workspace {
            continue;
        }
        if collecting {
            collect_quoted(trimmed, &mut members);
            if trimmed.contains(']') {
                collecting = false;
            }
        } else if let Some(eq_rest) = trimmed
            .strip_prefix("members")
            .map(str::trim_start)
            .and_then(|s| s.strip_prefix('='))
        {
            let eq_rest = eq_rest.trim();
            collect_quoted(eq_rest, &mut members);
            if !eq_rest.contains(']') {
                collecting = true;
            }
        }
    }
    members
}

/// Parse the `workspaces` array from a package.json blob.
///
/// Tolerant substring scan (no JSON parser dependency): finds the first
/// `"workspaces"` key, then the next `[ ... ]` and extracts its quoted
/// entries. Returns empty if absent or malformed.
fn detect_node_workspaces(package_json: &str) -> Vec<String> {
    let Some(idx) = package_json.find("\"workspaces\"") else {
        return Vec::new();
    };
    let rest = &package_json[idx..];
    let Some(arr_start) = rest.find('[') else {
        return Vec::new();
    };
    let Some(rel_end) = rest[arr_start..].find(']') else {
        return Vec::new();
    };
    let arr = &rest[arr_start + 1..arr_start + rel_end];
    let mut out = Vec::new();
    collect_quoted(arr, &mut out);
    out
}

/// Push every double-quoted string in `s` onto `out`, in order.
fn collect_quoted(s: &str, out: &mut Vec<String>) {
    let mut in_str = false;
    let mut buf = String::new();
    for c in s.chars() {
        if in_str {
            if c == '"' {
                in_str = false;
                if !buf.is_empty() {
                    out.push(std::mem::take(&mut buf));
                }
            } else {
                buf.push(c);
            }
        } else if c == '"' {
            in_str = true;
        }
    }
}

/// Entry points that exist on disk for the detected language.
///
/// Targeted existence checks (not a recursive walk) — cheap and enough for
/// the agent to know "main lives here".
fn detect_entry_points(root: &Path, lang: &str) -> Vec<String> {
    let candidates: &[&str] = if lang.contains("Rust") {
        &["src/main.rs", "src/lib.rs", "main.rs", "lib.rs"]
    } else if lang.contains("TypeScript") || lang.contains("JavaScript") {
        &[
            "src/index.ts",
            "src/index.tsx",
            "src/index.js",
            "src/index.jsx",
            "index.js",
            "index.ts",
        ]
    } else if lang.contains("Python") {
        &["main.py", "__main__.py", "app.py", "src/main.py"]
    } else if lang.contains("Go") {
        &["main.go", "cmd/main.go"]
    } else {
        &[]
    };
    candidates
        .iter()
        .filter(|c| root.join(c).exists())
        .map(|c| (*c).to_string())
        .collect()
}

// ---- disk I/O helpers ----------------------------------------------------

/// Read a root-level file's full text, if present.
fn read_root_text(root: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(root.join(name)).ok()
}

/// List root-level entries (non-dotfiles) plus a curated set of common
/// config / lockfile names that `list_files` would otherwise skip because
/// they start with a dot. Not recursive — deeper structure is summarised
/// via [`detect_workspace_members`] / [`detect_entry_points`] instead.
fn list_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !name.starts_with('.') {
                files.push(name);
            }
        }
    }
    // Common root-level config / lockfile names (including dotfiles) that the
    // read_dir loop above skips. Checked for existence and de-duped.
    for name in &[
        "Cargo.toml",
        "Cargo.lock",
        "package.json",
        "package-lock.json",
        "tsconfig.json",
        "pyproject.toml",
        "setup.py",
        "go.mod",
        "go.sum",
        "pom.xml",
        "build.gradle",
        "CMakeLists.txt",
        "rust-toolchain.toml",
        "rust-toolchain",
        "vitest.config.ts",
        "vitest.config.js",
        "jest.config.ts",
        "jest.config.js",
        "eslintrc.js",
        "eslintrc.json",
        "eslintrc.cjs",
        "eslintrc.mjs",
        ".eslintrc.js",
        ".eslintrc.json",
        ".eslintrc.cjs",
        ".eslintrc.mjs",
        ".mocharc.yml",
        ".mocharc.js",
        "ruff.toml",
        ".ruff.toml",
        "poetry.lock",
        "Pipfile.lock",
        "uv.lock",
        "pnpm-lock.yaml",
        "yarn.lock",
    ] {
        if root.join(name).exists() && !files.iter().any(|f| f == name) {
            files.push((*name).to_string());
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    // ---- detect_language ----

    #[test]
    fn language_rust() {
        assert_eq!(
            detect_language(&v(&["Cargo.toml", "src"])),
            "Rust (Cargo workspace)"
        );
    }

    #[test]
    fn language_typescript() {
        assert_eq!(
            detect_language(&v(&["package.json", "app.ts"])),
            "TypeScript (Node.js)"
        );
    }

    #[test]
    fn language_javascript() {
        assert_eq!(
            detect_language(&v(&["package.json", "app.js"])),
            "JavaScript (Node.js)"
        );
    }

    #[test]
    fn language_python_pyproject() {
        assert_eq!(detect_language(&v(&["pyproject.toml"])), "Python");
    }

    #[test]
    fn language_go() {
        assert_eq!(detect_language(&v(&["go.mod"])), "Go");
    }

    #[test]
    fn language_unknown() {
        assert_eq!(detect_language(&v(&["README.md"])), "Unknown (generic)");
    }

    // ---- command detection ----

    #[test]
    fn build_cmd_rust() {
        assert_eq!(
            detect_build_cmd("Rust (Cargo workspace)", &v(&["Cargo.toml"])),
            "cargo build --workspace"
        );
    }

    #[test]
    fn build_cmd_typescript_with_tsconfig() {
        assert_eq!(
            detect_build_cmd("TypeScript (Node.js)", &v(&["tsconfig.json"])),
            "npx tsc --noEmit"
        );
    }

    #[test]
    fn build_cmd_typescript_without_tsconfig() {
        assert_eq!(
            detect_build_cmd("TypeScript (Node.js)", &[]),
            "npm run build"
        );
    }

    #[test]
    fn test_cmd_rust() {
        assert_eq!(
            detect_test_cmd("Rust (Cargo workspace)", &[]),
            Some("cargo test --workspace")
        );
    }

    #[test]
    fn test_cmd_node_vitest_preferred() {
        assert_eq!(
            detect_test_cmd(
                "TypeScript (Node.js)",
                &v(&["vitest.config.ts", "jest.config.js"])
            ),
            Some("npx vitest run")
        );
    }

    #[test]
    fn test_cmd_none_for_unknown_lang() {
        assert!(detect_test_cmd("Unknown (generic)", &[]).is_none());
    }

    #[test]
    fn lint_cmd_rust() {
        assert_eq!(
            detect_lint_cmd("Rust (Cargo workspace)", &[]),
            Some("cargo clippy --workspace --all-targets")
        );
    }

    #[test]
    fn lint_cmd_node_eslintrc_json() {
        assert_eq!(
            detect_lint_cmd("TypeScript (Node.js)", &v(&[".eslintrc.json"])),
            Some("npx eslint .")
        );
    }

    #[test]
    fn lint_cmd_node_none_without_eslint() {
        assert!(detect_lint_cmd("TypeScript (Node.js)", &[]).is_none());
    }

    // ---- style_guide / protected_files ----

    #[test]
    fn style_guide_python_mentions_pep8() {
        assert!(style_guide("Python").contains("PEP 8"));
    }

    #[test]
    fn style_guide_unknown_is_generic() {
        assert!(style_guide("Unknown (generic)").contains("established patterns"));
    }

    #[test]
    fn protected_files_rust_filtered_by_existence() {
        let files = v(&["Cargo.toml", "Cargo.lock", "README.md"]);
        let got = protected_files(&files, "Rust (Cargo workspace)");
        assert_eq!(got, vec!["Cargo.lock", "Cargo.toml"]);
    }

    #[test]
    fn protected_files_node_includes_lockfile_when_present() {
        let files = v(&["package.json", "package-lock.json"]);
        let got = protected_files(&files, "JavaScript (Node.js)");
        assert!(got.contains(&"package-lock.json"));
        assert!(got.contains(&"package.json"));
    }

    #[test]
    fn protected_files_empty_when_nothing_matches() {
        assert!(protected_files(&v(&["README.md"]), "Go").is_empty());
    }

    // ---- Cargo workspace member parsing ----

    #[test]
    fn cargo_members_single_line() {
        let toml = "[workspace]\nmembers = [\"crates/cli\", \"crates/core\"]\nresolver = \"2\"";
        assert_eq!(
            detect_workspace_members(toml),
            v(&["crates/cli", "crates/core"])
        );
    }

    #[test]
    fn cargo_members_multiline() {
        let toml = "[workspace]\nmembers = [\n  \"crates/cli\",\n  \"crates/core\",\n]\n";
        assert_eq!(
            detect_workspace_members(toml),
            v(&["crates/cli", "crates/core"])
        );
    }

    #[test]
    fn cargo_members_glob_kept() {
        let toml = "[workspace]\nmembers = [\"crates/*\"]";
        assert_eq!(detect_workspace_members(toml), v(&["crates/*"]));
    }

    #[test]
    fn cargo_members_ignores_dependencies_section() {
        // [dependencies] has quoted version strings that must NOT leak in.
        let toml = "[workspace]\nmembers = [\"crates/cli\"]\n\n[dependencies]\nserde = \"1.0\"\n";
        assert_eq!(detect_workspace_members(toml), v(&["crates/cli"]));
    }

    #[test]
    fn cargo_members_ignores_workspace_subtable() {
        // [workspace.dependencies] is a different table — members there is
        // not a real key, but ensure we don't accidentally collect it.
        let toml =
            "[workspace]\nmembers = [\"crates/cli\"]\n\n[workspace.dependencies]\nfoo = \"1.0\"";
        assert_eq!(detect_workspace_members(toml), v(&["crates/cli"]));
    }

    #[test]
    fn cargo_members_no_workspace_section() {
        let toml = "[package]\nname = \"foo\"\nversion = \"0.1.0\"";
        assert!(detect_workspace_members(toml).is_empty());
    }

    // ---- Node workspace parsing ----

    #[test]
    fn node_workspaces_parsed() {
        let pkg = r#"{"name":"x","workspaces":["packages/a","packages/b"]}"#;
        assert_eq!(
            detect_node_workspaces(pkg),
            v(&["packages/a", "packages/b"])
        );
    }

    #[test]
    fn node_workspaces_absent() {
        let pkg = r#"{"name":"x"}"#;
        assert!(detect_node_workspaces(pkg).is_empty());
    }

    #[test]
    fn node_workspaces_malformed_no_close() {
        let pkg = r#"{"workspaces":["a","b"#;
        assert!(detect_node_workspaces(pkg).is_empty());
    }

    // ---- collect_quoted helper ----

    #[test]
    fn collect_quoted_basic() {
        let mut out = Vec::new();
        collect_quoted(r#"["a", "b", "c"]"#, &mut out);
        assert_eq!(out, v(&["a", "b", "c"]));
    }

    #[test]
    fn collect_quoted_empty_string_skipped() {
        let mut out = Vec::new();
        collect_quoted("[\"\", \"x\"]", &mut out);
        assert_eq!(out, v(&["x"]));
    }

    // ---- detect_entry_points (disk) ----

    fn unique_tmp_dir(label: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-init-{}-{}-{}",
            label,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn entry_points_rust_finds_src_main() {
        let tmp = unique_tmp_dir("ep-rust");
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/main.rs"), "fn main(){}").unwrap();
        let got = detect_entry_points(&tmp, "Rust (Cargo workspace)");
        assert!(got.contains(&"src/main.rs".to_string()), "got {got:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn entry_points_empty_when_none_exist() {
        let tmp = unique_tmp_dir("ep-empty");
        assert!(detect_entry_points(&tmp, "Rust (Cargo workspace)").is_empty());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn entry_points_node_finds_index_ts() {
        let tmp = unique_tmp_dir("ep-node");
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/index.ts"), "export {};").unwrap();
        let got = detect_entry_points(&tmp, "TypeScript (Node.js)");
        assert!(got.contains(&"src/index.ts".to_string()), "got {got:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    // ---- analyze_project end-to-end (disk) ----

    #[test]
    fn analyze_project_rust_workspace_real_disk() {
        let tmp = unique_tmp_dir("ap-rust");
        std::fs::write(
            tmp.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/cli\", \"crates/core\"]\nresolver = \"2\"\n",
        )
        .unwrap();
        std::fs::write(tmp.join("Cargo.lock"), "# lock").unwrap();
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        std::fs::write(tmp.join("src/main.rs"), "fn main(){}").unwrap();

        let out = analyze_project(&tmp);

        // Header.
        assert!(out.contains("# Project Conventions"), "missing header");
        // Language.
        assert!(out.contains("Rust (Cargo workspace)"), "missing language");
        // Workspace members surfaced.
        assert!(
            out.contains("crates/cli") && out.contains("crates/core"),
            "missing members"
        );
        // Entry point surfaced.
        assert!(out.contains("src/main.rs"), "missing entry point");
        // Build/test/lint commands present.
        assert!(out.contains("cargo build --workspace"));
        assert!(out.contains("cargo test --workspace"));
        assert!(out.contains("cargo clippy --workspace --all-targets"));
        // Protected files section with both lock + manifest.
        assert!(out.contains("## Protected Files"));
        assert!(out.contains("`Cargo.lock`") && out.contains("`Cargo.toml`"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn analyze_project_node_with_workspaces() {
        let tmp = unique_tmp_dir("ap-node");
        std::fs::write(
            tmp.join("package.json"),
            r#"{"name":"mono","workspaces":["packages/a","packages/b"]}"#,
        )
        .unwrap();
        std::fs::write(tmp.join("tsconfig.json"), "{}").unwrap();
        std::fs::write(tmp.join("package-lock.json"), "{}").unwrap();

        let out = analyze_project(&tmp);
        assert!(out.contains("TypeScript (Node.js)"));
        assert!(out.contains("packages/a") && out.contains("packages/b"));
        assert!(out.contains("npx tsc --noEmit"));
        assert!(out.contains("`package-lock.json`"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn analyze_project_generic_falls_back_gracefully() {
        let tmp = unique_tmp_dir("ap-generic");
        std::fs::write(tmp.join("README.md"), "hi").unwrap();
        let out = analyze_project(&tmp);
        assert!(out.contains("Unknown (generic)"));
        assert!(out.contains("# No build command detected"));
        // No protected-files section when nothing matches.
        assert!(!out.contains("## Protected Files"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
