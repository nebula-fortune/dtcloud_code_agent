//! 脚手架单测：模板逐段断言，并在临时工作区检出里端到端生成一遍。

use super::templates::Dialect;
use super::*;
use crate::dtframe::modules::parse_routes;
use std::path::Path;
use tempfile::TempDir;

fn field(name: &str, kind: &str) -> FieldSpec {
    FieldSpec {
        name: name.to_string(),
        label: None,
        kind: kind.to_string(),
        required: false,
        max_length: None,
        unique: false,
    }
}

fn labelled(name: &str, kind: &str, label: &str) -> FieldSpec {
    let mut f = field(name, kind);
    f.label = Some(label.to_string());
    f
}

/// 覆盖全部七种字段类型的入参。
fn sample_spec() -> ScaffoldSpec {
    let mut code = field("code", "string");
    code.label = Some("订单编号".into());
    code.required = true;
    code.max_length = Some(64);
    code.unique = true;
    let mut quantity = labelled("quantity", "integer", "数量");
    quantity.required = true;
    let fields = vec![
        code,
        field("remark", "text"),
        labelled("amount", "decimal", "金额"),
        labelled("done", "bool", "是否完成"),
        labelled("due_date", "date", "截止日期"),
        quantity,
    ];
    ScaffoldSpec {
        name: "purchase_order".to_string(),
        label: "采购  订单\n".to_string(),
        group: None,
        fields,
        menu_id_start: Some(2000),
        menu_parent_id: None,
        with_export: None,
    }
}

fn sample_plan() -> Plan {
    Plan::resolve(&sample_spec(), 2000).unwrap()
}

fn resolve_err(spec: &ScaffoldSpec) -> ScaffoldError {
    Plan::resolve(spec, 2000).unwrap_err()
}

#[test]
fn resolve_applies_defaults_and_derives_names() {
    let plan = sample_plan();
    assert_eq!(plan.module, "business_purchase_order");
    assert_eq!(plan.group, "business");
    // 控制字符去掉、连续空白折叠。
    assert_eq!(plan.label, "采购 订单");
    // 没给显示名的字段用列名。
    assert_eq!(plan.fields[1].label, "remark");
    assert_eq!(plan.fields[0].max_length, 64);
    assert_eq!(plan.fields[1].max_length, 255);
    assert_eq!(plan.route_base(), "/business/purchase_order");
    assert_eq!(plan.perms_prefix(), "business:purchase_order");
    assert_eq!(plan.component(), "business/purchase_order/index");
    assert_eq!(plan.menu_ids, [2000, 2001, 2002, 2003, 2004, 2005]);
    assert_eq!(plan.menu_parent_id, 4);
    assert!(plan.with_export);
}

#[test]
fn resolve_rejects_bad_input() {
    let mut spec = sample_spec();
    spec.name = "Purchase-Order".to_string();
    assert!(matches!(resolve_err(&spec), ScaffoldError::Invalid(ref m) if m.contains("name")));

    // 关键字既不能做 Rust 标识符也不宜做列名。
    spec.name = "type".to_string();
    assert!(matches!(resolve_err(&spec), ScaffoldError::Invalid(_)));
    spec.name = "purchase_order".to_string();

    let mut reserved = sample_spec();
    reserved.fields = vec![field("id", "string")];
    assert!(
        matches!(resolve_err(&reserved), ScaffoldError::Invalid(ref m) if m.contains("固定生成"))
    );

    let mut unknown = sample_spec();
    unknown.fields[2].kind = "money".to_string();
    assert!(
        matches!(resolve_err(&unknown), ScaffoldError::Invalid(ref m) if m.contains("type 'money'"))
    );

    let mut dup = sample_spec();
    dup.fields.push(field("done", "bool"));
    assert!(matches!(resolve_err(&dup), ScaffoldError::Invalid(ref m) if m.contains("重复")));

    let mut too_long = sample_spec();
    too_long.fields[0].max_length = Some(0);
    assert!(
        matches!(resolve_err(&too_long), ScaffoldError::Invalid(ref m) if m.contains("max_length"))
    );

    let mut bad_group = sample_spec();
    bad_group.group = Some("Business".to_string());
    assert!(
        matches!(resolve_err(&bad_group), ScaffoldError::Invalid(ref m) if m.contains("group"))
    );
}

#[test]
fn handler_follows_dtadmin_idioms() {
    let src = templates::handler(&sample_plan());
    assert!(src.starts_with("//! 采购 订单管理（由 dtframe_scaffold 生成"));
    for expected in [
        "use crate::web::*;",
        "use dtvalid::Validate as _;",
        r#"const TABLE: &str = "business_purchase_order";"#,
        r#"const SORTABLE: &[&str] = &["id", "code", "amount", "done", "due_date", "quantity", "create_time"];"#,
        r#"#[validate(field = "required|max-length:64", alias = "订单编号")]"#,
        r#"#[validate(field = "required|integer", alias = "数量")]"#,
        r#"#[validate(field = "float", alias = "金额")]"#,
        r#"#[validate(field = "date", alias = "截止日期")]"#,
        "m(db, TABLE)",
        "crate::system::record_rule::apply_rules(db, req, TABLE, \"read\")",
        "m = m.where_like(\"code\", &format!(\"%{}%\", f_code));",
        "m = m.where_eq(\"done\", f_done.parse::<i64>().unwrap_or_default());",
        r#"quantity: dtconv::to_string(&body["quantity"]),"#,
        r#""dueDate": dtconv::to_string(&body["dueDate"]),"#,
        r#""done": i64::from(dtconv::to_bool(&body["done"])),"#,
        r#"let id = dtconv::to_i64(&body["id"]);"#,
        "crate::chatter::append(",
        "crate::ws::broadcast_notice(",
        "pub fn export(",
        "csv_response(",
    ] {
        assert!(src.contains(expected), "handler missing {expected:?}");
    }
    // 生成的代码里不留 unwrap/expect：dt_frame 是零警告、禁 unwrap 的仓库。
    assert!(!src.contains(".unwrap()") && !src.contains(".expect("));
}

#[test]
fn handler_drops_validation_and_export_when_not_needed() {
    let mut spec = sample_spec();
    spec.fields = vec![field("remark", "text"), field("done", "bool")];
    spec.with_export = Some(false);
    let src = templates::handler(&sample_plan_of(&spec));
    assert!(!src.contains("FormReq"));
    assert!(!src.contains("dtvalid"));
    assert!(!src.contains("pub fn export"));
    assert!(!src.contains("f_remark"), "长文本不参与列表过滤");
    assert!(src.contains("pub fn list") && src.contains("pub fn delete"));
}

fn sample_plan_of(spec: &ScaffoldSpec) -> Plan {
    Plan::resolve(spec, 2000).unwrap()
}

#[test]
fn routes_put_concrete_paths_before_param_routes() {
    let text = templates::routes(&sample_plan());
    let at = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("missing {needle}"))
    };
    assert!(at("\"/business/purchase_order/list\"") < at("\"/business/purchase_order/:id\""));
    assert!(at("\"/business/purchase_order/export\"") < at("\"/business/purchase_order/:id\""));
    assert!(text.contains("// ---------- 业务：采购 订单 ----------"));

    // 生成的路由块能被模块索引原样解析回去。
    let parsed = parse_routes(&text);
    assert_eq!(parsed.len(), 6);
    assert_eq!(parsed[0].method, "GET");
    assert_eq!(
        parsed[0].perm.as_deref(),
        Some("business:purchase_order:list")
    );
    assert_eq!(
        parsed[0].handler.as_deref(),
        Some("business_purchase_order::list")
    );
    assert_eq!(parsed[2].path, "/business/purchase_order/:id");
    assert_eq!(
        parsed[2].perm.as_deref(),
        Some("business:purchase_order:query")
    );
    assert_eq!(parsed[5].method, "DELETE");
    assert_eq!(
        parsed[5].perm.as_deref(),
        Some("business:purchase_order:remove")
    );
}

#[test]
fn page_uses_camel_case_keys_and_friendly_bool_control() {
    let js = templates::page(&sample_plan());
    for expected in [
        "PAGES['business/purchase_order/index'] = makeCrud({",
        "title: '采购 订单', api: '/business/purchase_order', idKey: 'id', perms: 'business:purchase_order',",
        "export: '/business/purchase_order/export',",
        "{ k: 'code', t: '订单编号' },",        // 搜索框
        "{ k: 'dueDate', t: '截止日期', type: 'date' },",
        "{ k: 'done', t: '是否完成', fmt: r => r.done ? '是' : '否' },",
        "options: [{ v: '0', t: '否' }, { v: '1', t: '是' }], def: '0' }",
        "{ k: 'id', type: 'hidden' },",
    ] {
        assert!(js.contains(expected), "page missing {expected:?}");
    }
    // 长文本不进搜索框与列，只以多行文本控件出现在表单里。
    assert!(!js.contains("{ k: 'remark', t: 'remark' },"));
    assert!(js.contains("{ k: 'remark', t: 'remark', type: 'textarea', full: true }"));
}

#[test]
fn sql_matches_each_dialect() {
    let plan = sample_plan();
    let sqlite = templates::sql(&plan, Dialect::Sqlite);
    for expected in [
        "CREATE TABLE IF NOT EXISTS business_purchase_order (",
        "    id INTEGER PRIMARY KEY AUTOINCREMENT,",
        "    code TEXT NOT NULL UNIQUE DEFAULT NULL,",
        "    remark TEXT DEFAULT '',",
        "    amount REAL DEFAULT 0,",
        "    done INTEGER DEFAULT 0,",
        "    due_date TEXT DEFAULT '',",
        "    create_time TEXT DEFAULT NULL",
        "INSERT OR IGNORE INTO sys_menu VALUES (2000, '采购 订单', 4, 10, 'purchase_order', 'business/purchase_order/index', '', '', '1', '0', 'C', '0', '0', 'business:purchase_order:list', '#', 'admin', '2024-01-01 00:00:00', '', NULL, '采购 订单菜单');",
        "INSERT OR IGNORE INTO sys_menu VALUES (2001, '采购 订单查询', 2000, 1, '', '', '', '', '1', '0', 'F', '0', '0', 'business:purchase_order:query', '#', 'admin', '2024-01-01 00:00:00', '', NULL, '');",
    ] {
        assert!(
            sqlite.contains(expected),
            "sqlite missing {expected:?} in\n{sqlite}"
        );
    }
    // 片段贴在切分标记行之前，注释里不得含标记词本身——切分按首次出现定位，
    // 出现会把切分点拉到片段注释处，真实的 DDL 段会被挤进“仅空库执行”段。
    assert!(!sqlite.contains("种子数据"));
    assert!(sqlite.contains("之前") && sqlite.contains("split_ddl_seeds"));

    let mysql = templates::sql(&plan, Dialect::MySql);
    for expected in [
        "INT AUTO_INCREMENT PRIMARY KEY",
        "code VARCHAR(64) NOT NULL UNIQUE DEFAULT NULL",
        "amount DECIMAL(18,2) DEFAULT 0",
        "done TINYINT DEFAULT 0",
        "due_date VARCHAR(10) DEFAULT ''",
        "create_by VARCHAR(64) DEFAULT ''",
        "INSERT IGNORE INTO sys_menu",
    ] {
        assert!(mysql.contains(expected), "mysql missing {expected:?}");
    }

    let postgres = templates::sql(&plan, Dialect::Postgres);
    for expected in [
        "SERIAL PRIMARY KEY",
        "amount NUMERIC(18,2) DEFAULT 0",
        "done SMALLINT DEFAULT 0",
        "INSERT INTO sys_menu",
        "NULL, '采购 订单菜单') ON CONFLICT DO NOTHING;",
    ] {
        assert!(postgres.contains(expected), "postgres missing {expected:?}");
    }
    // PostgreSQL 不认 INSERT IGNORE。
    assert!(!postgres.contains("INSERT IGNORE"));
}

#[test]
fn steps_name_every_insertion_site() {
    let steps = templates::steps(
        &sample_plan(),
        "crates/dtadmin/src/business_purchase_order.rs",
    );
    for expected in [
        "`lib_rs.txt`",
        "`app_rs.txt`",
        "`app_js.txt`",
        "`sql_init.sql.txt`",
        "`sql_init.mysql.sql.txt`",
        "`sql_init.postgres.sql.txt`",
        "标记**之前**",
        "菜单 id 用了 2000 起",
    ] {
        assert!(steps.contains(expected), "steps missing {expected:?}");
    }
}

fn checkout(root: &Path) -> DtFrameWorkspace {
    DtFrameWorkspace {
        root: root.to_path_buf(),
        version: None,
        dtadmin_dir: Some(root.join("crates").join("dtadmin")),
    }
}

fn write(path: &Path, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// 形似 dt_frame 的最小检出：lib.rs / app.rs 在，三套 SQL 里菜单 id 用到 1055。
fn fake_checkout() -> (TempDir, DtFrameWorkspace) {
    let tmp = TempDir::new().unwrap();
    let ws = checkout(tmp.path());
    let src = tmp.path().join("crates/dtadmin/src");
    write(&src.join("lib.rs"), "pub mod business_customer;\n");
    write(&src.join("app.rs"), "");
    for file in ["init.sql", "init.mysql.sql", "init.postgres.sql"] {
        write(
            &tmp.path().join("crates/dtadmin/sql").join(file),
            "-- ============================ 种子数据 ============================\n\
             INSERT OR IGNORE INTO sys_menu VALUES (1055, '客户导出', 117, 5, '', '', '', '', '1', '0', 'F', '0', '0', 'business:customer:export', '#', 'admin', '2024-01-01 00:00:00', '', NULL, '');\n",
        );
    }
    (tmp, ws)
}

#[test]
fn generate_at_writes_handler_and_snippets_and_picks_free_menu_ids() {
    let (tmp, ws) = fake_checkout();
    let snippets = tmp.path().join("snippets");
    let mut spec = sample_spec();
    spec.menu_id_start = None;

    let out = generate_at(&ws, &spec, &snippets).unwrap();

    assert_eq!(out.module, "business_purchase_order");
    let handler = tmp
        .path()
        .join("crates")
        .join("dtadmin")
        .join("src")
        .join("business_purchase_order.rs");
    assert_eq!(out.handler_path, handler.display().to_string());
    let handler_src = std::fs::read_to_string(&handler).unwrap();
    assert!(handler_src.starts_with("//! 采购 订单管理"));

    assert_eq!(out.snippets.len(), 6);
    for snippet in &out.snippets {
        let path = snippets.join(&snippet.file);
        assert!(path.is_file(), "missing snippet {}", snippet.file);
        assert!(snippet.target.starts_with("crates/dtadmin/"));
    }
    assert!(snippets.join("STEPS.md").is_file());
    assert_eq!(
        std::fs::read_to_string(snippets.join("lib_rs.txt")).unwrap(),
        "pub mod business_purchase_order;\n"
    );
    // 现有最大菜单 id 1055 → 取之后的整十数。
    assert!(std::fs::read_to_string(snippets.join("sql_init.sql.txt"))
        .unwrap()
        .contains("sys_menu VALUES (1060, '采购 订单', 4, 10,"));
}

#[test]
fn generate_at_refuses_to_touch_an_existing_module() {
    let (tmp, ws) = fake_checkout();
    let snippets = tmp.path().join("snippets");
    generate_at(&ws, &sample_spec(), &snippets).unwrap();
    let again = generate_at(&ws, &sample_spec(), &snippets).unwrap_err();
    assert!(matches!(again, ScaffoldError::Invalid(ref m) if m.contains("已存在")));

    // handler 已删但声明还在：不重复生成。
    let (tmp, _) = fake_checkout();
    let stale = checkout(tmp.path());
    write(
        &tmp.path().join("crates/dtadmin/src/lib.rs"),
        "pub mod business_purchase_order;\n",
    );
    let err = generate_at(&stale, &sample_spec(), &tmp.path().join("snippets")).unwrap_err();
    assert!(matches!(err, ScaffoldError::Invalid(ref m) if m.contains("仍在 lib.rs / app.rs")));
    assert!(!tmp.path().join("snippets").exists(), "被拒绝时不留半成品");
}

#[test]
fn generate_at_requires_a_checkout() {
    let tmp = TempDir::new().unwrap();
    let downstream = DtFrameWorkspace {
        root: tmp.path().to_path_buf(),
        version: None,
        dtadmin_dir: None,
    };
    assert_eq!(
        generate_at(&downstream, &sample_spec(), &tmp.path().join("s")),
        Err(ScaffoldError::NotACheckout)
    );
}
