---
name: dtcloud-setup
description: 从零搭建 DTCloud 开发环境 — 自动安装 PostgreSQL + 跨平台
user_invocable: true
argument_hint: "[--force] [--auto-install] [--db NAME]"
allowed_tools: ["Bash"]
---

# DTCloud 环境搭建 (全自动)

自动检测并安装缺失的组件：
1. 检测 PostgreSQL → 未安装则询问 → 自动安装
2. 创建数据库用户 `dtcloud`
3. 克隆框架 → venv → pip → 建库 → init base

## 使用方式

```
/skill dtcloud-setup
/skill dtcloud-setup --force --auto-install
```

## PostgreSQL 自动安装

| 系统 | 安装方式 |
|------|----------|
| Ubuntu/Debian | `apt-get install postgresql` + `systemctl start` |
| CentOS/RHEL | `dnf/yum install postgresql-server` |
| macOS | `brew install postgresql@16` + `brew services start` |
| Windows | 提示从 postgresql.org 下载（需手动安装） |

## 参数

| 参数 | 说明 |
|------|------|
| `--force` | 强制重建已有环境 |
| `--auto-install` | 自动安装 PostgreSQL（不询问） |
| `--db NAME` | 数据库名 (默认 dtcloud_dev) |

## 环境变量

| 变量 | 默认值 |
|------|--------|
| `DB_NAME` | dtcloud_dev |
| `DB_USER` | dtcloud |
| `DB_PASS` | dtcloud |
| `DTCLOUD_BRANCH` | DTCloud-5.18 |
| `PYTHON` | python3 / python |
