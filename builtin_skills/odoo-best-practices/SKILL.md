---
name: odoo-best-practices
description: Odoo/DTCloud 开发最佳实践速查
user_invocable: true
---

## DTCloud 开发最佳实践

### 模型规范
- 使用 `models.Model`（持久化）/ `models.TransientModel`（向导）/ `models.AbstractModel`（抽象）
- 字段命名 `snake_case`，模型命名单数形式
- 计算字段必须声明 `@api.depends` 和 `store=True`
- 使用 `tracking=True` 追踪关键字段变更

### 视图规范
- 使用 `inherit_id` 扩展视图，不要直接修改原视图
- xpath position: `inside`/`after`/`before`/`replace`
- widget 选择：`badge`（状态）/ `boolean_toggle`（开关）/ `many2many_tags`（标签）

### 安全规范
- 每个模块必须有 `ir.model.access.csv`
- 使用记录规则（`ir.rule`）实现行级权限
- 用户组使用 `implied_ids` 层级继承

### 性能规范
- 避免在循环中调用 `search`/`read`，使用 `read_group` 批量查询
- 使用 `search_fetch()` 合并查询（v18+）
- Many2many/One2many 赋值使用 `Command` 对象

### 测试规范
- 使用 `TransactionCase`（每测试独立事务）
- 使用 `SavepointCase` 共享 setUp（性能更好）
- 测试方法命名 `test_<行为>`
