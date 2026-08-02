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

- **虚拟环境位置**: `{dtcloud_path_str}/.venv/`（`dtcode init dtcloud` 自动创建）
- **激活**: `source {dtcloud_path_str}/.venv/bin/activate`
- **不激活直接用**: `{dtcloud_path_str}/.venv/bin/python odoo-bin ...`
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
{{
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
}}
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
            if local.exists()
                || dir.join("dtcloud-code.toml").exists()
                || dir.join("AGENTS.md").exists()
            {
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
