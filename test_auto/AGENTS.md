# DTCloud 项目约定

> 本文件由 `dtcode init dtcloud` 自动生成。
> 编辑它以匹配项目的具体约定。

## 技术栈

- **框架**: DTCloud (基于 Odoo)
- **语言**: Python 3
- **数据库**: PostgreSQL
- **前端**: JavaScript/XML (QWeb 模板)

## 项目结构

- `/home/nebula-dell/.dtcloud-code/dtcloud` — DTCloud 框架源码
- `addons/` — 自定义模块
- `data/` — 演示/初始化数据
- `security/` — 权限/安全规则
- `views/` — 视图定义
- `models/` — 业务模型
- `wizards/` — 向导模型
- `report/` — 报表定义
- `static/` — 静态资源 (CSS/JS/图片)
- `tests/` — 单元测试

## 常用命令

```bash
## 启动 DTCloud 开发服务器
python3 odoo-bin --addons-path=addons -d dtcloud_dev --db_host=localhost --db_user=dtcloud --db_password=dtcloud

## 更新模块
python3 odoo-bin -d dtcloud_dev -u <module_name> --addons-path=addons --stop-after-init

## 安装模块
python3 odoo-bin -d dtcloud_dev -i <module_name> --addons-path=addons --stop-after-init

## 运行测试
python3 odoo-bin -d dtcloud_dev --test-enable --addons-path=addons --stop-after-init -u <module_name>

## 生成翻译文件
python3 odoo-bin -d dtcloud_dev --i18n-export=i18n/zh_CN.po --addons-path=addons --modules=<module_name>
```

## 代码风格

- 遵循 PEP 8 (Python)
- 模型命名: 单数形式, 如 `res.partner`, `sale.order`
- 字段命名: `snake_case`
- 方法命名: `snake_case`
- XML ID: `module.model_xxx` 或 `module.view_xxx`
- 视图继承: 使用 `inherit_id` 而非直接修改原视图
- 安全规则: 每个模块必须有 `ir.model.access.csv`

## 开发规范

### 模型定义
- 每个模型必须有 `_description`
- 使用 `_rec_name` 指定记录名称字段
- 使用 `_order` 指定默认排序
- 使用 `_inherit` 继承已有模型

### 视图
- 使用 `record` 标签定义视图
- 视图命名: `{model_name}.view.{type}` (form/tree/search/kanban)
- 动作命名: `{model_name}.action.{action_name}`

### 安全
- 每个模块创建 `security/` 目录
- 定义 `ir.model.access.csv`
- 记录规则使用 `ir.rule` 模型
- 权限分类: `access_{model_name}_{group_name}`

### 国际化
- 所有字符串使用 `_()` 或 `_t()` 包裹
- 翻译文件放在 `i18n/` 目录
- 默认语言: en_US, 中文翻译: zh_CN

## 受保护文件

- `__manifest__.py` — 模块清单
- `__init__.py` — 模块初始化
- `security/` — 权限配置
- `i18n/` — 翻译文件
- `Cargo.lock` — Rust 依赖锁 (如适用)
- `requirements.txt` — Python 依赖

