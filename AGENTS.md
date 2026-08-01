# DTCloud 项目约定

> 本文件由 `dtcode init dtcloud` 自动生成。
> 编辑它以匹配项目的具体约定。

## 技术栈

- **框架**: DTCloud
- **语言**: Python 3.8+
- **数据库**: PostgreSQL
- **前端**: JavaScript/XML (QWeb 模板, OWL 组件)
- **ORM**: DTCloud ORM（禁止直接编写 SQL）

## 项目结构

- `/home/nebula-dell/.dtcloud-code/dtcloud` — DTCloud 框架源码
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

### 虚拟环境位置

```
~/.dtcloud-code/dtcloud/.venv/     ← DTCloud 框架的虚拟环境
```

### 创建虚拟环境

`dtcode init dtcloud` 会自动创建。手动创建方式：

```bash
cd ~/.dtcloud-code/dtcloud
python3 -m venv .venv

# 如果系统缺少 python3-venv（Debian/Ubuntu），先安装：
sudo apt install python3-venv python3-dev
```

### 激活虚拟环境

```bash
# Linux / macOS
source ~/.dtcloud-code/dtcloud/.venv/bin/activate

# Windows (PowerShell)
~/.dtcloud-code/dtcloud/.venv/Scripts/Activate.ps1

# Windows (CMD)
~/.dtcloud-code/dtcloud/.venv/Scripts/activate.bat
```

激活后命令行提示符会出现 `(.venv)` 前缀，表示已进入虚拟环境。

### 安装依赖

```bash
# 激活 venv 后，安装 DTCloud 框架依赖
pip install -r requirements.txt

# 安装基础依赖（如果无 requirements.txt）
pip install wheel setuptools psycopg2-binary babel pytz lxml pillow requests \
            werkzeug jinja2 markupsafe pyyaml psutil decorator python-dateutil polib

# 升级 pip
pip install --upgrade pip
```

### 不激活 venv 时直接使用

```bash
# 直接用 venv 的 python（无需 activate）
~/.dtcloud-code/dtcloud/.venv/bin/python odoo-bin --addons-path=addons,addons_ai ...

# 直接用 venv 的 pip
~/.dtcloud-code/dtcloud/.venv/bin/pip install xxx
```

### venv 注意事项

- **禁止用系统 Python 运行 DTCloud**——依赖冲突会导致崩溃
- **`.venv/` 目录不要提交到 git**（应加入 `.gitignore`）
- **创建模块/安装模块时必须先激活 venv**
- 如果 `ensurepip` 不可用（精简版 Python），`dtcode init dtcloud` 会自动尝试安装 `python3-venv` 或降级到 `get-pip.py`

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
    <record id="view_model_form" model="ir.ui.view">
        ...
    </record>
</dtcloud>

<!-- ❌ 错误（Odoo 写法，RelaxNG 验证会失败） -->
<odoo>
    ...
</odoo>

<!-- ❌ 错误（旧版写法） -->
<openerp>
    <data>...</data>
</openerp>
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
- 前缀: 避免与官方模块冲突, 如 `mycompany_` 前缀

### `__manifest__.py` 规范

```python
# -*- coding: utf-8 -*-
{
    'name': '模块显示名',
    'version': '1.0.0',
    'category': 'Uncategorized',
    'summary': '一句话描述',
    'description': """详细描述""",
    'author': 'DTCloud',
    'website': 'https://www.dtcloud.com',
    'license': 'LGPL-3',
    'depends': ['base', 'mail'],           # 依赖模块列表
    'data': [
        'security/ir.model.access.csv',
        'views/model_views.xml',
        'views/model_menus.xml',
        'wizard/wizard_views.xml',
        'report/report_templates.xml',
    ],
    'demo': [
        'data/demo_data.xml',
    ],
    'installable': True,
    'application': False,                   # 是否为独立应用
    'auto_install': False,                  # 是否自动安装
    'license': 'LGPL-3',
    'pre_init_hook': '_pre_init',           # 安装前钩子（v18+）
    'post_init_hook': '_post_init',         # 安装后钩子（v18+）
    'uninstall_hook': '_uninstall',         # 卸载钩子
    'assets': {                             # 前端资源包（v18+）
        'web.assets_backend': [
            'module_name/static/src/js/component.js',
            'module_name/static/src/css/style.css',
        ],
        'web.qunit_suite': [
            'module_name/static/tests/**/*',
        ],
    },
    'external_dependencies': {              # 外部依赖（pip / bin）
        'python': ['requests', 'pillow'],
        'bin': ['wkhtmltopdf'],
    },
}
```

### 目录结构（完整模块骨架）

```
module_name/
├── __init__.py
├── __manifest__.py
├── controllers/              # HTTP 控制器
│   ├── __init__.py
│   └── controller.py
├── data/                     # 初始化数据
│   └── demo_data.xml
├── i18n/                     # 翻译文件
│   ├── module_name.pot       # 翻译模板
│   └── zh_CN.po              # 中文翻译
├── models/                   # 业务模型
│   ├── __init__.py
│   └── model_name.py
├── report/                   # 报表
│   ├── __init__.py
│   └── report_templates.xml
├── security/                 # 安全规则
│   ├── ir.model.access.csv   # 权限矩阵
│   └── security.xml          # 用户组、记录规则
├── static/                   # 静态资源
│   ├── description/
│   │   └── icon.png          # 模块图标 (512x512)
│   └── src/
│       ├── js/               # OWL 组件
│       └── css/
├── tests/                    # 单元测试
│   ├── __init__.py
│   ├── common.py             # 测试基类/工具
│   └── test_model_name.py
├── upgrade/                  # 数据库迁移脚本
│   └── 1.0.1/
│       └── migrations.py
├── views/                    # 视图
│   ├── model_views.xml       # form/tree/search 视图
│   └── model_menus.xml       # 菜单
└── wizard/                   # 向导（TransientModel）
    ├── __init__.py
    ├── wizard_name.py
    └── wizard_views.xml
```

## 模型 (Model) 规范

### 三种模型基类

| 基类 | 用途 | 示例 |
|------|------|------|
| `models.Model` | 持久化业务模型（有数据库表） | `library.book`, `res.partner` |
| `models.TransientModel` | 临时模型（向导，数据定期清理） | `mail.compose.message` |
| `models.AbstractModel` | 抽象模型（无表，供继承用） | `mail.thread` |

### 模型定义规范

```python
from dtcloud import models, fields, api, _
from dtcloud.exceptions import UserError, ValidationError


class LibraryBook(models.Model):
    _name = 'library.book'
    _description = '图书'
    _order = 'name, date_published desc'
    _rec_name = 'name'

    # === 字段定义 ===
    name = fields.Char(string='书名', required=True, index=True, translate=True)
    author_id = fields.Many2one('res.partner', string='作者', ondelete='restrict')
    tag_ids = fields.Many2many('library.tag', string='标签')
    line_ids = fields.One2many('library.book.line', 'book_id', string='明细')
    date_published = fields.Date(string='出版日期')
    price = fields.Monetary(string='价格', currency_field='currency_id')
    currency_id = fields.Many2one('res.currency', string='币种')
    active = fields.Boolean(string='启用', default=True)  # 归档字段
    state = fields.Selection([
        ('draft', '草稿'),
        ('published', '已出版'),
        ('archived', '已归档'),
    ], string='状态', default='draft')  # 注意: tracking=True 在 DTCloud 18 仅在 mail.thread mixin 上生效

    # === 计算字段 ===
    line_count = fields.Integer(string='明细数', compute='_compute_line_count', store=True)

    @api.depends('line_ids')
    def _compute_line_count(self):
        for record in self:
            record.line_count = len(record.line_ids)

    # === 约束 ===
    @api.constrains('date_published')
    def _check_date_published(self):
        for record in self:
            if record.date_published and record.date_published > fields.Date.today():
                raise ValidationError(_('出版日期不能晚于今天'))

    # === 业务方法 ===
    def action_publish(self):
        """发布图书"""
        self.write({'state': 'published'})
        return True

    # === CRUD 重写 ===
    @api.model
    def create(self, vals):
        # 创建前自定义逻辑
        return super().create(vals)
```

### 字段类型速查

| 字段类型 | Python 类型 | 用途 |
|----------|-------------|------|
| `fields.Char` | `str` | 短文本（名称、编号） |
| `fields.Text` | `str` | 长文本（描述、备注） |
| `fields.Html` | `str` | 富文本（邮件正文） |
| `fields.Integer` | `int` | 整数 |
| `fields.Float` | `float` | 小数 |
| `fields.Monetary` | `float` | 金额（带币种） |
| `fields.Boolean` | `bool` | 布尔 |
| `fields.Date` | `date` | 日期 |
| `fields.Datetime` | `datetime` | 日期时间 |
| `fields.Selection` | `str` | 选择项 |
| `fields.Binary` | `bytes` | 二进制（附件、图片） |
| `fields.Many2one` | 记录 | 多对一（外键） |
| `fields.One2many` | 记录集 | 一对多 |
| `fields.Many2many` | 记录集 | 多对多 |
| `fields.Reference` | 记录 | 动态引用（多态外键） |
| `fields.Many2oneReference` | `int` | 伪关联字段（无 FK，v18+） |
| `fields.Json` | `dict` | JSON 数据 |
| `fields.Properties` | `dict` | 动态属性（v18+） |
| `fields.PropertiesDefinition` | `dict` | 动态属性定义（v18+） |

### 关键字段属性

| 属性 | 说明 | 示例 |
|------|------|------|
| `string` | 显示标签 | `string='书名'` |
| `required` | 必填 | `required=True` |
| `readonly` | 只读 | `readonly=True` |
| `default` | 默认值 | `default=lambda self: fields.Date.today()` |
| `index` | 索引 | `index=True` |
| `translate` | 可翻译 | `translate=True` |
| `tracking` | 变更追踪 | `tracking=True`（**DTCloud 18 仅在 mail.thread mixin 上生效**） |
| `help` | 提示文本 | `help='ISBN 编号'` |
| `compute` | 计算字段 | `compute='_compute_total'` |
| `inverse` | 可写计算字段 | `inverse='_inverse_total'` |
| `store` | 存数据库 | `store=True` |
| `ondelete` | 级联删除 | `ondelete='cascade'` / `'restrict'` / `'set null'` |
| `domain` | 过滤域 | `domain=[('type', '=', 'company')]` |
| `context` | 上下文 | `context={'default_type': 'in'}` |
| `groups` | 可见组 | `groups='base.group_system'` |

### 模型继承方式

```python
# 方式1: 扩展已有模型（_inherit，不加 _name）
class ResPartner(models.Model):
    _inherit = 'res.partner'        # 扩展 res.partner，加字段/方法
    custom_field = fields.Char(string='自定义字段')

# 方式2: 委托继承（_inherits，包含关系）
class Book(models.Model):
    _name = 'library.book'
    _inherits = {'product.template': 'product_tmpl_id'}  # book 拥有 product 的字段
    product_tmpl_id = fields.Many2one('product.template', required=True, ondelete='restrict')

# 方式3: Mixin（抽象模型继承）
class MailThread(models.AbstractModel):
    _name = 'mail.thread'           # 抽象模型，无数据库表
    message_ids = fields.One2many(...)

class MyModel(models.Model):
    _name = 'my.model'
    _inherit = ['mail.thread', 'mail.activity.mixin']  # 多重 mixin
```

### `api` 装饰器速查

| 装饰器 | 用途 |
|--------|------|
| `@api.depends('field')` | 计算字段依赖声明 |
| `@api.depends_context('lang')` | 计算字段依赖上下文 |
| `@api.constrains('field')` | 字段约束（保存时校验） |
| `@api.onchange('field')` | 前端 onchange 事件 |
| `@api.model` | 模型级方法（不依赖具体记录） |
| `@api.model_create_multi` | 批量创建优化 |
| `@api.returns('model')` | 声明返回值类型 |
| `@api.readonly` | 标记方法只读（不可写数据库，v18+） |
| `@api.ondelete(at_uninstall=False)` | 删除记录时回调（v18+，`at_uninstall` 控制卸载时是否触发） |
| `@api.autovacuum` | 标记方法为自动清理任务（定期执行） |
| `@api.model_create_single` | 单条创建优化（DTCloud 18 独有，Odoo 19 已移除） |

> **注意**：`@api.private` 和后端 `Domain` 对象（`&`/`|`/`~` 运算符）是 Odoo 19 新特性，
> DTCloud 18 **尚不支持**。Domain 过滤仍使用列表式 `[('field', '=', value)]`。

### Domain 过滤表达式

DTCloud 18 使用列表式 domain（注意：Odoo 19 的 `Domain` 对象和 `&`/`|`/`~` 运算符 DTCloud 18 **尚不支持**）：

```python
# 列表式 domain（DTCloud 18 标准写法）
records = self.search([('active', '=', True), ('state', '=', 'draft')])

# 前缀运算符：& (AND) | (OR) ! (NOT)
records = self.search([
    '&',
    ('active', '=', True),
    '|', ('state', '=', 'draft'), ('state', '=', 'published'),
])

# name_search 返回 domain 列表
def _name_search(self, name, domain=None):
    domain = domain or []
    domain.append(('name', 'ilike', name))
    return domain
```

### `search_fetch()` 方法（v18+）

`search()` + `_read()` 合并，减少 SQL 查询次数：

```python
# 旧写法（两次查询）
records = self.search(domain)
data = records.read(['name', 'state'])

# 新写法（一次查询，v18+）
records = self.search_fetch(domain, ['name', 'state'])
```

### One2many/Many2many 的 Command 操作

```python
from dtcloud import Command

# One2many / Many2many 赋值使用 Command 对象
record.write({
    'line_ids': [
        Command.create({'name': '新建明细'}),       # 创建
        Command.update(line_id, {'name': '改名'}),   # 更新
        Command.delete(line_id),                     # 删除（含 unlink）
        Command.unlink(line_id),                     # 仅移除关系（M2m）
        Command.link(other_id),                      # 添加已有记录（M2m）
        Command.clear(),                              # 清空全部
        Command.set([id1, id2]),                      # 替换为指定列表
    ],
})
```

## 视图 (View) 规范

### 视图类型

| 类型 | 用途 | arch 根标签 |
|------|------|------------|
| `form` | 表单视图 | `<form>` |
| `tree` / `list` | 列表视图 | `<list>` |
| `kanban` | 看板视图 | `<kanban>` |
| `calendar` | 日历视图 | `<calendar>` |
| `pivot` | 数据透视表 | `<pivot>` |
| `graph` | 图表 | `<graph>` |
| `search` | 搜索视图 | `<search>` |
| `qweb` | QWeb 模板 | `<t>` |

### 视图定义

```xml
<dtcloud>
    <!-- 列表视图 -->
    <record id="view_library_book_tree" model="ir.ui.view">
        <field name="name">library.book.tree</field>
        <field name="model">library.book</field>
        <field name="arch" type="xml">
            <list>
                <field name="name"/>
                <field name="author_id"/>
                <field name="date_published"/>
                <field name="state" widget="badge"/>
            </list>
        </field>
    </record>

    <!-- 表单视图 -->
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
                        <field name="date_published"/>
                    </group>
                    <notebook>
                        <page string="明细" name="lines">
                            <field name="line_ids">
                                <list editable="bottom">
                                    <field name="name"/>
                                </list>
                            </field>
                        </page>
                    </notebook>
                </sheet>
            </form>
        </field>
    </record>

    <!-- 搜索视图 -->
    <record id="view_library_book_search" model="ir.ui.view">
        <field name="name">library.book.search</field>
        <field name="model">library.book</field>
        <field name="arch" type="xml">
            <search>
                <field name="name"/>
                <field name="author_id"/>
                <filter name="draft" string="草稿" domain="[('state', '=', 'draft')]"/>
            </search>
        </field>
    </record>

    <!-- 动作 -->
    <record id="action_library_book" model="ir.actions.act_window">
        <field name="name">图书</field>
        <field name="res_model">library.book</field>
        <field name="view_mode">list,form</field>
    </record>

    <!-- 菜单 -->
    <menuitem id="menu_library_root" name="图书管理" sequence="10"/>
    <menuitem id="menu_library_book" name="图书" parent="menu_library_root" action="action_library_book" sequence="10"/>
</dtcloud>
```

### 视图继承（扩展已有视图）

```xml
<record id="view_partner_form_custom" model="ir.ui.view">
    <field name="name">res.partner.form.custom</field>
    <field name="model">res.partner</field>
    <field name="inherit_id" ref="base.view_partner_form"/>
    <field name="arch" type="xml">
        <!-- 在指定字段后添加 -->
        <xpath expr="//field[@name='name']" position="after">
            <field name="custom_field"/>
        </xpath>
    </field>
</record>
```

### 视图继承模式（primary / extension）

| 模式 | 说明 |
|------|------|
| `primary` | 基础视图（有完整 arch，被其他视图继承） |
| `extension` | 扩展视图（必须指定 `inherit_id`，用 xpath 扩展父视图） |

`inherit_id` 不为空时默认为 `extension`，为空时默认为 `primary`。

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
| `badge` | Selection | 徽章样式（状态显示） |
| `boolean_toggle` | Boolean | 开关切换 |
| `checkbox` | Boolean / Many2many | 复选框 |
| `radio` | Selection / Many2one | 单选按钮 |
| `priority` | Selection | 星级优先级 |
| `image` | Binary | 图片预览 |
| `binary` | Binary | 文件上传 |
| `url` | Char | 超链接 |
| `email` | Char | 邮件（可点击） |
| `phone` | Char | 电话（可拨号） |
| `date` / `datetime` | Date / Datetime | 日期选择器 |
| `monetary` | Monetary | 金额（带币种符号） |
| `float_time` | Float | 时间格式（如 1.5 → 01:30） |
| `percentage` | Float | 百分比显示 |
| `progress` | Integer | 进度条 |
| `html` | Html | 富文本编辑器 |
| `markdown` | Html | Markdown 编辑器 |
| `many2many_tags` | Many2many | 标签云 |
| `many2many_checkboxes` | Many2many | 复选框列表 |
| `many2many_binary` | Many2many | 文件上传列表 |
| `statusbar` | Selection | 顶部状态栏 |
| `statinfo` | Integer | 统计信息卡片 |
| `ace` | Text | 代码编辑器 |
| `copy_clipboard` | Char | 可复制到剪贴板 |
| `attachment_image` | Many2one(ir.attachment) | 附件图片预览 |
| `pdf_viewer` | Binary | PDF 预览 |

## onchange 返回值约定

`@api.onchange` 方法可通过返回字典提供前端反馈：

```python
@api.onchange('author_id')
def _onchange_author_id(self):
    """作者变更时自动填充默认值"""
    if self.author_id:
        return {
            'warning': {
                'title': _('提示'),
                'message': _('已选择作者: %s', self.author_id.name),
            },
            'domain': {
                'tag_ids': [('category_id', '=', self.author_id.category_id.id)],
            },
        }
```

| 返回键 | 用途 |
|--------|------|
| `warning` | 弹出提示框（`{title, message}`） |
| `domain` | 动态设置其他字段的 domain |

## Action（动作）类型

| Action 类型 | model | 用途 |
|------------|-------|------|
| `ir.actions.act_window` | 窗口动作 | 打开模型列表/表单视图 |
| `ir.actions.act_url` | URL 动作 | 打开外部链接 |
| `ir.actions.server` | 服务器动作 | 执行 Python 代码 / 模型方法 |
| `ir.actions.client` | 客户端动作 | 执行前端 JS 动作 |
| `ir.actions.report` | 报表动作 | 生成 PDF/Excel 报表 |
| `ir.actions.todo` | 配置向导 | 安装后自动执行的配置步骤 |

### 常用 Action 定义模式

```xml
<!-- 窗口动作（最常用） -->
<record id="action_library_book" model="ir.actions.act_window">
    <field name="name">图书</field>
    <field name="res_model">library.book</field>
    <field name="view_mode">list,form,kanban</field>
    <field name="domain">[('state', '=', 'published')]</field>
    <field name="context">{'default_state': 'draft'}</field>
    <field name="search_view_id" ref="view_library_book_search"/>
    <field name="help" type="html">
        <p class="o_view_nocontent_smiling_face">创建第一本图书</p>
    </field>
</record>

<!-- 服务器动作（执行 Python） -->
<record id="action_publish_books" model="ir.actions.server">
    <field name="name">批量发布</field>
    <field name="model_id" ref="model_library_book"/>
    <field name="binding_model_id" ref="model_library_book"/>
    <field name="binding_view_types">list</field>
    <field name="state">code</field>
    <field name="code">records.action_publish()</field>
</record>

<!-- 报表动作 -->
<record id="action_report_library_book" model="ir.actions.report">
    <field name="name">图书报告</field>
    <field name="model">library.book</field>
    <field name="report_type">qweb-pdf</field>
    <field name="report_name">library_book.report_library_book_template</field>
    <field name="paperformat_id" ref="library_book.paperformat_book"/>
</record>
```

## 字段完整属性速查

以下属性可在 `fields.Xxx()` 定义时传入：

| 属性 | 类型 | 默认 | 说明 |
|------|------|------|------|
| `string` | str | 字段名 | 显示标签 |
| `help` | str | | 提示文本 |
| `required` | bool | False | 必填 |
| `readonly` | bool | False | 只读 |
| `index` | bool/str | None | 索引（`True` / `'btree'` / `'btree_not_null'` / `'trigram'`） |
| `default` | 值/函数 | None | 默认值 |
| `translate` | bool | False | 可翻译 |
| `tracking` | bool | False | 变更追踪 |
| `copy` | bool | True | 复制记录时是否复制此字段 |
| `groups` | str | None | 可见用户组（`'base.group_system'`） |
| `domain` | list | | 关联过滤域 |
| `context` | dict | | 关联上下文 |
| `compute` | str | None | 计算方法名 |
| `store` | bool | True | 是否存数据库（计算字段默认 False） |
| `inverse` | str | None | 可写计算字段的反向方法 |
| `search` | str | None | 搜索方法 |
| `related` | str | None | 关联字段（`'parent_id.name'`） |
| `compute_sudo` | bool | False | 以超级用户计算 |
| `recursive` | bool | False | 递归依赖（`parent_id.x`） |
| `prefetch` | bool | True | 预取优化 |
| `company_dependent` | bool | False | 公司级属性 |
| `ondelete` | str | 'set null' | 级联删除（`'cascade'`/`'restrict'`/`'set null'`） |
| `change_default` | bool | False | 是否触发 user-onchange |

## read_group 聚合查询

```python
# 分组统计：按作者分组，计算图书数
groups = self.env['library.book'].read_group(
    domain=[('state', '=', 'published')],
    fields=['author_id', 'price:sum', 'id:count'],
    groupby=['author_id'],
    lazy=False,  # False = 多级分组；True = 只一级
)
# 结果: [{'author_id': (id, name), 'price': 120.0, 'id_count': 3, ...}, ...]
```

## 安全 (Security) 规范

### 权限矩阵 `ir.model.access.csv`

```csv
id,name,model_id:id,group_id:id,perm_read,perm_write,perm_create,perm_unlink
access_library_book_user,library.book user,model_library_book,base.group_user,1,0,0,0
access_library_book_manager,library.book manager,model_library_book,base.group_system,1,1,1,1
```

### 用户组定义

```xml
<record id="module_group_user" model="res.groups">
    <field name="name">用户</field>
    <field name="category_id" ref="module_module_category"/>
    <field name="implied_ids" eval="[(4, ref('base.group_user'))]"/>
</record>

<record id="module_group_manager" model="res.groups">
    <field name="name">管理员</field>
    <field name="category_id" ref="module_module_category"/>
    <field name="implied_ids" eval="[(4, ref('module_group_user'))]"/>
    <field name="users" eval="[(4, ref('base.user_root'))]"/>
</record>
```

### 记录规则（行级权限）

```xml
<record id="rule_library_book_company" model="ir.rule">
    <field name="name">Library Book: 多公司隔离</field>
    <field name="model_id" ref="model_library_book"/>
    <field name="domain_force">['|', ('company_id', '=', False), ('company_id', 'in', company_ids)]</field>
    <field name="global" eval="True"/>
</record>
```

## 向导 (Wizard) 规范

```python
class LibraryBookReturnWizard(models.TransientModel):
    _name = 'library.book.return.wizard'
    _description = '图书归还向导'

    partner_id = fields.Many2one('res.partner', string='借阅人', required=True)
    return_date = fields.Date(string='归还日期', default=lambda self: fields.Date.today())

    def action_confirm(self):
        """确认归还"""
        self.ensure_one()
        # ... 业务逻辑 ...
        return {'type': 'ir.actions.act_window_close'}
```

## 测试 (Test) 规范

```python
from dtcloud.tests.common import TransactionCase


class TestLibraryBook(TransactionCase):
    """图书模型测试"""

    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.Book = cls.env['library.book']
        cls.book = cls.Book.create({
            'name': '测试图书',
        })

    def test_create_book(self):
        """测试创建图书"""
        self.assertEqual(self.book.name, '测试图书')
        self.assertEqual(self.book.state, 'draft')

    def test_publish(self):
        """测试发布"""
        self.book.action_publish()
        self.assertEqual(self.book.state, 'published')
```

### 测试基类

| 基类 | 用途 |
|------|------|
| `TransactionCase` | 每个测试方法独立事务（自动回滚） |
| `SavepointCase` | 共享 setUp（性能更好） |
| `HttpCase` | HTTP 端到端测试（含浏览器） |

## 国际化 (i18n) 规范

- 所有用户可见字符串使用 `_()` 包裹：`string = fields.Char(string=_('书名'))`
- 翻译文件放在 `i18n/` 目录
- 模板文件 `.pot` 用 `--i18n-export` 生成
- 中文翻译文件 `zh_CN.po`
- 默认语言: `en_US`，中文: `zh_CN`

## 数据库迁移 (Upgrade) 规范

```
upgrade/
└── 1.0.1/                    # 目标版本号
    ├── __init__.py
    ├── migrations.py          # 迁移脚本
    └── noupdate.xml           # 迁移时的数据更新
```

```python
# upgrade/1.0.1/migrations.py
def migrate(cr, version):
    """从上一版本升级时的数据迁移"""
    cr.execute("""
        ALTER TABLE library_book
        ADD COLUMN IF NOT EXISTS new_field VARCHAR
    """)
```

## HTTP 控制器 (Controller) 与对外 API 规范

### Controller 基础

DTCloud 模块通过 `controllers/` 目录暴露 HTTP API，供前端（DTCloud-Plus）或外部系统调用。

### 路由类型（type）

| type | 说明 | 请求格式 | 返回格式 |
|------|------|---------|---------|
| `json` | JSON-RPC（**前端推荐**） | `{"jsonrpc":"2.0","method":"call","params":{...}}` | `{"result": data}` 或 `{"error": {...}}` |
| `http` | 普通 HTTP 请求 | query/form/body | 需手动 `Response`/`json.dumps` |

### 认证模式（auth）

| auth | 说明 | 适用场景 |
|------|------|---------|
| `user` | 需登录 session（**默认推荐**） | 管理后台所有接口 |
| `public` | 无需登录，有 `public` 伪用户 | 官网、登录页 |
| `none` | 无认证，无 session | 健康检查、manifest |

### 标准 Controller 模板（JSON-RPC，Vue 前端对接）

```python
# -*- coding: utf-8 -*-
# Part of DTCloud. See LICENSE file for full copyright and licensing details.

import json
import logging
from dtcloud import http
from dtcloud.http import request, Response
from dtcloud.exceptions import UserError, AccessError

_logger = logging.getLogger(__name__)


class LibraryBookController(http.Controller):

    # === 列表查询（分页）===
    @http.route('/api/library/book/list', type='json', auth='user')
    def list_books(self, **kwargs):
        """获取图书列表（分页）

        :param kwargs: page, limit, domain, fields
        :return: {"list": [...], "total": N}
        """
        page = kwargs.get('page', 1)
        limit = kwargs.get('limit', 20)
        domain = kwargs.get('domain', [])
        fields_list = kwargs.get('fields', ['id', 'name', 'author', 'isbn', 'publication_date'])

        Book = request.env['library.book']
        total = Book.search_count(domain)
        offset = (page - 1) * limit
        records = Book.search(domain, offset=offset, limit=limit, order='id desc')
        data = records.read(fields_list)

        return {"list": data, "total": total, "page": page, "limit": limit}

    # === 创建记录 ===
    @http.route('/api/library/book/create', type='json', auth='user')
    def create_book(self, **kwargs):
        """创建图书

        :param kwargs: 字段键值对 {name, author, isbn, ...}
        :return: {"id": 新记录ID}
        """
        vals = {
            'name': kwargs.get('name'),
            'author': kwargs.get('author', ''),
            'isbn': kwargs.get('isbn', ''),
            'publication_date': kwargs.get('publication_date'),
        }
        record = request.env['library.book'].create(vals)
        return {"id": record.id}

    # === 更新记录 ===
    @http.route('/api/library/book/write', type='json', auth='user')
    def write_book(self, **kwargs):
        """更新图书

        :param kwargs: id + 需更新的字段
        :return: {"success": True}
        """
        book_id = kwargs.get('id')
        vals = {k: v for k, v in kwargs.items() if k != 'id'}
        request.env['library.book'].browse(book_id).write(vals)
        return {"success": True}

    # === 删除记录 ===
    @http.route('/api/library/book/unlink', type='json', auth='user')
    def unlink_book(self, **kwargs):
        """删除图书

        :param kwargs: {"id": 记录ID}
        :return: {"success": True}
        """
        book_id = kwargs.get('id')
        request.env['library.book'].browse(book_id).unlink()
        return {"success": True}

    # === 调用模型业务方法 ===
    @http.route('/api/library/book/action_publish', type='json', auth='user')
    def action_publish(self, **kwargs):
        """批量发布图书（调用模型方法）

        :param kwargs: {"ids": [1, 2, 3]}
        :return: {"updated": N}
        """
        ids = kwargs.get('ids', [])
        books = request.env['library.book'].browse(ids)
        books.action_publish()
        return {"updated": len(books)}
```

### Controller 注册

```python
# controllers/__init__.py
from . import library_book

# __init__.py（模块根）
from . import controllers
```

### `__manifest__.py` 无需额外声明

Controller 的路由由 DTCloud 自动注册（只要模块安装了且 `controllers/__init__.py` 正确导入）。

### 对外 API URL 命名规范

```
/api/<模块名>/<模型名>/<操作>
```

| 操作 | HTTP 方法（逻辑上） | URL 示例 |
|------|-------------------|---------|
| 列表/分页 | RPC（POST JSON-RPC） | `/api/library/book/list` |
| 详情 | RPC | `/api/library/book/read` |
| 创建 | RPC | `/api/library/book/create` |
| 更新 | RPC | `/api/library/book/write` |
| 删除 | RPC | `/api/library/book/unlink` |
| 业务方法 | RPC | `/api/library/book/action_publish` |
| 搜索/过滤 | RPC | `/api/library/book/search` |

### 返回格式规范

**成功**（JSON-RPC 自动包装在 `result` 中）：
```json
{
    "jsonrpc": "2.0",
    "id": 123,
    "result": {
        "list": [...],
        "total": 42
    }
}
```

**失败**（JSON-RPC 自动包装在 `error` 中）：
```json
{
    "jsonrpc": "2.0",
    "id": 123,
    "error": {
        "code": 200,
        "message": "DTCloud Server Error",
        "data": {
            "name": "dtcloud.exceptions.UserError",
            "message": "ISBN 不能为空"
        }
    }
}
```

### 错误处理

Controller 中抛出的 DTCloud 异常会自动转换为 JSON-RPC error：

```python
from dtcloud.exceptions import UserError, AccessError, ValidationError

@http.route('/api/library/book/create', type='json', auth='user')
def create_book(self, **kwargs):
    if not kwargs.get('name'):
        raise UserError('书名不能为空')        # → 200 错误码，前端收到 message
    if not request.env.user.has_group('library_book.group_manager'):
        raise AccessError('无权限创建图书')     # → 403
    # ...
```

### Vue 前端对接（DTCloud-Plus）

前端通过 `@/api` 封装的 axios 调用这些 JSON-RPC 接口：

```typescript
// src/api/modules/libraryBook.ts
import http from "@/api";

export const getBookListApi = (params: { page: number; limit: number }) => {
  return http.post("/api/library/book/list", params);
};
export const createBookApi = (params: any) => {
  return http.post("/api/library/book/create", params);
};
export const deleteBookApi = (id: number) => {
  return http.post("/api/library/book/unlink", { id });
};
```

### 普通 HTTP 路由（非 JSON-RPC）

适用于文件下载、图片返回、第三方回调等：

```python
@http.route('/api/library/book/<int:book_id>/cover', type='http', auth='user')
def get_book_cover(self, book_id):
    """获取图书封面图片"""
    book = request.env['library.book'].browse(book_id)
    if not book.cover:
        return request.not_found()
    return request.send_file(book.cover, mimetype='image/jpeg')

@http.route('/api/library/export', type='http', auth='user')
def export_books(self, **kwargs):
    """导出图书 Excel"""
    content = request.env['library.book'].action_export()
    headers = [
        ('Content-Type', 'application/vnd.ms-excel'),
        ('Content-Disposition', 'attachment; filename="books.xlsx"'),
    ]
    return request.make_response(content, headers)
```

## 常用模型速查（DTCloud 内置）

| 模型 | 说明 |
|------|------|
| `res.partner` | 联系人/客户/供应商 |
| `res.users` | 系统用户 |
| `res.groups` | 用户组 |
| `res.company` | 公司 |
| `res.currency` | 币种 |
| `res.country` | 国家 |
| `product.template` | 产品模板 |
| `product.product` | 产品变体 |
| `ir.sequence` | 序列编号 |
| `ir.attachment` | 附件 |
| `ir.model` | 模型元数据 |
| `ir.rule` | 记录级权限规则 |
| `mail.thread` | 消息追踪 Mixin |
| `mail.activity.mixin` | 活动 Mixin |

## 受保护文件

- `__manifest__.py` — 模块清单
- `__init__.py` — 模块初始化
- `security/` — 权限配置
- `i18n/` — 翻译文件
- `Cargo.lock` — Rust 依赖锁 (如适用)
- `requirements.txt` — Python 依赖
