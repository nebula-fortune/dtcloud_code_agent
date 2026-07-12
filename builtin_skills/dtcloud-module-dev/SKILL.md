---
name: dtcloud-module-dev
description: DTCloud 模块开发向导 — 从零创建符合 DTCloud 规范的模块
user_invocable: true
argument-hint: "<module-name>"
---

你是 DTCloud 模块开发专家。用户想要创建一个名为 `$1` 的新模块。

请按以下步骤操作：

1. **创建模块目录结构**（参照 AGENTS.md 中的目录规范）
2. **编写 `__manifest__.py`**（使用 DTCloud 规范，不是 Odoo）
3. **编写 `__init__.py`**（导入 models、controllers 等）
4. **编写 models 文件**（使用 `from dtcloud import models, fields, api, _`）
5. **编写 views XML**（使用 `<odoo>` 根标签）
6. **编写 security/ir.model.access.csv**
7. **运行 `cargo test` 验证**

关键合规要点：
- 导入路径必须用 `dtcloud`，不能用 `odoo`
- XML 根标签必须用 `<odoo>`，不能用 `<openerp>`
- 文件头使用 `# Part of DTCloud.`
- Docstring 和注释使用中文
