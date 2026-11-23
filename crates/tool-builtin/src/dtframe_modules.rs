//! `dtframe_modules` 工具：查询 dt_frame 工作区里的业务模块与 crate。
//!
//! 让 agent 动手前先看清已有的东西，避免重复造轮子。四种 action：
//! - `list`：列出 dtadmin 内的业务模块（路由数、权限前缀、表）
//! - `detail`：单个业务模块的完整信息
//! - `search`：按关键词搜业务模块（模块名/说明/路由/权限/表）
//! - `crates`：列出工作区全部 crate 及其 GoFrame 原包与说明

use crate::dtframe_common::require_workspace;
use dtcloud_code_core::dtframe::{list_business_modules, list_crates, BusinessModule, CrateInfo};
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::Path;

/// dt_frame 工作区查询工具。
pub struct DtframeModules;

impl DtframeModules {
    pub fn new() -> Self {
        Self
    }
}

impl Default for DtframeModules {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Deserialize)]
struct Args {
    /// 查询动作：list / detail / search / crates
    action: String,
    /// 业务模块名（detail 时必填）。
    #[serde(default)]
    module: Option<String>,
    /// 搜索关键词（search 时必填）。
    #[serde(default)]
    keyword: Option<String>,
}

#[async_trait::async_trait]
impl Tool for DtframeModules {
    fn name(&self) -> &str {
        "dtframe_modules"
    }

    fn description(&self) -> &str {
        "Inspect a dt_frame workspace before writing business code. Actions: \
         `list` — list business modules in crates/dtadmin (routes, perms, tables); \
         `detail` — one module's doc, routes, perms and tables; \
         `search` — find business modules by keyword (name/doc/route/perm/table); \
         `crates` — list every crate with its GoFrame origin and description. \
         Use `list` before creating a module to avoid duplicates, \
         and `crates` to find which crate provides an API."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "detail", "search", "crates"],
                    "description": "Query action: list business modules, show one, search, or list crates"
                },
                "module": {
                    "type": "string",
                    "description": "Business module name, e.g. business_task (required for action=detail)"
                },
                "keyword": {
                    "type": "string",
                    "description": "Search keyword (required for action=search; matches name/doc/route/perm/table)"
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
        // 扫描源码是同步 IO，整段挪到阻塞线程。
        tokio::task::spawn_blocking(move || run(&args.action, args.module, args.keyword))
            .await
            .map_err(|e| CoreError::ToolError(format!("后台任务失败: {e}")))?
    }
}

fn run(action: &str, module: Option<String>, keyword: Option<String>) -> Result<String> {
    let workspace = require_workspace()?;
    match action {
        "list" => {
            let modules = list_business_modules(&workspace);
            Ok(format_list(workspace.is_checkout(), &modules))
        }
        "detail" => {
            let name = non_empty(module.as_deref())
                .ok_or_else(|| CoreError::ToolError("action=detail 需要参数 `module`".into()))?;
            let modules = list_business_modules(&workspace);
            modules
                .iter()
                .find(|m| m.name == name)
                .map(|m| format_detail(m, &workspace.root))
                .ok_or_else(|| {
                    CoreError::ToolError(format!(
                        "未找到业务模块 '{name}'。先用 dtframe_modules(action=\"list\") 查看已有模块"
                    ))
                })
        }
        "search" => {
            let keyword = non_empty(keyword.as_deref())
                .ok_or_else(|| CoreError::ToolError("action=search 需要参数 `keyword`".into()))?;
            let hits = filter_modules(&list_business_modules(&workspace), keyword);
            if hits.is_empty() {
                return Ok(format!("没有匹配“{keyword}”的业务模块。"));
            }
            Ok(format_list(workspace.is_checkout(), &hits))
        }
        "crates" => Ok(format_crates(&list_crates(&workspace))),
        other => Err(CoreError::ToolError(format!(
            "unknown action '{other}'. Use: list, detail, search, crates"
        ))),
    }
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

/// 关键词匹配模块名、说明、路由、权限与表（不区分大小写）。
fn filter_modules(modules: &[BusinessModule], keyword: &str) -> Vec<BusinessModule> {
    let needle = keyword.to_lowercase();
    modules
        .iter()
        .filter(|m| {
            m.name.to_lowercase().contains(&needle)
                || m.doc
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(&needle))
                || m.routes.iter().any(|r| r.to_lowercase().contains(&needle))
                || m.perms.iter().any(|p| p.to_lowercase().contains(&needle))
                || m.tables.iter().any(|t| t.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect()
}

/// 权限标识去掉最后的动作段：`business:task:list` → `business:task`。
fn perm_prefixes(module: &BusinessModule) -> Vec<String> {
    let mut prefixes: Vec<String> = Vec::new();
    for perm in &module.perms {
        let prefix = perm.rsplit_once(':').map_or(perm.as_str(), |(p, _)| p);
        if !prefixes.iter().any(|p| p == prefix) {
            prefixes.push(prefix.to_string());
        }
    }
    prefixes
}

fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max_chars).collect::<String>())
    }
}

fn format_list(is_checkout: bool, modules: &[BusinessModule]) -> String {
    if !is_checkout {
        return "当前项目通过依赖引入 dt_frame，没有 dtadmin 源码检出：\
                业务模块只存在于 dt_frame 工作区检出的 crates/dtadmin 内。\n"
            .to_string();
    }
    if modules.is_empty() {
        return "crates/dtadmin/src/ 下没有识别到业务模块\
                （顶层、引用了 crate::web 或在 app.rs 里注册了路由的源文件）。\n\
                新建：dtframe_scaffold(name=\"...\", label=\"...\", fields=[...])\n"
            .to_string();
    }
    let mut out = format!(
        "dtadmin 业务模块（共 {} 个，位于 crates/dtadmin/src/）：\n\n",
        modules.len()
    );
    out.push_str("| 模块 | 说明 | 路由 | 权限前缀 | 表 |\n|---|---|---|---|---|\n");
    for m in modules {
        let doc = m.doc.as_deref().unwrap_or("");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            m.name,
            clip(doc, 40),
            m.routes.len(),
            perm_prefixes(m).join(", "),
            m.tables.join(", ")
        ));
    }
    out.push_str("\n查看单个模块：dtframe_modules(action=\"detail\", module=\"模块名\")\n");
    out
}

fn format_detail(module: &BusinessModule, workspace_root: &Path) -> String {
    let rel = Path::new(&module.path)
        .strip_prefix(workspace_root)
        .unwrap_or(Path::new(&module.path));
    let mut out = format!("业务模块 `{}`", module.name);
    if let Some(doc) = &module.doc {
        out.push_str(&format!("（{doc}）"));
    }
    out.push('\n');
    out.push_str(&format!(
        "- 源文件: {}{}\n",
        rel.display(),
        if module.generated {
            "（由 dtframe_scaffold 生成）"
        } else {
            ""
        }
    ));
    out.push_str(&format!("- 表: {}\n", module.tables.join(", ")));
    out.push_str(&format!(
        "- 权限: {}\n",
        if module.perms.is_empty() {
            "（无）".to_string()
        } else {
            module.perms.join(", ")
        }
    ));
    out.push_str(&format!("- 路由（{} 条）:\n", module.routes.len()));
    for route in &module.routes {
        out.push_str(&format!("  - {route}\n"));
    }
    out
}

fn format_crates(crates: &[CrateInfo]) -> String {
    if crates.is_empty() {
        return "crates/ 下没有识别到 crate（这里不是 dt_frame 工作区检出）。\n".to_string();
    }
    let mut out = format!("dt_frame crate（共 {} 个，crates/ 下）：\n\n", crates.len());
    out.push_str("| 目录 | 包名 | GoFrame 原包 | 说明 |\n|---|---|---|---|\n");
    for c in crates {
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            c.dir,
            c.name,
            c.gf_origin.as_deref().unwrap_or("—"),
            clip(c.description.as_deref().unwrap_or(""), 60)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dtframe_common::tail_chars;

    fn module(name: &str) -> BusinessModule {
        BusinessModule {
            name: name.to_string(),
            path: format!("/ws/crates/dtadmin/src/{name}.rs"),
            doc: Some(format!("{name}管理")),
            routes: vec![format!("GET /business/{name}/list")],
            perms: vec![
                format!("business:{name}:list"),
                format!("business:{name}:add"),
            ],
            tables: vec![format!("business_{name}")],
            generated: false,
        }
    }

    #[tokio::test]
    async fn schema_is_well_formed() {
        let t = DtframeModules::new();
        assert!(t.read_only() && t.parallel_safe());
        let s = t.schema();
        let enums = s["properties"]["action"]["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("action enum"));
        let names: Vec<&str> = enums.iter().filter_map(|v| v.as_str()).collect();
        assert_eq!(names, ["list", "detail", "search", "crates"]);
        assert_eq!(s["required"], serde_json::json!(["action"]));
    }

    #[tokio::test]
    async fn gate_reports_when_outside_a_workspace() {
        // 测试进程不在 dt_frame 工作区：门禁先于 action 分派报错，并指明下一步。
        let err = DtframeModules::new()
            .execute(serde_json::json!({"action": "list"}))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("不是 dt_frame 工作区"));
    }

    #[test]
    fn list_and_detail_render_modules() {
        let modules = vec![module("task"), module("customer")];
        let list = format_list(true, &modules);
        assert!(list.contains("共 2 个"));
        assert!(list.contains("| task | task管理 | 1 | business:task | business_task |"));
        assert!(!format_list(true, &modules).is_empty());

        let detail = format_detail(&modules[0], Path::new("/ws"));
        assert!(detail.starts_with("业务模块 `task`（task管理）"));
        assert!(detail.contains("crates/dtadmin/src/task.rs"));
        assert!(detail.contains("- 权限: business:task:list, business:task:add"));
        assert!(detail.contains("  - GET /business/task/list"));
    }

    #[test]
    fn list_explains_downstream_and_empty_checkouts() {
        assert!(format_list(false, &[]).contains("没有 dtadmin 源码检出"));
        assert!(format_list(true, &[]).contains("dtframe_scaffold("));
    }

    #[test]
    fn search_matches_every_field_and_is_case_insensitive() {
        let modules = vec![module("task"), module("customer")];
        let hits = filter_modules(&modules, "CUSTOMER");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "customer");
        assert_eq!(filter_modules(&modules, "business_task").len(), 1);
        assert!(filter_modules(&modules, "nothing-here").is_empty());
    }

    #[test]
    fn crates_table_shows_origin_and_truncates_long_descriptions() {
        let crates = vec![
            CrateInfo {
                name: "dtdb".to_string(),
                dir: "dtdb".to_string(),
                description: Some("gf: database/gdb — ORM/查询构建器 + SQLite 驱动".to_string()),
                gf_origin: Some("database/gdb".to_string()),
            },
            CrateInfo {
                name: "dtadmin".to_string(),
                dir: "dtadmin".to_string(),
                description: Some("很".repeat(80)),
                gf_origin: None,
            },
        ];
        let table = format_crates(&crates);
        assert!(table.contains("| dtdb | dtdb | database/gdb |"));
        assert!(table.contains("| dtadmin | dtadmin | — |"));
        assert!(table.contains(&format!("{}…", "很".repeat(60))));
        assert!(format_crates(&[]).contains("没有识别到 crate"));
    }

    #[test]
    fn tail_chars_keeps_the_end() {
        assert_eq!(tail_chars("abcdef", 10), "abcdef");
        assert!(tail_chars("abcdef", 3).ends_with("def"));
    }
}
