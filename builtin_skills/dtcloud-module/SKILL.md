---
name: dtcloud-module
description: 创建 DTCloud 模块（骨架生成、模型定义、视图、权限、测试）
user_invocable: true
argument_hint: "模块名 [--models 模型1,模型2] [--vue] [--flutter]"
allowed_tools: ["Bash", "write_file", "edit_file"]
---

# DTCloud 模块创建

快速生成 DTCloud 模块骨架，包含模型、视图、权限、控制器、测试。

## 参数

| 参数 | 说明 |
|------|------|
| `module_name` | 模块技术名（如 library_book） |
| `--models` | 模型名列表，逗号分隔 |
| `--vue` | 同时生成 Vue 前端页面 |
| `--flutter` | 同时生成 Flutter 移动端 API |
| `--output` | 输出目录（默认 addons_ai/） |

## 生成内容

```
{module_name}/
├── __manifest__.py          # 模块清单
├── __init__.py
├── models/
│   ├── __init__.py
│   └── {model}.py           # 模型定义
├── views/
│   ├── {model}_views.xml    # form/tree/search 视图
│   └── {model}_menus.xml    # 菜单
├── security/
│   └── ir.model.access.csv  # 权限矩阵
├── controllers/
│   └── controllers.py       # HTTP API
└── tests/
    └── test_{model}.py      # 单元测试
```

## 使用方式

```
/skill dtcloud-module library_book --models book,category
/skill dtcloud-module sale_management --vue --flutter
```

## 脚本

调用内置的 `dtcloud_scaffold` 工具 + `dtcloud_validate` 验证，确保生成的模块结构正确、可直接安装。
