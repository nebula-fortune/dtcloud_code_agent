//! AGENTS.md generation for DTCloud projects.

use super::{company_ai_rules_path, dtcloud_base_path};
use std::path::PathBuf;
pub fn generate_dtcloud_agents_md() -> String {
    let ai_rules_path = company_ai_rules_path();
    let ai_rules_content = if ai_rules_path.join("AGENTS.md").exists() {
        std::fs::read_to_string(ai_rules_path.join("AGENTS.md")).unwrap_or_default()
    } else if ai_rules_path.join("CLAUDEMD.md").exists() {
        std::fs::read_to_string(ai_rules_path.join("CLAUDEMD.md")).unwrap_or_default()
    } else {
        String::new()
    };

    let ai_rules_section = if ai_rules_content.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n---\n\n## 企业级 AI 开发规范\n\n以下规范来自企业级 AI 规范仓库，适用于所有 DTCloud 项目开发：\n\n{}",
            trim_to_first_section(&ai_rules_content)
        )
    };

    let dtcloud_path = dtcloud_base_path();
    let dtcloud_path_str = dtcloud_path.to_string_lossy();

    format!(
        r#"# DTCloud 项目约定

> 本文件由 `dtcode init dtcloud` 自动生成。
> 编辑它以匹配项目的具体约定。

## 技术栈

- **框架**: DTCloud
- **语言**: Python 3.8+
- **数据库**: PostgreSQL
- **前端**: JavaScript/XML (QWeb 模板, OWL 组件)
- **ORM**: DTCloud ORM（禁止直接编写 SQL）

## 项目结构

- `{dtcloud_path_str}` — DTCloud 框架源码
- `addons/` — 官方/第三方模块
- `addons_ai/` — AI 生成的模块（与 addons/ 区分）
- `data/` — 演示/初始化数据
- `security/` — 权限/安全规则
- `views/` — 视图定义
- `models/` — 业务模型
- `wizards/` — 向导模型（TransientModel）
- `report/` — 报表定义
- `controllers/` — HTTP 控制器
- `static/` — 静态资源 (CSS/JS/图片)
- `tests/` — 单元测试
- `i18n/` — 翻译文件
- `upgrade/` — 数据库迁移脚本

## Python 虚拟环境管理（venv）

DTCloud 使用 **venv 虚拟环境**隔离 Python 依赖，所有开发和运行都必须在 venv 中进行。

- **虚拟环境位置**: `{dtcloud_path_str}/.venv/`
- **激活**: `source {dtcloud_path_str}/.venv/bin/activate`
- **直接使用（不激活）**: `{dtcloud_path_str}/.venv/bin/python odoo-bin ...`
- **安装依赖**: `pip install -r requirements.txt`
- **禁止**用系统 Python 运行 DTCloud（依赖冲突会崩溃）
- `.venv/` 目录不要提交到 git

## 常用命令

```bash
## 启动 DTCloud 开发服务器
python3 odoo-bin --addons-path=addons,addons_ai -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud

## 更新模块（开发时最常用）
python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons,addons_ai --stop-after-init

## 安装模块
python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons,addons_ai --stop-after-init

## 运行测试
python3 odoo-bin -d dtcloud_dev --test-enable --addons-path=addons,addons_ai --stop-after-init -u <module_name>

## 生成翻译文件
python3 odoo-bin -d dtcloud_dev --i18n-export=i18n/zh_CN.po --addons-path=addons,addons_ai --modules=<module_name>
```

## 🔥 关键合规要点 — DTCloud 与 Odoo 的区别

### 1. 模型导入路径（必须用 dtcloud，不能用 odoo）

```python
# ✅ 正确（DTCloud）
from dtcloud import models, fields, api, _

# ❌ 错误（Odoo 写法，会报错）
from odoo import models, fields, api, _
```

### 2. XML 根标签（必须用 `<dtcloud>`）

```xml
<!-- ✅ 正确（DTCloud 5.x） -->
<dtcloud>
    <record id="view_model_form" model="ir.ui.view">...</record>
</dtcloud>

<!-- ❌ 错误（Odoo 写法，RelaxNG 验证会失败） -->
<odoo>...</odoo>

<!-- ❌ 错误（旧版写法） -->
<openerp><data>...</data></openerp>
```

### 3. 文件头约定

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.
```

## 代码风格

- 遵循 PEP 8 (Python)
- **Docstring 和注释使用中文**（公司规范）
- 模型命名: 单数形式, 如 `res.partner`, `sale.order`, `library.book`
- 字段命名: `snake_case`
- 方法命名: `snake_case`，私有方法前缀 `_`
- XML ID: `module.model_xxx` 或 `module.view_xxx`
- 视图继承: 使用 `inherit_id` 而非直接修改原视图
- 安全规则: 每个模块必须有 `ir.model.access.csv`

## 模块开发规范

### 模块命名

- 技术名: 全小写 + 下划线, 如 `library_book`, `sale_management`
- 显示名: 人类可读, 如 `Library Book Management`

### `__manifest__.py` 规范

```python
# -*- coding: utf-8 -*-
{{
    'name': '模块显示名',
    'version': '1.0.0',
    'category': 'Uncategorized',
    'summary': '一句话描述',
    'description': """详细描述""",
    'author': 'DTCloud',
    'website': 'https://www.dtcloud360.com',
    'license': 'LGPL-3',
    'depends': ['base', 'mail'],
    'data': [
        'security/ir.model.access.csv',
        'views/model_views.xml',
        'views/model_menus.xml',
    ],
    'demo': ['data/demo_data.xml'],
    'installable': True,
    'application': False,
    'auto_install': False,
}}
```

### 目录结构（完整模块骨架）

```
module_name/
├── __init__.py
├── __manifest__.py
├── controllers/              # HTTP 控制器
├── data/                     # 初始化数据
├── i18n/                     # 翻译文件 (module.pot, zh_CN.po)
├── models/                   # 业务模型
├── report/                   # 报表
├── security/                 # ir.model.access.csv + security.xml
├── static/description/       # 模块图标 icon.png (512x512)
├── tests/                    # 单元测试 (TransactionCase)
├── upgrade/                  # 数据库迁移脚本
├── views/                    # 视图 (form/tree/search/menus)
└── wizard/                   # 向导 (TransientModel)
```

## 模型 (Model) 规范

### 三种模型基类

| 基类 | 用途 |
|------|------|
| `models.Model` | 持久化业务模型（有数据库表） |
| `models.TransientModel` | 临时模型（向导，定期清理） |
| `models.AbstractModel` | 抽象模型（无表，供继承用，如 mail.thread） |

### 字段类型速查

| 字段类型 | 用途 |
|----------|------|
| `fields.Char` | 短文本 |
| `fields.Text` / `fields.Html` | 长文本 / 富文本 |
| `fields.Integer` / `fields.Float` / `fields.Monetary` | 数值 |
| `fields.Boolean` | 布尔 |
| `fields.Date` / `fields.Datetime` | 日期 / 日期时间 |
| `fields.Selection` | 选择项 |
| `fields.Binary` | 二进制（附件、图片） |
| `fields.Many2one` / `fields.One2many` / `fields.Many2many` | 关联字段 |
| `fields.Json` / `fields.Properties` | JSON / 动态属性 |

### 模型继承方式

```python
# 方式1: 扩展已有模型（_inherit，不加 _name）
class ResPartner(models.Model):
    _inherit = 'res.partner'
    custom_field = fields.Char(string='自定义字段')

# 方式2: Mixin（抽象模型多重继承）
class MyModel(models.Model):
    _name = 'my.model'
    _inherit = ['mail.thread', 'mail.activity.mixin']
```

### One2many/Many2many 的 Command 操作

```python
from dtcloud import Command

record.write({{
    'line_ids': [
        Command.create({{'name': '新建'}}),
        Command.update(line_id, {{'name': '改名'}}),
        Command.delete(line_id),
        Command.clear(),
    ],
}})
```

### api 装饰器速查

| 装饰器 | 用途 |
|--------|------|
| `@api.depends('field')` | 计算字段依赖声明 |
| `@api.constrains('field')` | 字段约束（保存时校验） |
| `@api.onchange('field')` | 前端 onchange 事件 |
| `@api.model` | 模型级方法（不依赖具体记录） |
| `@api.model_create_multi` | 批量创建优化 |
| `@api.readonly` | 只读方法（不可写数据库，v18+） |
| `@api.ondelete(at_uninstall=False)` | 删除记录时回调（v18+） |
| `@api.autovacuum` | 自动清理任务（定期执行） |
| `@api.model_create_single` | 单条创建优化（DTCloud 18 独有，Odoo 19 已移除） |

> **注意**：`@api.private` 和后端 `Domain` 对象（`&`/`|`/`~` 运算符）是 Odoo 19 新特性，
> DTCloud 18 **尚不支持**。Domain 仍使用列表式 `[('field', '=', value)]`。

### search_fetch 方法（v18+）

```python
# search_fetch 合并 search+read（v18+，减少 SQL 查询）
records = self.search_fetch(domain, ['name', 'state'])
```

## 视图 (View) 规范

### 视图类型

form / list(列表) / kanban / calendar / pivot / graph / search / qweb

### 视图定义

```xml
<dtcloud>
    <record id="view_library_book_form" model="ir.ui.view">
        <field name="name">library.book.form</field>
        <field name="model">library.book</field>
        <field name="arch" type="xml">
            <form>
                <header>
                    <button name="action_publish" type="object" string="发布" class="oe_highlight"/>
                </header>
                <sheet>
                    <group>
                        <field name="name"/>
                        <field name="author_id"/>
                    </group>
                </sheet>
            </form>
        </field>
    </record>

    <record id="action_library_book" model="ir.actions.act_window">
        <field name="name">图书</field>
        <field name="res_model">library.book</field>
        <field name="view_mode">list,form</field>
    </record>

    <menuitem id="menu_library_root" name="图书管理" sequence="10"/>
    <menuitem id="menu_library_book" name="图书" parent="menu_library_root" action="action_library_book" sequence="10"/>
</dtcloud>
```

### xpath position 取值

| position | 说明 |
|----------|------|
| `inside` | 插入到目标元素内部（默认） |
| `after` | 插入到目标元素之后 |
| `before` | 插入到目标元素之前 |
| `replace` | 替换目标元素 |

## 字段 Widget 速查

在视图的 `<field>` 标签上通过 `widget="xxx"` 指定渲染组件：

| Widget | 适用字段 | 用途 |
|--------|---------|------|
| `badge` | Selection | 徽章样式（状态） |
| `image` | Binary | 图片预览 |
| `url` / `email` / `phone` | Char | 超链接/邮件/电话 |
| `monetary` | Monetary | 金额（带币种） |
| `priority` | Selection | 星级优先级 |
| `many2many_tags` | Many2many | 标签云 |
| `statusbar` | Selection | 顶部状态栏 |
| `html` | Html | 富文本编辑器 |
| `boolean_toggle` | Boolean | 开关切换 |

## onchange 返回值约定

```python
@api.onchange('author_id')
def _onchange_author_id(self):
    if self.author_id:
        return {{
            'warning': {{'title': _('提示'), 'message': _('已选择作者')}},
            'domain': {{'tag_ids': [('category_id', '=', self.author_id.category_id.id)]}},
        }}
```

## Action（动作）类型

| 类型 | model | 用途 |
|------|-------|------|
| 窗口动作 | `ir.actions.act_window` | 打开模型列表/表单 |
| URL 动作 | `ir.actions.act_url` | 打开外部链接 |
| 服务器动作 | `ir.actions.server` | 执行 Python 代码 |
| 报表动作 | `ir.actions.report` | 生成 PDF/Excel |

## 字段完整属性速查

| 属性 | 默认 | 说明 |
|------|------|------|
| `string` | 字段名 | 显示标签 |
| `required` / `readonly` | False | 必填 / 只读 |
| `index` | None | 索引（True / 'btree' / 'trigram'） |
| `default` | None | 默认值 |
| `translate` | False | 可翻译 |
| `tracking` | False | 变更追踪（DTCloud 18 仅 mail.thread mixin 生效） |
| `copy` | True | 复制时是否复制 |
| `groups` | None | 可见组 |
| `domain` | | 关联过滤域 |
| `compute` / `store` | None / True | 计算字段 |
| `inverse` | None | 可写计算字段 |
| `related` | None | 关联字段（'parent_id.name'） |
| `compute_sudo` | False | 以超级用户计算 |
| `ondelete` | 'set null' | 级联删除 |

## read_group 聚合查询

```python
groups = self.env['library.book'].read_group(
    domain=[('state', '=', 'published')],
    fields=['author_id', 'price:sum', 'id:count'],
    groupby=['author_id'],
)
```

## 安全 (Security) 规范

### 权限矩阵 `ir.model.access.csv`

```csv
id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_library_book_user,library.book user,model_library_book,base.group_user,1,0,0,0
access_library_book_manager,library.book manager,model_library_book,base.group_system,1,1,1,1
```

### 记录规则（行级权限）

```xml
<record id="rule_library_book_company" model="ir.rule">
    <field name="name">Library Book: 多公司隔离</field>
    <field name="model_id" ref="model_library_book"/>
    <field name="domain_force">['|', ('company_id', '=', False), ('company_id', 'in', company_ids)]</field>
</record>
```

## 测试 (Test) 规范

```python
from dtcloud.tests.common import TransactionCase

class TestLibraryBook(TransactionCase):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.book = cls.env['library.book'].create({{'name': '测试图书'}})

    def test_publish(self):
        self.book.action_publish()
        self.assertEqual(self.book.state, 'published')
```

## HTTP 控制器 (Controller) 与对外 API 规范

### 路由类型与认证

| type | 说明 | auth | 适用场景 |
|------|------|------|---------|
| `json` | JSON-RPC（Vue 前端推荐） | `user` | 管理后台所有接口 |
| `http` | 普通 HTTP | `user`/`public` | 文件下载、图片、回调 |

### JSON-RPC Controller 模板（Vue 前端对接）

```python
from dtcloud import http
from dtcloud.http import request


class LibraryBookController(http.Controller):

    @http.route('/api/library/book/list', type='json', auth='user')
    def list_books(self, **kw):
        """获取图书列表（分页）"""
        page = kw.get('page', 1)
        limit = kw.get('limit', 20)
        Book = request.env['library.book']
        total = Book.search_count([])
        records = Book.search([], offset=(page-1)*limit, limit=limit, order='id desc')
        return {{"list": records.read(['id','name','author']), "total": total}}

    @http.route('/api/library/book/create', type='json', auth='user')
    def create_book(self, **kw):
        """创建图书"""
        record = request.env['library.book'].create(kw)
        return {{"id": record.id}}

    @http.route('/api/library/book/write', type='json', auth='user')
    def write_book(self, **kw):
        """更新图书"""
        book_id = kw.pop('id')
        request.env['library.book'].browse(book_id).write(kw)
        return {{"success": True}}

    @http.route('/api/library/book/unlink', type='json', auth='user')
    def unlink_book(self, **kw):
        """删除图书"""
        request.env['library.book'].browse(kw.get('id')).unlink()
        return {{"success": True}}
```

### Controller 注册

```python
# controllers/__init__.py
from . import library_book
# __init__.py（模块根）
from . import controllers
```

### URL 命名规范

```
/api/<模块名>/<模型名>/<操作>
```

| 操作 | URL |
|------|-----|
| 列表/分页 | `/api/library/book/list` |
| 创建 | `/api/library/book/create` |
| 更新 | `/api/library/book/write` |
| 删除 | `/api/library/book/unlink` |
| 业务方法 | `/api/library/book/action_publish` |

### 返回格式（JSON-RPC 自动包装）

成功: `{{"result": {{"list": [...], "total": N}}}}`
失败: `{{"error": {{"message": "错误信息"}}}}`

## 常用模型速查（DTCloud 内置）

| 模型 | 说明 |
|------|------|
| `res.partner` | 联系人/客户/供应商 |
| `res.users` / `res.groups` | 系统用户 / 用户组 |
| `res.company` / `res.currency` | 公司 / 币种 |
| `product.template` / `product.product` | 产品模板 / 产品变体 |
| `ir.sequence` / `ir.attachment` | 序列编号 / 附件 |
| `ir.model` / `ir.rule` | 模型元数据 / 记录级权限 |
| `mail.thread` / `mail.activity.mixin` | 消息追踪 / 活动 Mixin |

## 受保护文件

- `__manifest__.py` — 模块清单
- `__init__.py` — 模块初始化
- `security/` — 权限配置
- `i18n/` — 翻译文件
- `Cargo.lock` — Rust 依赖锁 (如适用)
- `requirements.txt` — Python 依赖
{}
"#,
        ai_rules_section
    )
}

/// 截取内容到第一个二级标题之前（用于摘要）。
pub(super) fn trim_to_first_section(content: &str) -> String {
    let mut lines = content.lines();
    let mut result = Vec::new();
    for line in &mut lines {
        if line.starts_with("## ") {
            break;
        }
        result.push(line);
    }
    result.join("\n")
}

// ---------------------------------------------------------------------------
// 聊天流程集成：环境上下文 + 模块发现
// ---------------------------------------------------------------------------

/// AI 生成的模块目录：`~/.dtcloud-code/dtcloud/addons_ai/`
///
/// 与官方 `addons/` 目录区分：AI 创建的模块统一放到 `addons_ai/`，
/// 启动时通过 `--addons-path=addons,addons_ai` 同时加载两者。
/// 目录不存在时自动创建（首次访问时），避免 agent ls 报错。
pub fn dtcloud_addons_ai_dir() -> PathBuf {
    // Prefer project-local addons_ai/ from the ORIGINAL working directory
    // (before the agent may have changed dirs during execution).
    // The agent session captures the project root at startup.
    if let Ok(project_root) = std::env::var("DTCLOUD_CODE_PROJECT_ROOT") {
        let local = PathBuf::from(&project_root).join("addons_ai");
        if !local.exists() {
            std::fs::create_dir_all(&local).ok();
        }
        return local;
    }
    // Fallback: check current dir and parent for project markers
    if let Ok(cwd) = std::env::current_dir() {
        for dir in [cwd.clone(), cwd.join("..")].iter() {
            let local = dir.join("addons_ai");
            if local.exists() || dir.join("dtcloud-code.toml").exists() || dir.join("AGENTS.md").exists() {
                if !local.exists() {
                    std::fs::create_dir_all(&local).ok();
                }
                return local;
            }
        }
    }
    // Final fallback: framework directory
    let dir = dtcloud_base_path().join("addons_ai");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).ok();
    }
    dir
}

// ---------------------------------------------------------------------------
