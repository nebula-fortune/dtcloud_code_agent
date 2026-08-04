//! 单元测试：直接调用生成函数，不依赖 `Tool::execute`，
//! 也不依赖 `dtcloud::detect_dtcloud()` 或 `~/.dtcloud-code/dtcloud/` 路径。
//! 这样测试在任意开发机上都能跑，且速度快、无副作用。

use super::templates::{
    generate_access_csv, generate_controller_py, generate_manifest, generate_menus_xml,
    generate_model_py, generate_views_xml,
};
use super::types::{FieldDef, ModelDef};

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
        assert!(xml.contains("view_book_search"), "缺少 search 视图:\n{xml}");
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
        assert!(py.contains("_name = "), "模型代码必须包含 _name:\n{py}");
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
        assert!(py.contains("/api/"), "控制器必须生成 /api/ 端点:\n{py}");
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

