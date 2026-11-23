//! dt_frame 工作区里的业务模块与 crate 索引。
//!
//! dtadmin 没有扩展机制，“业务模块”不是可枚举的运行时对象，而是 crate 内一组约定俗成的
//! 改动：一个顶层 handler 源文件 + `app.rs` 里调用它的路由。这里按这个约定做静态扫描
//! （只读源码，不编译不执行），供 `dtframe_modules` 工具与 Desktop 面板共用。

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::{captures, rx, DtFrameWorkspace};

/// dtadmin crate 顶层的框架自带源文件（去扩展名）：不算业务模块。
const FRAMEWORK_FILES: &[&str] = &[
    "ai",
    "app",
    "auth",
    "automation",
    "boot",
    "chatter",
    "common",
    "jobs",
    "lib",
    "mail",
    "security",
    "tool",
    "totp",
    "web",
    "ws",
];

/// 脚手架生成的 handler 文件头标记。
pub const SCAFFOLD_MARK: &str = "由 dtframe_scaffold 生成";

/// `app.rs` 里注册的一条路由。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Route {
    /// HTTP 方法（大写）。
    pub method: String,
    pub path: String,
    /// `guard("...")` 的权限标识；公开路由为 `None`。
    pub perm: Option<String>,
    /// 路由闭包里调用的 handler 路径（如 `business::list`、`system::user::list`）。
    pub handler: Option<String>,
}

/// dtadmin 内的一个业务模块。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BusinessModule {
    /// 模块名 = handler 源文件名去掉 `.rs`（如 `business_task`）。
    pub name: String,
    /// handler 源文件路径。
    pub path: String,
    /// 文件头 `//!` 的首行说明。
    pub doc: Option<String>,
    /// `app.rs` 里指向该模块的路由，形如 `GET /business/task/list`。
    pub routes: Vec<String>,
    /// 路由守卫用到的权限标识。
    pub perms: Vec<String>,
    /// handler 里操作的表。
    pub tables: Vec<String>,
    /// 是否由 `dtframe_scaffold` 生成。
    pub generated: bool,
}

/// 工作区里的一个 crate。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CrateInfo {
    /// `[package] name`。
    pub name: String,
    /// `crates/` 下的目录名。
    pub dir: String,
    pub description: Option<String>,
    /// 对应的 GoFrame 原包（`description` 里 `gf:` 之后、破折号之前的那段）。
    pub gf_origin: Option<String>,
}

/// 一条路由注册 = `server.<方法>("<路径>", ...` 到收尾的 `});`（可带多层括号）。
static ROUTE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r#"(?s)\bserver\.(get|post|put|delete)\(\s*"([^"]+)"\s*,(.*?)\}\)+;"#));
static PERM_RE: LazyLock<Option<Regex>> = LazyLock::new(|| rx(r#"guard\(\s*"([^"]+)""#));
static HANDLER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r"((?:[A-Za-z_]\w*::)+[A-Za-z_]\w*)\s*\("));
static TABLE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| rx(r#"(?:\bm|\bmodel)\(\s*(?:&?db\s*,\s*)?"([A-Za-z_]\w*)""#));

/// 解析 `app.rs` 源码里注册的路由（按出现顺序）。
///
/// handler 路径一律去掉 `crate::` 前缀：路由闭包里写 `business::list` 与
/// `crate::business::list` 是同一回事。
pub fn parse_routes(app_rs: &str) -> Vec<Route> {
    captures(&ROUTE_RE, app_rs)
        .map(|caps| {
            let body = caps.get(3).map_or("", |m| m.as_str());
            Route {
                method: caps[1].to_ascii_uppercase(),
                path: caps[2].to_string(),
                perm: captures(&PERM_RE, body).next().map(|p| p[1].to_string()),
                handler: captures(&HANDLER_RE, body)
                    .next()
                    .map(|h| h[1].trim_start_matches("crate::").to_string()),
            }
        })
        .collect()
}

/// handler 源码里经由 `m(db, "表")` / `db.model("表")` 操作的表（去重，保持出现顺序）。
pub fn handler_tables(source: &str) -> Vec<String> {
    let mut tables: Vec<String> = Vec::new();
    for caps in captures(&TABLE_RE, source) {
        let name = &caps[1];
        if !tables.iter().any(|t| t == name) {
            tables.push(name.to_string());
        }
    }
    tables
}

/// 取 crate `Cargo.toml` 的包名与说明。
pub fn parse_crate_manifest(manifest: &str) -> Option<(String, Option<String>)> {
    let mut in_package = false;
    let mut name = None;
    let mut description = None;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package {
            if let Some(v) = assigned(line, "name") {
                name = name.or(Some(v));
            } else if let Some(v) = assigned(line, "description") {
                description = Some(v);
            }
        }
    }
    name.map(|n| (n, description))
}

/// 从 crate 说明里取 GoFrame 原包：`gf: database/gdb — ...` → `database/gdb`。
pub fn gf_origin(description: &str) -> Option<String> {
    let rest = description.trim().strip_prefix("gf:")?;
    let origin = rest.split('—').next().unwrap_or(rest).trim();
    (!origin.is_empty()).then(|| origin.to_string())
}

fn assigned(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start();
    let rest = rest.strip_prefix('=')?.trim();
    Some(rest.trim_matches('"').to_string())
}

/// 列出 dtadmin crate 里的业务模块。
///
/// 认定规则：`crates/dtadmin/src/` 顶层、不在框架自带清单里，且引用了 `crate::web`
/// 或在 `app.rs` 里有路由指向它。非工作区检出（没有 dtadmin 目录）返回空。
pub fn list_business_modules(workspace: &DtFrameWorkspace) -> Vec<BusinessModule> {
    let Some(dtadmin) = workspace.dtadmin_dir.as_deref() else {
        return Vec::new();
    };
    let src = dtadmin.join("src");
    let routes = parse_routes(&read_or_empty(&src.join("app.rs")));

    let mut modules: Vec<BusinessModule> = Vec::new();
    let Ok(entries) = std::fs::read_dir(&src) else {
        return modules;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.extension().and_then(|e| e.to_str()) != Some("rs")
            || FRAMEWORK_FILES.contains(&stem)
        {
            continue;
        }
        let source = read_or_empty(&path);
        let prefix = format!("{stem}::");
        let own: Vec<&Route> = routes
            .iter()
            .filter(|r| r.handler.as_deref().is_some_and(|h| h.starts_with(&prefix)))
            .collect();
        if own.is_empty() && !source.contains("crate::web") {
            continue;
        }
        modules.push(BusinessModule {
            name: stem.to_string(),
            path: path.display().to_string(),
            doc: first_doc_line(&source),
            routes: own
                .iter()
                .map(|r| format!("{} {}", r.method, r.path))
                .collect(),
            perms: own.iter().filter_map(|r| r.perm.clone()).collect(),
            tables: handler_tables(&source),
            generated: source.contains(SCAFFOLD_MARK),
        });
    }
    modules
}

/// 列出工作区 `crates/` 下的全部 crate。
pub fn list_crates(workspace: &DtFrameWorkspace) -> Vec<CrateInfo> {
    let crates_dir = workspace.root.join("crates");
    let Ok(entries) = std::fs::read_dir(&crates_dir) else {
        return Vec::new();
    };
    let mut infos: Vec<CrateInfo> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|entry| {
            let dir = entry.file_name().to_string_lossy().to_string();
            let (name, description) =
                parse_crate_manifest(&read_or_empty(&entry.path().join("Cargo.toml")))?;
            Some(CrateInfo {
                name,
                gf_origin: description.as_deref().and_then(gf_origin),
                description,
                dir,
            })
        })
        .collect();
    infos.sort_by(|a, b| a.dir.cmp(&b.dir));
    infos
}

/// 文件头第一行 `//!` 说明。
fn first_doc_line(source: &str) -> Option<String> {
    source
        .lines()
        .next()?
        .trim()
        .strip_prefix("//!")
        .map(|s| s.trim().to_string())
}

fn read_or_empty(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// `app.rs` 里路由注册的写法（节选自任务管理模块，含守卫与不守卫两种）。
    const APP_RS: &str = r#"
        let db0 = db.clone();
        server.get("/business/task/list", guard("business:task:list", move |req, _n| {
            let db = db0.clone();
            async move { business::list(&db, &req) }
        }));
        let db0 = db.clone();
        server.delete("/business/task/:id", guard("business:task:remove", move |req, _n| {
            let db = db0.clone();
            async move { business::delete(&db, &req) }
        }));
        server.get("/demo/view", move |req, _n| async move { tool::demo_view(&req) });
        server.get("/system/user/list", guard("system:user:list", move |req, _n| {
            let db = db0.clone();
            async move { system::user::list(&db, &req) }
        }));
        server.post("/business/order", guard("business:order:add", move |req, _n| {
            let db = db0.clone();
            async move { crate::business_order::add(&db, &req) }
        }));
    "#;

    const BUSINESS_RS: &str = r#"//! 业务演示模块:任务管理。
//!
//! 可复制本目录结构快速搭建新业务模块。

use crate::web::*;

pub fn list(db: &Arc<Database>, req: &Request) -> Response {
    let mut m = m(db, "business_task").order_by("priority DESC, id ASC");
    let rows = m.page(page, size).all().unwrap_or_default();
    table_data(total, rows_json(&rows, &[]))
}

pub fn get_one(db: &Arc<Database>, req: &Request) -> Response {
    let mut m = m(db, "business_task").where_eq("id", qi(req, "id"));
    let seq = db.model("sys_sequence").count();
    let _ = seq;
    match m.one().unwrap_or(None) {
        Some(t) => ok_data(row_json(&t, &[])),
        None => fail("任务不存在"),
    }
}
"#;

    #[test]
    fn parse_routes_reads_method_path_perm_and_handler() {
        let routes = parse_routes(APP_RS);
        assert_eq!(routes.len(), 5, "{routes:#?}");
        assert_eq!(routes[0].method, "GET");
        assert_eq!(routes[0].path, "/business/task/list");
        assert_eq!(routes[0].perm.as_deref(), Some("business:task:list"));
        assert_eq!(routes[0].handler.as_deref(), Some("business::list"));
        // 无守卫的公开路由。
        assert_eq!(routes[2].perm, None);
        assert_eq!(routes[2].handler.as_deref(), Some("tool::demo_view"));
        // 目录模块（system/user.rs）取完整路径。
        assert_eq!(routes[3].handler.as_deref(), Some("system::user::list"));
        // 脚手架生成的路由写全路径，解析后与短路径一致。
        assert_eq!(routes[4].handler.as_deref(), Some("business_order::add"));
    }

    #[test]
    fn handler_tables_dedups_in_order() {
        assert_eq!(
            handler_tables(BUSINESS_RS),
            ["business_task", "sys_sequence"]
        );
        assert!(handler_tables("fn f() {}").is_empty());
    }

    #[test]
    fn crate_manifest_and_gf_origin() {
        let (name, description) = parse_crate_manifest(
            "[package]\nname = \"dtdb\"\ndescription = \"gf: database/gdb — ORM/查询构建器\"\n",
        )
        .unwrap();
        assert_eq!(name, "dtdb");
        assert_eq!(
            gf_origin(description.as_deref().unwrap()).as_deref(),
            Some("database/gdb")
        );
        // 非 gf 来源（dtadmin）没有原包。
        assert_eq!(gf_origin("参考 RuoYi(若依)的管理后台"), None);
        // 工作区依赖段里的 name/version 不属于 [package]。
        assert_eq!(
            parse_crate_manifest("[workspace.dependencies]\nname = \"x\"\n"),
            None
        );
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn checkout(root: &Path) -> DtFrameWorkspace {
        DtFrameWorkspace {
            root: root.to_path_buf(),
            version: None,
            dtadmin_dir: Some(root.join("crates").join("dtadmin")),
        }
    }

    #[test]
    fn list_business_modules_follows_the_convention() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        let src = root.join("crates/dtadmin/src");
        write(&src.join("app.rs"), APP_RS);
        write(&src.join("business.rs"), BUSINESS_RS);
        write(
            &src.join("business_order.rs"),
            &format!("//! 采购订单 {SCAFFOLD_MARK}\nuse crate::web::*;\n"),
        );
        // 框架自带文件即使用了 web 也不算业务模块。
        write(&src.join("auth.rs"), "use crate::web::*;\n");
        // 既不引用 web 也没有路由的顶层文件不算。
        write(&src.join("helpers.rs"), "pub fn slug() {}\n");

        let modules = list_business_modules(&checkout(root));
        let names: Vec<&str> = modules.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["business", "business_order"]);
        let task = &modules[0];
        assert_eq!(task.doc.as_deref(), Some("业务演示模块:任务管理。"));
        assert_eq!(
            task.routes,
            ["GET /business/task/list", "DELETE /business/task/:id"]
        );
        assert_eq!(task.perms, ["business:task:list", "business:task:remove"]);
        assert_eq!(task.tables, ["business_task", "sys_sequence"]);
        assert!(!task.generated);
        assert!(modules[1].generated);
    }

    #[test]
    fn list_business_modules_is_empty_without_a_checkout() {
        let ws = DtFrameWorkspace {
            root: Path::new("/ws/app").to_path_buf(),
            version: None,
            dtadmin_dir: None,
        };
        assert!(list_business_modules(&ws).is_empty());
    }

    #[test]
    fn list_crates_reads_every_manifest_sorted_by_dir() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path();
        write(
            &root.join("crates/dtvalid/Cargo.toml"),
            "[package]\nname = \"dtvalid\"\ndescription = \"gf: util/gvalid — 参数校验\"\n",
        );
        write(
            &root.join("crates/dterror/Cargo.toml"),
            "[package]\nname = \"dtframe-error\"\n",
        );
        // 没有 Cargo.toml 的目录（构建产物等）跳过。
        std::fs::create_dir_all(root.join("crates/target")).unwrap();

        let crates = list_crates(&checkout(root));
        assert_eq!(
            crates.iter().map(|c| c.dir.as_str()).collect::<Vec<_>>(),
            ["dterror", "dtvalid"]
        );
        assert_eq!(crates[0].name, "dtframe-error");
        assert_eq!(crates[0].gf_origin, None);
        assert_eq!(crates[1].gf_origin.as_deref(), Some("util/gvalid"));
    }
}
