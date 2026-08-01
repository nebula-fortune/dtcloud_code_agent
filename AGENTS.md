# DTCloud 项目约定

> 本文件由 `dtcode init dtcloud` 自动生成。
> 编辑它以匹配项目的具体约定。
>
> **详细开发规范速查表**（字段/视图/Widget/Action/Controller/安全/测试/i18n/迁移等）
> 已下沉到内置 skill **`dtcloud-module`**，开发模块时通过 `/skill dtcloud-module` 按需加载，
> 本文件只保留必须常驻的关键约定。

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

- **虚拟环境位置**: `~/.dtcloud-code/dtcloud/.venv/`（`dtcode init dtcloud` 自动创建）
- **激活**: `source ~/.dtcloud-code/dtcloud/.venv/bin/activate`
- **不激活直接用**: `~/.dtcloud-code/dtcloud/.venv/bin/python odoo-bin ...`
- **安装依赖**: `pip install -r requirements.txt`
- **禁止**用系统 Python 运行 DTCloud（依赖冲突会崩溃）；`.venv/` 不要提交 git
- 缺少 `python3-venv` 时（Debian/Ubuntu）: `sudo apt install python3-venv python3-dev`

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

### 4. DTCloud 18 与 Odoo 19 的差异（易踩坑）

- `tracking=True` 仅在 `mail.thread` mixin 上生效
- **不支持** `@api.private` 和后端 `Domain` 对象（`&`/`|`/`~` 运算符），Domain 用列表式 `[('field', '=', value)]`
- 支持 `@api.model_create_single`（DTCloud 18 独有，Odoo 19 已移除）
- 列表视图根标签用 `<list>`（不用 `<tree>`）

## 代码风格

- 遵循 PEP 8 (Python)
- **Docstring 和注释使用中文**（公司规范）
- 模型命名: 单数形式, 如 `res.partner`, `sale.order`, `library.book`
- 字段命名: `snake_case`
- 方法命名: `snake_case`，私有方法前缀 `_`
- XML ID: `module.model_xxx` 或 `module.view_xxx`
- 视图继承: 使用 `inherit_id` 而非直接修改原视图
- 安全规则: 每个模块必须有 `ir.model.access.csv`

## 模块开发规范（简要）

### 模块命名

- 技术名: 全小写 + 下划线, 如 `library_book`, `sale_management`
- 显示名: 人类可读, 如 `Library Book Management`
- 前缀: 避免与官方模块冲突, 如 `mycompany_` 前缀

### `__manifest__.py` 最小规范

```python
# -*- coding: utf-8 -*-
{
    'name': '模块显示名',
    'version': '1.0.0',
    'category': 'Uncategorized',
    'summary': '一句话描述',
    'author': 'DTCloud',
    'license': 'LGPL-3',
    'depends': ['base', 'mail'],
    'data': [
        'security/ir.model.access.csv',
        'views/model_views.xml',
        'views/model_menus.xml',
    ],
    'installable': True,
    'application': False,
}
```

### 目录结构（模块骨架）

```
module_name/
├── __init__.py
├── __manifest__.py
├── models/        # 业务模型
├── views/         # 视图 + 菜单
├── security/      # ir.model.access.csv（必需）+ security.xml
├── controllers/   # HTTP 控制器（可选）
├── wizard/        # 向导 TransientModel（可选）
├── report/        # 报表（可选）
├── data/          # 初始化/演示数据（可选）
├── static/        # 静态资源（可选）
├── tests/         # 单元测试（TransactionCase）
├── i18n/          # 翻译文件（可选）
└── upgrade/       # 数据库迁移脚本（可选）
```

### 核心写法提示

- 模型基类：`models.Model`（持久化）/ `models.TransientModel`（向导）/ `models.AbstractModel`（mixin）
- x2many 赋值用 `dtcloud.Command`：`Command.create/update/delete/link/unlink/clear/set`
- 计算字段：`compute='_compute_x'` + `@api.depends(...)`；约束用 `@api.constrains`
- Controller：JSON-RPC 用 `type='json', auth='user'`，URL 规范 `/api/<模块>/<模型>/<操作>`
- **完整的字段/视图/Widget/Action/安全/测试/迁移速查表 → `/skill dtcloud-module`**

## 受保护文件

- `__manifest__.py` — 模块清单
- `__init__.py` — 模块初始化
- `security/` — 权限配置
- `i18n/` — 翻译文件
- `Cargo.lock` — Rust 依赖锁 (如适用)
- `requirements.txt` — Python 依赖
