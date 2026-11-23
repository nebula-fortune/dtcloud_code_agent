//! 脚手架模板：全部是 `Plan -> String` 的纯函数，便于逐段断言。
//!
//! 写法对齐 dt_frame 自身的参考实现：handler 对 `crates/dtadmin/src/business.rs`，
//! 路由注册对 `app.rs`，页面对 `static/app.js` 的 `makeCrud` 配置，
//! 建表与种子对 `sql/init*.sql` 的三种方言。
//!
//! 模板一律是原始字符串加 `{{占位符}}`，经 [`fill`] 替换——不走 `format!`，
//! 模板里的花括号就是生成代码里的花括号。

use crate::dtframe::modules::SCAFFOLD_MARK;

use super::{FieldKind, Plan, ResolvedField};

/// `sql/init*.sql` 的三种方言。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Sqlite,
    MySql,
    Postgres,
}

pub(crate) const DIALECTS: [Dialect; 3] = [Dialect::Sqlite, Dialect::MySql, Dialect::Postgres];

impl Dialect {
    /// `crates/dtadmin/sql/` 下的文件名。
    pub(crate) fn file(self) -> &'static str {
        match self {
            Self::Sqlite => "init.sql",
            Self::MySql => "init.mysql.sql",
            Self::Postgres => "init.postgres.sql",
        }
    }

    /// 种子行的 INSERT 前缀与后缀（不含 `INTO`）。PostgreSQL 不认 `INSERT IGNORE`。
    fn seed_affixes(self) -> (&'static str, &'static str) {
        match self {
            Self::Sqlite => ("INSERT OR IGNORE", ""),
            Self::MySql => ("INSERT IGNORE", ""),
            Self::Postgres => ("INSERT", " ON CONFLICT DO NOTHING"),
        }
    }

    fn id_column(self) -> &'static str {
        match self {
            Self::Sqlite => "INTEGER PRIMARY KEY AUTOINCREMENT",
            Self::MySql => "INT AUTO_INCREMENT PRIMARY KEY",
            Self::Postgres => "SERIAL PRIMARY KEY",
        }
    }

    /// 审计列：与参考表 `business_task` 相同。
    fn audit_columns(self) -> [(&'static str, &'static str); 4] {
        match self {
            Self::Sqlite => [
                ("create_by", "TEXT DEFAULT ''"),
                ("create_time", "TEXT DEFAULT NULL"),
                ("update_by", "TEXT DEFAULT ''"),
                ("update_time", "TEXT DEFAULT NULL"),
            ],
            _ => [
                ("create_by", "VARCHAR(64) DEFAULT ''"),
                ("create_time", "VARCHAR(32) DEFAULT NULL"),
                ("update_by", "VARCHAR(64) DEFAULT ''"),
                ("update_time", "VARCHAR(32) DEFAULT NULL"),
            ],
        }
    }

    /// 一列的 DDL（不含逗号）。
    fn column(self, f: &ResolvedField) -> String {
        let kind = f.kind;
        let ty = match (self, kind) {
            (Self::Sqlite, FieldKind::String) => "TEXT".to_string(),
            (_, FieldKind::String) => format!("VARCHAR({})", f.max_length),
            (_, FieldKind::Text) => "TEXT".to_string(),
            (Self::Sqlite, FieldKind::Integer) => "INTEGER".to_string(),
            (_, FieldKind::Integer) => "INT".to_string(),
            (Self::Sqlite, FieldKind::Decimal) => "REAL".to_string(),
            (Self::MySql, FieldKind::Decimal) => "DECIMAL(18,2)".to_string(),
            (Self::Postgres, FieldKind::Decimal) => "NUMERIC(18,2)".to_string(),
            (Self::Sqlite, FieldKind::Bool) => "INTEGER".to_string(),
            (Self::MySql, FieldKind::Bool) => "TINYINT".to_string(),
            (Self::Postgres, FieldKind::Bool) => "SMALLINT".to_string(),
            (Self::Sqlite, FieldKind::Date) => "TEXT".to_string(),
            (_, FieldKind::Date) => "VARCHAR(10)".to_string(),
            (Self::Sqlite, FieldKind::Datetime) => "TEXT".to_string(),
            (_, FieldKind::Datetime) => "VARCHAR(32)".to_string(),
        };
        let numeric = matches!(
            kind,
            FieldKind::Integer | FieldKind::Decimal | FieldKind::Bool
        );
        let mut col = format!("    {} {ty}", f.name);
        if f.required {
            col.push_str(" NOT NULL");
        }
        if f.unique {
            col.push_str(" UNIQUE");
        }
        // 唯一列若默认空串，第二条记录就会撞唯一约束，默认值退回 NULL。
        let default = match (f.unique, numeric) {
            (true, _) => "NULL",
            (false, true) => "0",
            (false, false) => "''",
        };
        col.push_str(" DEFAULT ");
        col.push_str(default);
        col
    }
}

/// 逐个替换模板里的 `{{KEY}}`。
fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .fold(template.to_string(), |acc, (key, value)| {
            acc.replace(&format!("{{{{{key}}}}}"), value)
        })
}

/// snake_case → camelCase（写库键与前端字段键用）。
fn camel(snake: &str) -> String {
    let mut out = String::with_capacity(snake.len());
    let mut upper = false;
    for c in snake.chars() {
        if c == '_' {
            upper = true;
        } else if upper {
            out.extend(c.to_uppercase());
            upper = false;
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// handler
// ---------------------------------------------------------------------------

const HANDLER_HEAD: &str = r#"//! {{LABEL}}管理（{{MARK}}，按需调整）。
//!
//! 一个业务模块 = 1 个新文件 + 4 处插入。本文件是新文件；其余四处的待应用片段与
//! 插入位置见片段包里的 STEPS.md，应用后用 `dtframe_validate` 校验。

use crate::web::*;
use dtdb::Database;
use dthttp::{Request, Response};
{{VALIDATE_IMPORT}}use serde_json::{json, Value};
use std::sync::Arc;

/// 业务表名。
const TABLE: &str = "{{TABLE}}";

/// 表头排序白名单：前端透传 orderBy，只放行这些列。
const SORTABLE: &[&str] = &[{{SORTABLE}}];

/// GET {{ROUTE}}/list — 分页列表。
pub fn list(db: &Arc<Database>, req: &Request) -> Response {
    let (page, size) = page_of(req);
    let mut m = m(db, TABLE).order_by("id DESC");
    if let Some(ord) = order_of(req, SORTABLE) {
        m = m.order_by(&ord);
    }
{{FILTERS}}    // 记录规则：按角色做行级过滤（sys_record_rule）。
    if let Some(w) = crate::system::record_rule::apply_rules(db, req, TABLE, "read") {
        m = m.where_(&w, &[]);
    }
    let total = m.clone().count().unwrap_or(0);
    let rows = m.page(page, size).all().unwrap_or_default();
    table_data(total, rows_json(&rows, &[]))
}

/// GET {{ROUTE}}/:id — 详情。
pub fn get_one(db: &Arc<Database>, req: &Request) -> Response {
    let mut m = m(db, TABLE).where_eq("id", qi(req, "id"));
    if let Some(w) = crate::system::record_rule::apply_rules(db, req, TABLE, "read") {
        m = m.where_(&w, &[]);
    }
    match m.one().unwrap_or(None) {
        Some(row) => ok_data(row_json(&row, &[])),
        None => fail("{{LABEL}}不存在"),
    }
}

"#;

// 过滤变量统一加 `f_` 前缀：字段名可能与 handler 里的局部变量（m/db/req/body…）撞名。
const FILTER_LIKE: &str = r#"    let f_{{F}} = q(req, "{{F}}");
    if !f_{{F}}.is_empty() {
        m = m.where_like("{{F}}", &format!("%{}%", f_{{F}}));
    }
"#;

const FILTER_EXACT: &str = r#"    let f_{{F}} = q(req, "{{F}}");
    if !f_{{F}}.is_empty() {
        m = m.where_eq("{{F}}", {{VALUE}});
    }
"#;

const FORM_DECL: &str = r#"/// 写操作入参校验：规则串替代手写 if 分支。
#[derive(serde::Serialize, dtvalid::Validate)]
struct FormReq {
{{FORM_FIELDS}}}

"#;

const FORM_FIELD: &str = r#"    #[validate(field = "{{RULE}}", alias = "{{ALIAS}}")]
    {{F}}: String,
"#;

const VALIDATE_BLOCK: &str = r#"    let form = FormReq {
{{FORM_BUILD}}    };
    if let Some(e) = form.validate().err() {
        return fail(&e.to_string());
    }
"#;

const ADD: &str = r#"/// POST {{ROUTE}} — 新增。
pub fn add(db: &Arc<Database>, req: &Request) -> Response {
    let body = body_json(req);
{{VALIDATE}}    let new_id = match m(db, TABLE).data(form_data(&body, req, false)).insert() {
        Ok(r) => r.last_insert_id,
        Err(e) => return fail(&format!("新增{{LABEL}}失败: {}", e)),
    };
    // Chatter：新增动态。
    if new_id > 0 {
        crate::chatter::append(db, TABLE, new_id, &req.param("user_name"), "新增{{LABEL}}");
    }
    crate::ws::broadcast_notice(&format!("新增{{LABEL}}(by {})", req.param("user_name")));
    ok()
}

"#;

const EDIT: &str = r#"/// PUT {{ROUTE}} — 修改。
pub fn edit(db: &Arc<Database>, req: &Request) -> Response {
    let body = body_json(req);
    // 前端隐藏域把 id 当字符串回传，数字或字符串都要认。
    let id = dtconv::to_i64(&body["id"]);
    if id == 0 {
        return fail("{{LABEL}}不存在");
    }
{{VALIDATE}}    // 记录规则：不可读即不可改（读、写规则都须满足）。
    let mut scope = m(db, TABLE).where_eq("id", id);
    for perm in ["read", "write"] {
        if let Some(w) = crate::system::record_rule::apply_rules(db, req, TABLE, perm) {
            scope = scope.where_(&w, &[]);
        }
    }
    let in_scope = match scope.count() {
        Ok(n) => n,
        Err(e) => return fail(&format!("修改{{LABEL}}失败: {}", e)),
    };
    if in_scope == 0 {
        return fail("没有修改该{{LABEL}}的权限(记录规则)，或记录不存在");
    }
    // 不看 rows_affected：MySQL 在值未变化时报 0，不能据此判定记录不存在。
    if let Err(e) = m(db, TABLE)
        .where_eq("id", id)
        .data(form_data(&body, req, true))
        .update()
    {
        return fail(&format!("修改{{LABEL}}失败: {}", e));
    }
    crate::chatter::append(db, TABLE, id, &req.param("user_name"), "修改{{LABEL}}");
    ok()
}

"#;

const DELETE: &str = r#"/// DELETE {{ROUTE}}/:id — 批量删除（逗号分隔）。
pub fn delete(db: &Arc<Database>, req: &Request) -> Response {
    let ids = ids_of(req, "id");
    if ids.is_empty() {
        return fail("请选择要删除的{{LABEL}}");
    }
    let placeholders = vec!["?"; ids.len()].join(",");
    let args: Vec<Value> = ids.iter().map(|i| json!(i)).collect();
    let mut dm = m(db, TABLE).where_(&format!("id IN ({placeholders})"), &args);
    if let Some(w) = crate::system::record_rule::apply_rules(db, req, TABLE, "delete") {
        dm = dm.where_(&w, &[]);
    }
    let deleted = match dm.delete() {
        Ok(r) => r.rows_affected,
        Err(e) => return fail(&format!("删除{{LABEL}}失败: {}", e)),
    };
    if deleted > 0 {
        // 记录已删，挂表级动态（record_id 0）。
        crate::chatter::append(db, TABLE, 0, &req.param("user_name"), &format!("删除 {deleted} 条{{LABEL}}"));
    }
    crate::ws::broadcast_notice(&format!("删除 {deleted} 条{{LABEL}}(by {})", req.param("user_name")));
    ok()
}

"#;

const EXPORT: &str = r#"/// POST {{ROUTE}}/export — CSV 导出。
pub fn export(db: &Arc<Database>, _req: &Request) -> Response {
    let rows = m(db, TABLE).order_by("id DESC").all().unwrap_or_default();
    let data: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            vec![
                r.get_string("id"),
{{EXPORT_CELLS}}            ]
        })
        .collect();
    csv_response(
        &format!("{{NAME}}_{}.csv", dttime::Time::now().format("YmdHis")),
        &[
            "编号",
{{EXPORT_HEADER}}        ],
        &data,
    )
}
"#;

const FORM_DATA: &str = r#"
/// 入参 → 写库字段。键用 camelCase：`m()` 已开 camel_cols，自动映射到 snake_case 列。
/// 没有业务字段时 body 用不上，参数名带下划线避免未使用告警（dt_frame 保持零警告）。
fn form_data({{BODY_PARAM}}: &Value, req: &Request, updating: bool) -> Value {
    let mut data = json!({
{{DATA_FIELDS}}    });
    let (by, at) = if updating {
        ("updateBy", "updateTime")
    } else {
        ("createBy", "createTime")
    };
    data[by] = json!(req.param("user_name"));
    data[at] = json!(now_str());
    data
}
"#;

/// dtvalid 规则串；`None` 表示该字段无需校验。空值会自动跳过非 required 规则。
fn validation_rule(f: &ResolvedField) -> Option<String> {
    let required = if f.required { "required|" } else { "" };
    match f.kind {
        FieldKind::String => Some(format!("{required}max-length:{}", f.max_length)),
        FieldKind::Text | FieldKind::Bool | FieldKind::Datetime => {
            f.required.then(|| "required".to_string())
        }
        FieldKind::Integer => Some(format!("{required}integer")),
        FieldKind::Decimal => Some(format!("{required}float")),
        FieldKind::Date => Some(format!("{required}date")),
    }
}

/// 列表过滤：短文本模糊匹配，其余精确匹配（数值/布尔先解析成数值再比较）。
fn filters(p: &Plan) -> String {
    let mut out = String::new();
    let like: Vec<&ResolvedField> = p
        .fields
        .iter()
        .filter(|f| f.kind == FieldKind::String)
        .collect();
    let exact: Vec<&ResolvedField> = p
        .fields
        .iter()
        .filter(|f| f.kind != FieldKind::String && f.kind != FieldKind::Text)
        .collect();
    if like.is_empty() && exact.is_empty() {
        return out;
    }
    out.push_str("    // 短文本模糊匹配，其余精确匹配。\n");
    for f in like {
        out.push_str(&fill(FILTER_LIKE, &[("F", f.name.as_str())]));
    }
    for f in exact {
        let value = match f.kind {
            FieldKind::Integer | FieldKind::Bool => {
                format!("f_{}.parse::<i64>().unwrap_or_default()", f.name)
            }
            FieldKind::Decimal => format!("f_{}.parse::<f64>().unwrap_or_default()", f.name),
            _ => format!("f_{}", f.name),
        };
        out.push_str(&fill(
            FILTER_EXACT,
            &[("F", f.name.as_str()), ("VALUE", value.as_str())],
        ));
    }
    out
}

/// 是否有字段需要校验（决定要不要 `FormReq` 与 `Validate` 导入）。
fn has_rules(p: &Plan) -> bool {
    p.fields.iter().any(|f| validation_rule(f).is_some())
}

/// 校验结构体声明；没有字段需要校验时返回空串。
fn form_decl(p: &Plan) -> String {
    let mut fields = String::new();
    for f in &p.fields {
        if let Some(rule) = validation_rule(f) {
            let alias = rust_str(&f.label);
            fields.push_str(&fill(
                FORM_FIELD,
                &[
                    ("RULE", rule.as_str()),
                    ("ALIAS", alias.as_str()),
                    ("F", f.name.as_str()),
                ],
            ));
        }
    }
    if fields.is_empty() {
        return String::new();
    }
    fill(FORM_DECL, &[("FORM_FIELDS", fields.as_str())])
}

/// `let form = FormReq { .. };` 到 `validate()` 的整段；无校验结构体时为空。
fn validate_block(p: &Plan) -> String {
    let mut build = String::new();
    for f in &p.fields {
        if validation_rule(f).is_some() {
            build.push_str(&form_build_line(f));
        }
    }
    if build.is_empty() {
        return String::new();
    }
    fill(VALIDATE_BLOCK, &[("FORM_BUILD", build.as_str())])
}

/// 校验结构体的字段取值：一律收敛成 `String`，交给规则串判断。
fn form_build_line(f: &ResolvedField) -> String {
    let template = if matches!(f.kind, FieldKind::String | FieldKind::Text) {
        r#"        {{F}}: body["{{CAMEL}}"].as_str().unwrap_or("").trim().to_string(),
"#
    } else {
        r#"        {{F}}: dtconv::to_string(&body["{{CAMEL}}"]),
"#
    };
    fill(
        template,
        &[("F", f.name.as_str()), ("CAMEL", camel(&f.name).as_str())],
    )
}

/// 写库字段行（不含审计列）。
fn data_field(f: &ResolvedField) -> String {
    let value = match f.kind {
        FieldKind::String | FieldKind::Text => {
            r#"body["{{CAMEL}}"].as_str().unwrap_or("").trim()"#.to_string()
        }
        FieldKind::Integer => r#"dtconv::to_i64(&body["{{CAMEL}}"])"#.to_string(),
        FieldKind::Decimal => r#"dtconv::to_f64(&body["{{CAMEL}}"])"#.to_string(),
        FieldKind::Bool => r#"i64::from(dtconv::to_bool(&body["{{CAMEL}}"]))"#.to_string(),
        FieldKind::Date | FieldKind::Datetime => {
            r#"dtconv::to_string(&body["{{CAMEL}}"])"#.to_string()
        }
    };
    let key = camel(&f.name);
    let value = fill(&value, &[("CAMEL", key.as_str())]);
    format!("        \"{key}\": {value},\n")
}

/// handler 源文件全文。
pub(crate) fn handler(p: &Plan) -> String {
    let label = rust_str(&p.label);
    let route = p.route_base();
    let sortable = std::iter::once("id".to_string())
        .chain(
            p.fields
                .iter()
                .filter(|f| f.kind != FieldKind::Text)
                .map(|f| f.name.clone()),
        )
        .chain(std::iter::once("create_time".to_string()))
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let validate_import = if has_rules(p) {
        "use dtvalid::Validate as _;\n"
    } else {
        ""
    };
    let filters = filters(p);
    let validate = validate_block(p);

    let mut out = fill(
        HANDLER_HEAD,
        &[
            ("LABEL", label.as_str()),
            ("MARK", SCAFFOLD_MARK),
            ("VALIDATE_IMPORT", validate_import),
            ("TABLE", p.module.as_str()),
            ("SORTABLE", sortable.as_str()),
            ("ROUTE", route.as_str()),
            ("FILTERS", filters.as_str()),
        ],
    );
    out.push_str(&form_decl(p));
    for template in [ADD, EDIT] {
        out.push_str(&fill(
            template,
            &[
                ("ROUTE", route.as_str()),
                ("LABEL", label.as_str()),
                ("VALIDATE", validate.as_str()),
            ],
        ));
    }
    out.push_str(&fill(
        DELETE,
        &[("ROUTE", route.as_str()), ("LABEL", label.as_str())],
    ));
    if p.with_export {
        // 竖排并留尾逗号：rustfmt 会保持竖排，列多时也不会被折成一长行。
        let cells: String = p
            .fields
            .iter()
            .map(|f| format!("                r.get_string(\"{}\"),\n", f.name))
            .collect();
        let header: String = p
            .fields
            .iter()
            .map(|f| format!("            \"{}\",\n", rust_str(&f.label)))
            .collect();
        out.push_str(&fill(
            EXPORT,
            &[
                ("ROUTE", route.as_str()),
                ("EXPORT_CELLS", cells.as_str()),
                ("NAME", p.name.as_str()),
                ("EXPORT_HEADER", header.as_str()),
            ],
        ));
    }
    let data_fields: String = p.fields.iter().map(data_field).collect();
    out.push_str(&fill(
        FORM_DATA,
        &[
            ("DATA_FIELDS", data_fields.as_str()),
            (
                "BODY_PARAM",
                if p.fields.is_empty() { "_body" } else { "body" },
            ),
        ],
    ));
    out
}

/// Rust 字符串字面量内容（不含首尾引号）。
fn rust_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// JS 单引号字符串内容（不含首尾引号）。
fn js_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "\\'")
}

/// SQL 字面量内容（不含首尾引号）。
fn sql_str(s: &str) -> String {
    s.replace('\'', "''")
}

// ---------------------------------------------------------------------------
// 路由 / 页面 / SQL / 插入说明
// ---------------------------------------------------------------------------

const ROUTE: &str = r#"        let db0 = db.clone();
        server.{{METHOD}}("{{PATH}}", guard("{{PERM}}", move |req, _n| {
            let db = db0.clone();
            async move { crate::{{MODULE}}::{{HANDLER}}(&db, &req) }
        }));
"#;

/// `app.rs` 的 `AdminApp::server()` 里要插入的路由块。
///
/// 顺序即注册顺序：`/list`、`/export` 这类具体路径排在 `/:id` 之前（dt_frame 的路由
/// 规则）。闭包里写全路径 `crate::模块::函数`，`app.rs` 就不必再加 `use`。
pub(crate) fn routes(p: &Plan) -> String {
    let prefix = p.perms_prefix();
    let mut rows: Vec<(&str, &str, &str, &str)> = vec![("get", "/list", "list", "list")];
    if p.with_export {
        rows.push(("post", "/export", "export", "export"));
    }
    rows.push(("get", "/:id", "query", "get_one"));
    rows.push(("post", "", "add", "add"));
    rows.push(("put", "", "edit", "edit"));
    rows.push(("delete", "/:id", "remove", "delete"));

    let mut out = format!("        // ---------- 业务：{} ----------\n", p.label);
    for (method, suffix, action, handler) in rows {
        let path = format!("{}{suffix}", p.route_base());
        let perm = format!("{prefix}:{action}");
        out.push_str(&fill(
            ROUTE,
            &[
                ("METHOD", method),
                ("PATH", path.as_str()),
                ("PERM", perm.as_str()),
                ("MODULE", p.module.as_str()),
                ("HANDLER", handler),
            ],
        ));
    }
    out
}

/// `makeCrud` 表单项。键用 camelCase：接口返回的行已由 `rows_json` 转成 camelCase。
fn form_control(f: &ResolvedField) -> String {
    let key = camel(&f.name);
    let title = js_str(&f.label);
    let required = if f.required { ", required: true" } else { "" };
    match f.kind {
        FieldKind::String => format!("    {{ k: '{key}', t: '{title}'{required} }},\n"),
        FieldKind::Text => {
            format!("    {{ k: '{key}', t: '{title}', type: 'textarea', full: true }},\n")
        }
        FieldKind::Integer | FieldKind::Decimal => {
            format!("    {{ k: '{key}', t: '{title}', type: 'number'{required} }},\n")
        }
        FieldKind::Bool => format!(
            "    {{ k: '{key}', t: '{title}', type: 'select', \
             options: [{{ v: '0', t: '否' }}, {{ v: '1', t: '是' }}], def: '0' }},\n"
        ),
        FieldKind::Date => {
            format!("    {{ k: '{key}', t: '{title}', type: 'date'{required} }},\n")
        }
        FieldKind::Datetime => format!("    {{ k: '{key}', t: '{title}'{required} }},\n"),
    }
}

/// `static/app.js` 里要插入的页面配置。
pub(crate) fn page(p: &Plan) -> String {
    let label = js_str(&p.label);
    let api = p.route_base();
    let perms = p.perms_prefix();
    let mut out = format!("// {}（{SCAFFOLD_MARK}，按需调整）\n", p.label);
    out.push_str(&format!("PAGES['{}'] = makeCrud({{\n", p.component()));
    out.push_str(&format!(
        "  title: '{label}', api: '{api}', idKey: 'id', perms: '{perms}',\n"
    ));
    if p.with_export {
        out.push_str(&format!("  export: '{api}/export',\n"));
    }
    let search: String = p
        .fields
        .iter()
        .filter(|f| f.kind == FieldKind::String)
        .map(|f| format!("    {{ k: '{}', t: '{}' }},\n", f.name, js_str(&f.label)))
        .collect();
    if !search.is_empty() {
        out.push_str("  search: [\n");
        out.push_str(&search);
        out.push_str("  ],\n");
    }
    out.push_str("  columns: [\n    { k: 'id', t: '编号' },\n");
    // 长文本不进列表列（一行放不下；参考实现的客户页也不列备注）。
    for f in p.fields.iter().filter(|f| f.kind != FieldKind::Text) {
        let key = camel(&f.name);
        let title = js_str(&f.label);
        // 布尔列存的是 0/1，直接显示不友好。
        let fmt = if f.kind == FieldKind::Bool {
            format!(", fmt: r => r.{key} ? '是' : '否'")
        } else {
            String::new()
        };
        out.push_str(&format!("    {{ k: '{key}', t: '{title}'{fmt} }},\n"));
    }
    out.push_str("    { k: 'createTime', t: '创建时间' },\n  ],\n");
    out.push_str("  form: [\n    { k: 'id', type: 'hidden' },\n");
    for f in &p.fields {
        out.push_str(&form_control(f));
    }
    out.push_str("  ],\n});\n");
    out
}

/// 一行菜单种子。
struct MenuRow {
    id: u32,
    name: String,
    parent: u32,
    order: u32,
    kind: &'static str,
    path: String,
    component: String,
    perms: String,
    remark: String,
}

/// 目录 `C`（页面）+ 按钮级 `F`（与 `guard(...)` 的权限一一对应）。
fn menu_rows(p: &Plan) -> Vec<MenuRow> {
    let [menu, query, add, edit, remove, export] = p.menu_ids;
    let label = sql_str(&p.label);
    let prefix = p.perms_prefix();
    let mut rows = vec![MenuRow {
        id: menu,
        name: label.clone(),
        parent: p.menu_parent_id,
        order: 10,
        kind: "C",
        path: p.name.clone(),
        component: p.component(),
        perms: format!("{prefix}:list"),
        remark: format!("{label}菜单"),
    }];
    let button = |id: u32, order: u32, name: &str, action: &str| MenuRow {
        id,
        name: format!("{label}{name}"),
        parent: menu,
        order,
        kind: "F",
        path: String::new(),
        component: String::new(),
        perms: format!("{prefix}:{action}"),
        remark: String::new(),
    };
    rows.push(button(query, 1, "查询", "query"));
    rows.push(button(add, 2, "新增", "add"));
    rows.push(button(edit, 3, "修改", "edit"));
    rows.push(button(remove, 4, "删除", "remove"));
    if p.with_export {
        rows.push(button(export, 5, "导出", "export"));
    }
    rows
}

/// 一个方言的“建表 + 菜单种子”片段。
pub(crate) fn sql(p: &Plan, d: Dialect) -> String {
    let mut columns = vec![format!("    id {}", d.id_column())];
    columns.extend(p.fields.iter().map(|f| d.column(f)));
    for (name, ty) in d.audit_columns() {
        columns.push(format!("    {name} {ty}"));
    }
    let file = d.file();
    let mut out = format!(
        "-- ===== 建表段：贴到 {file} 的 DDL 段末尾（切分标记行之前）=====\n\
         -- 切分按标记行首词首次出现定位（见 src/app.rs 的 split_ddl_seeds）：标记行之前每次启动执行，之后只在空库执行。\n\
         -- 注意：本注释刻意不含切分标记词本身——标记行之前的文本里出现它会把切分点拉到此处。\n\
         CREATE TABLE IF NOT EXISTS {} (\n{}\n);\n\n\
         -- ===== 种子段：贴到 {file} 的种子区末尾 =====\n",
        p.module,
        columns.join(",\n"),
    );
    let (insert, suffix) = d.seed_affixes();
    for row in menu_rows(p) {
        out.push_str(&format!(
            "{insert} INTO sys_menu VALUES ({}, '{}', {}, {}, '{}', '{}', '', '', '1', '0', '{}', '0', '0', '{}', '#', 'admin', '2024-01-01 00:00:00', '', NULL, '{}'){suffix};\n",
            row.id, row.name, row.parent, row.order, row.path, row.component, row.kind, row.perms, row.remark
        ));
    }
    out
}

/// SQL 片段的文件名（三个方言各一份）。
pub(crate) fn sql_snippet_file(d: Dialect) -> String {
    format!("sql_{}.txt", d.file())
}

const STEPS: &str = r#"# 应用片段：{{MODULE}}

handler 已写入 `{{HANDLER}}`（新文件）。下面每一处都是对现有文件的插入，全部贴完后运行 `dtframe_validate(action="check")`。

| 片段 | 目标文件 | 插入位置 |
|---|---|---|
| `lib_rs.txt` | `crates/dtadmin/src/lib.rs` | `pub mod` 声明区，按字母序（紧挨 `business_customer` 之后） |
| `app_rs.txt` | `crates/dtadmin/src/app.rs` | `AdminApp::server()` 内，现有业务路由区块之后。片段内已按“具体路径在前、`:id` 在后”排好，整块贴入即可 |
| `app_js.txt` | `crates/dtadmin/static/app.js` | 其他 `PAGES[...] = makeCrud({...})` 之后 |
| `{{SQLITE}}` | `crates/dtadmin/sql/init.sql` | 建表段贴到“种子数据”标记**之前**；种子段贴到文件末尾 |
| `{{MYSQL}}` | `crates/dtadmin/sql/init.mysql.sql` | 同上 |
| `{{POSTGRES}}` | `crates/dtadmin/sql/init.postgres.sql` | 同上 |

## 容易出错的地方

- 建表 DDL 放到“种子数据”标记之后，就只会在空库执行，存量库永远没有这张表。
- 三套 SQL 必须同步修改。PostgreSQL 的种子用 `ON CONFLICT DO NOTHING`；文件里少数历史行写的是 `INSERT IGNORE`，不要照抄。
- 菜单 id 用了 {{MENU_FIRST}} 起，与现有种子冲突时换一个起始号（`menu_id_start`）重新生成。
- 新菜单默认只对超管可见（`*:*:*`）；其他角色在“角色管理”里勾选授权。
- 改完 `static/*` 必须重启联调服务（编译期嵌入，运行中的服务不会感知）。
"#;

/// 片段包里的 `STEPS.md`：每条片段贴到哪个文件、贴在什么位置。
pub(crate) fn steps(p: &Plan, handler_rel: &str) -> String {
    let menu_first = p.menu_ids[0].to_string();
    fill(
        STEPS,
        &[
            ("MODULE", p.module.as_str()),
            ("HANDLER", handler_rel),
            ("SQLITE", &sql_snippet_file(Dialect::Sqlite)),
            ("MYSQL", &sql_snippet_file(Dialect::MySql)),
            ("POSTGRES", &sql_snippet_file(Dialect::Postgres)),
            ("MENU_FIRST", menu_first.as_str()),
        ],
    )
}
