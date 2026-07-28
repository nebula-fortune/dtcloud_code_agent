---
name: dtcloud-setup
description: 从零搭建 DTCloud 开发环境 — 跨平台 (Linux/macOS/Windows)
user_invocable: true
argument_hint: "[--force] [--db NAME]"
allowed_tools: ["Bash"]
---

# DTCloud 环境搭建 (跨平台)

自动检测操作系统，适配 Linux/macOS/Windows。纯 Python 脚本，无 shell 依赖。

## 使用方式

```
/skill dtcloud-setup
/skill dtcloud-setup --force
```

## 执行流程

| 步骤 | Linux/macOS | Windows |
|------|-------------|---------|
| 克隆框架 | `git clone` (3 次重试) | `git clone` via PowerShell |
| venv | `python3.11 -m venv` | `python -m venv` |
| pip | `.venv/bin/pip` | `.venv\Scripts\pip.exe` |
| 数据库 | `createdb` + PGPASSWORD | `createdb` + pgpass.conf |
| import | `.venv/bin/python` | `.venv\Scripts\python.exe` |
| init base | `PGPASSWORD=xxx dtcloud.py --init=base` | `dtcloud.py --init=base` |

## 环境变量

| 变量 | 默认值 | 说明 |
|------|--------|------|
| `PYTHON` | python3 / python | Python 解释器 |
| `DB_NAME` | dtcloud_dev | 数据库名 |
| `DB_USER` | dtcloud | 数据库用户 |
| `DB_PASS` | dtcloud | 数据库密码 |
| `DTCLOUD_BRANCH` | DTCloud-5.18 | 框架 Git 分支 |

## 前置条件

- Git 已安装
- Python 3.11+ 已安装
- PostgreSQL 已安装并运行
- 数据库用户 `dtcloud` 已创建（需要 createdb 权限）
