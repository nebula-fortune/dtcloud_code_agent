//! dtadmin 业务模块脚手架。
//!
//! dtadmin 没有扩展机制，一个业务模块由“1 个新文件 + 4 处对现有文件的插入”组成：
//! handler 源文件、`lib.rs` 的模块声明、`app.rs` 的路由注册、`static/app.js` 的页面
//! 配置、`sql/init*.sql` 三套的建表与菜单种子。
//!
//! 脚手架只写新文件、不碰现有文件。后四处都是被 git 跟踪的现有文件，插入点需要判断
//! （例如建表 DDL 必须在“种子数据”标记之前），所以只生成“待应用片段”，由 agent 按技能
//! 里的步骤用 `edit_file` 完成，再用 `dtframe_validate` 验证。
//! `dtframe_scaffold` 工具、Desktop 面板与 `dtcode init dtframe` 共用这一份生成器。

mod templates;
mod types;

#[cfg(test)]
mod tests;

use templates::DIALECTS;
pub use types::{FieldSpec, ScaffoldOutput, ScaffoldSpec, Snippet};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use thiserror::Error;

use super::{captures, rx, DtFrameWorkspace};
use crate::util::dtcloud_data_dir_or_temp;

/// 分组名缺省值：内置业务模块都在 `business` 下。
const DEFAULT_GROUP: &str = "business";

/// 菜单父目录缺省值：4 = “业务演示”。
const DEFAULT_MENU_PARENT: u32 = 4;

/// `string` 字段的最大长度缺省值。
const DEFAULT_MAX_LENGTH: u32 = 255;

/// 脚手架固定生成的列，不允许在 `fields` 里声明。
const RESERVED_FIELDS: &[&str] = &["id", "create_by", "create_time", "update_by", "update_time"];

/// 既不能当 Rust 标识符、也不宜当 SQL 列名的词。
const KEYWORDS: &[&str] = &[
    "as",
    "asc",
    "async",
    "await",
    "break",
    "by",
    "case",
    "const",
    "continue",
    "crate",
    "create",
    "default",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "enum",
    "false",
    "fn",
    "for",
    "from",
    "group",
    "if",
    "impl",
    "in",
    "index",
    "insert",
    "into",
    "key",
    "let",
    "like",
    "limit",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "not",
    "null",
    "offset",
    "on",
    "or",
    "order",
    "override",
    "primary",
    "priv",
    "pub",
    "ref",
    "references",
    "return",
    "select",
    "self",
    "set",
    "static",
    "struct",
    "super",
    "table",
    "then",
    "trait",
    "true",
    "type",
    "union",
    "unique",
    "unsafe",
    "update",
    "use",
    "user",
    "values",
    "when",
    "where",
    "while",
    "with",
    "yield",
];

/// 片段目录：`~/.dtcloud-code/dtframe-scaffold/{module}/`。
///
/// 片段是给 agent 读后贴进工作区的中间产物，不放工作区，免得混进待提交的改动。
#[must_use]
pub fn snippet_dir(module: &str) -> PathBuf {
    dtcloud_data_dir_or_temp()
        .join("dtframe-scaffold")
        .join(module)
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ScaffoldError {
    /// 不在 dt_frame 工作区检出内。
    #[error(
        "当前目录不是 dt_frame 工作区检出（未找到 crates/dtadmin），无法新增业务模块。\
         请在 dt_frame 检出目录内操作；新建项目用 `dtcode new dtframe <name>`"
    )]
    NotACheckout,
    #[error("{0}")]
    Invalid(String),
    #[error("写入失败：{0}")]
    Io(String),
}

/// 业务字段类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKind {
    String,
    Text,
    Integer,
    Decimal,
    Bool,
    Date,
    Datetime,
}

impl FieldKind {
    fn parse(kind: &str) -> Option<Self> {
        match kind.trim().to_ascii_lowercase().as_str() {
            "string" => Some(Self::String),
            "text" => Some(Self::Text),
            "integer" | "int" => Some(Self::Integer),
            "decimal" | "float" => Some(Self::Decimal),
            "bool" | "boolean" => Some(Self::Bool),
            "date" => Some(Self::Date),
            "datetime" => Some(Self::Datetime),
            _ => None,
        }
    }

    const NAMES: &'static str = "string / text / integer / decimal / bool / date / datetime";
}

/// 校验并归一化后的业务字段。
#[derive(Debug)]
pub(crate) struct ResolvedField {
    pub name: String,
    pub label: String,
    pub kind: FieldKind,
    pub required: bool,
    pub max_length: u32,
    pub unique: bool,
}

/// 校验并归一化后的脚手架计划；模板只认它。
#[derive(Debug)]
pub(crate) struct Plan {
    /// `{group}_{name}`：handler 文件名、Rust 模块名、表名。
    pub module: String,
    pub group: String,
    pub name: String,
    pub label: String,
    pub fields: Vec<ResolvedField>,
    /// 菜单 id 与五个按钮 id（查询、新增、修改、删除、导出）。
    pub menu_ids: [u32; 6],
    pub menu_parent_id: u32,
    pub with_export: bool,
}

impl Plan {
    fn resolve(spec: &ScaffoldSpec, menu_id_start: u32) -> Result<Self, ScaffoldError> {
        let name = validate_ident(&spec.name, "name")?;
        let group = match spec.group.as_deref().map(str::trim) {
            Some(g) if !g.is_empty() => validate_ident(g, "group")?,
            _ => DEFAULT_GROUP.to_string(),
        };
        let label = sanitize_label(&spec.label);
        let fields = resolve_fields(&spec.fields)?;
        let menu_ids: [u32; 6] = std::array::from_fn(|i| menu_id_start.saturating_add(i as u32));
        Ok(Self {
            module: format!("{group}_{name}"),
            group,
            label: if label.is_empty() {
                name.clone()
            } else {
                label
            },
            name,
            fields,
            menu_ids,
            menu_parent_id: spec.menu_parent_id.unwrap_or(DEFAULT_MENU_PARENT),
            with_export: spec.with_export.unwrap_or(true),
        })
    }

    /// 路由前缀，如 `/business/purchase_order`。
    pub(crate) fn route_base(&self) -> String {
        format!("/{}/{}", self.group, self.name)
    }

    /// 权限前缀，如 `business:purchase_order`；`makeCrud` 的 `perms` 用它推导按钮级权限。
    pub(crate) fn perms_prefix(&self) -> String {
        format!("{}:{}", self.group, self.name)
    }

    /// 单页 UI 的页面组件路径，即 `sys_menu.component` 与 `PAGES[...]` 的键。
    pub(crate) fn component(&self) -> String {
        format!("{}/{}/index", self.group, self.name)
    }
}

/// 小写字母开头的 snake_case。
fn validate_ident(raw: &str, what: &str) -> Result<String, ScaffoldError> {
    let ident = raw.trim();
    let ok = (1..=32).contains(&ident.len())
        && ident.starts_with(|c: char| c.is_ascii_lowercase())
        && ident
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !ident.ends_with('_')
        && !KEYWORDS.contains(&ident);
    if ok {
        return Ok(ident.to_string());
    }
    Err(ScaffoldError::Invalid(format!(
        "{what} '{ident}' 不合法：需要小写字母开头的 snake_case（如 purchase_order），\
         且不能是关键字"
    )))
}

fn resolve_fields(fields: &[FieldSpec]) -> Result<Vec<ResolvedField>, ScaffoldError> {
    let mut out: Vec<ResolvedField> = Vec::new();
    for f in fields {
        if RESERVED_FIELDS.contains(&f.name.trim()) {
            return Err(ScaffoldError::Invalid(format!(
                "字段 '{}' 由脚手架固定生成，不要在 fields 里声明",
                f.name.trim()
            )));
        }
        let name = validate_ident(&f.name, "字段名")?;
        if out.iter().any(|r| r.name == name) {
            return Err(ScaffoldError::Invalid(format!("字段 '{name}' 重复声明")));
        }
        let Some(kind) = FieldKind::parse(&f.kind) else {
            return Err(ScaffoldError::Invalid(format!(
                "字段 '{name}' 的 type '{}' 不支持，可选：{}",
                f.kind,
                FieldKind::NAMES
            )));
        };
        let max_length = f.max_length.unwrap_or(DEFAULT_MAX_LENGTH);
        if !(1..=1000).contains(&max_length) {
            return Err(ScaffoldError::Invalid(format!(
                "字段 '{name}' 的 max_length 需在 1..=1000"
            )));
        }
        let label = sanitize_label(f.label.as_deref().unwrap_or(""));
        out.push(ResolvedField {
            label: if label.is_empty() {
                name.clone()
            } else {
                label
            },
            name,
            kind,
            required: f.required,
            max_length,
            unique: f.unique,
        });
    }
    Ok(out)
}

/// 显示名会进 Rust / JS / SQL 字面量：控制字符一律去掉，空白折叠成单个空格。
fn sanitize_label(raw: &str) -> String {
    let without_control: String = raw.chars().filter(|c| !c.is_control()).collect();
    without_control
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

static MENU_ID_RE: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r"INTO sys_menu VALUES \((\d+),"));

/// 三套 SQL 里现有 `sys_menu` 种子的最大 id 之后的整十数（留出按钮位的空档）。
fn next_menu_id(sql_dir: &Path) -> u32 {
    let mut max = 0;
    for file in ["init.sql", "init.mysql.sql", "init.postgres.sql"] {
        let sql = read_or_empty(&sql_dir.join(file));
        for caps in captures(&MENU_ID_RE, &sql) {
            if let Ok(id) = caps[1].parse::<u32>() {
                max = max.max(id);
            }
        }
    }
    (max / 10 + 1) * 10
}

/// 生成业务模块：写入 handler 新文件与片段包。
///
/// `snippet_dir` 由调用方指定；生产入口用 [`snippet_dir`] 取数据目录下的默认位置，
/// 单测传临时目录，不碰 `$HOME`。
pub fn generate_at(
    workspace: &DtFrameWorkspace,
    spec: &ScaffoldSpec,
    snippet_dir: &Path,
) -> Result<ScaffoldOutput, ScaffoldError> {
    let dtadmin = workspace
        .dtadmin_dir
        .as_deref()
        .ok_or(ScaffoldError::NotACheckout)?;
    let src = dtadmin.join("src");
    let menu_id_start = spec
        .menu_id_start
        .unwrap_or_else(|| next_menu_id(&dtadmin.join("sql")));
    let plan = Plan::resolve(spec, menu_id_start)?;

    let handler_path = src.join(format!("{}.rs", plan.module));
    if handler_path.exists() {
        return Err(ScaffoldError::Invalid(format!(
            "模块 '{}' 已存在于 {}，请先删除或改名",
            plan.module,
            handler_path.display()
        )));
    }
    // handler 没有但声明或路由还在（上次删模块没清干净）：补进去会重复定义。
    let declared = read_or_empty(&src.join("lib.rs")).contains(&format!("mod {};", plan.module));
    let registered = super::modules::parse_routes(&read_or_empty(&src.join("app.rs")))
        .iter()
        .any(|r| r.path.starts_with(&plan.route_base()));
    if declared || registered {
        return Err(ScaffoldError::Invalid(format!(
            "模块 '{}' 的声明或路由仍在 lib.rs / app.rs 里，请先清理再生成",
            plan.module
        )));
    }

    let handler_rel = format!("crates/dtadmin/src/{}.rs", plan.module);
    // 片段先落盘：handler 是唯一进入工作区的改动，放在最后写。
    write_snippets(snippet_dir, &plan, &handler_rel)?;
    write_new(&handler_path, &templates::handler(&plan))?;

    Ok(ScaffoldOutput {
        module: plan.module,
        handler_path: handler_path.display().to_string(),
        snippet_dir: snippet_dir.display().to_string(),
        snippets: snippet_list(),
    })
}

/// [`generate_at`] 的生产入口：片段写到数据目录下的 [`snippet_dir`]。
pub fn generate(
    workspace: &DtFrameWorkspace,
    spec: &ScaffoldSpec,
) -> Result<ScaffoldOutput, ScaffoldError> {
    // 目录名只做最保守的收敛；入参不合法时 generate_at 会在写任何东西之前拒绝。
    let group = spec
        .group
        .as_deref()
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .unwrap_or(DEFAULT_GROUP);
    let dir = snippet_dir(&format!(
        "{}_{}",
        dir_component(group),
        dir_component(&spec.name)
    ));
    generate_at(workspace, spec, &dir)
}

/// 把入参收敛成可做目录名的片段（只留小写字母、数字、下划线）。
fn dir_component(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_')
        .take(32)
        .collect();
    if cleaned.is_empty() {
        "invalid".to_string()
    } else {
        cleaned
    }
}

/// 片段清单（顺序即应用顺序）。
fn snippet_list() -> Vec<Snippet> {
    let mut snippets = vec![
        Snippet {
            file: "lib_rs.txt".to_string(),
            target: "crates/dtadmin/src/lib.rs".to_string(),
            anchor: "pub mod 声明区，按字母序".to_string(),
        },
        Snippet {
            file: "app_rs.txt".to_string(),
            target: "crates/dtadmin/src/app.rs".to_string(),
            anchor: "AdminApp::server() 内，现有业务路由之后".to_string(),
        },
        Snippet {
            file: "app_js.txt".to_string(),
            target: "crates/dtadmin/static/app.js".to_string(),
            anchor: "其他 PAGES[...] = makeCrud({...}) 之后".to_string(),
        },
    ];
    for dialect in DIALECTS {
        snippets.push(Snippet {
            file: templates::sql_snippet_file(dialect),
            target: format!("crates/dtadmin/sql/{}", dialect.file()),
            anchor: "建表段贴到“种子数据”标记之前；种子段贴到文件末尾".to_string(),
        });
    }
    snippets
}

fn write_snippets(dir: &Path, plan: &Plan, handler_rel: &str) -> Result<(), ScaffoldError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| ScaffoldError::Io(format!("{}: {e}", dir.display())))?;
    let [sqlite, mysql, postgres] = DIALECTS;
    // 文件名先绑定：数组字面量里的临时 String 活不过这条语句。
    let sqlite_file = templates::sql_snippet_file(sqlite);
    let mysql_file = templates::sql_snippet_file(mysql);
    let postgres_file = templates::sql_snippet_file(postgres);
    let files = [
        ("lib_rs.txt", format!("pub mod {};\n", plan.module)),
        ("app_rs.txt", templates::routes(plan)),
        ("app_js.txt", templates::page(plan)),
        (sqlite_file.as_str(), templates::sql(plan, sqlite)),
        (mysql_file.as_str(), templates::sql(plan, mysql)),
        (postgres_file.as_str(), templates::sql(plan, postgres)),
        ("STEPS.md", templates::steps(plan, handler_rel)),
    ];
    for (name, content) in files {
        std::fs::write(dir.join(name), content)
            .map_err(|e| ScaffoldError::Io(format!("{}: {e}", dir.join(name).display())))?;
    }
    Ok(())
}

/// 只创建不覆盖：模块已存在时宁可失败，也不改已有文件。
fn write_new(path: &Path, content: &str) -> Result<(), ScaffoldError> {
    let io = |e: std::io::Error| ScaffoldError::Io(format!("{}: {e}", path.display()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io)?;
    file.write_all(content.as_bytes()).map_err(io)
}

fn read_or_empty(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}
