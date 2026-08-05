//! DTCloud 模块模板生成函数（manifest / model / view / menu / csv / controller / test）。

use super::helpers::{py_str, py_text, to_pascal_case, xml_escape};
use super::types::{FieldDef, ModelDef};

pub(super) fn generate_manifest(
    name: &str,
    summary: &str,
    depends: &[String],
    models: &[ModelDef],
) -> String {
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

pub(super) fn generate_model_py(model: &ModelDef, class_name: &str, mail_thread: bool) -> String {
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

pub(super) fn generate_field_py(f: &FieldDef) -> String {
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

pub(super) fn generate_views_xml(model: &ModelDef) -> String {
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

pub(super) fn generate_menus_xml(module: &str, _summary: &str, models: &[ModelDef]) -> String {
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

pub(super) fn generate_access_csv(models: &[ModelDef]) -> String {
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
pub(super) fn generate_controller_py(module_name: &str, models: &[ModelDef]) -> String {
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

pub(super) fn generate_test_py(models: &[ModelDef]) -> String {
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
