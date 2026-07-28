---
name: dtcloud-setup
description: 从零搭建 DTCloud 开发环境（克隆框架、创建 venv、安装依赖、初始化数据库）
user_invocable: true
argument_hint: "[--force] [--db dtcloud_dev]"
allowed_tools: ["Bash"]
---

# DTCloud 环境搭建

自动完成 DTCloud 开发环境的全部搭建工作，无需 AI 逐轮交互。

## 参数

| 参数 | 默认值 | 说明 |
|------|--------|------|
| `--force` | false | 强制重建（删除已有环境） |
| `--db` | dtcloud_dev | 数据库名称 |
| `--db-user` | dtcloud | 数据库用户 |
| `--db-pass` | dtcloud | 数据库密码 |
| `--branch` | DTCloud-5.18 | 框架 Git 分支 |
| `--python` | python3.11 | Python 版本 |

## 执行步骤

1. 克隆 DTCloud 框架 (gitee.com/dtcloud360/dtcloud)
2. 创建 Python venv 并安装依赖
3. 创建 PostgreSQL 数据库
4. 初始化 base 模块 (`--init=base --stop-after-init`)
5. 验证 `import dtcloud` 成功

## 使用方式

在聊天中输入: `/skill dtcloud-setup` 或 `/skill dtcloud-setup --force`

## 脚本

```bash
#!/bin/bash
# dtcloud-setup.sh — DTCloud 环境一键搭建
# 用法: bash dtcloud-setup.sh [--force] [--db NAME] [--db-user USER] [--db-pass PASS]

set -e

FRAMEWORK_DIR="${HOME}/.dtcloud-code/dtcloud"
GIT_URL="https://gitee.com/dtcloud360/dtcloud.git"
GIT_BRANCH="${DTCLOUD_BRANCH:-DTCloud-5.18}"
PYTHON="${PYTHON:-python3.11}"
DB_NAME="${DB_NAME:-dtcloud_dev}"
DB_USER="${DB_USER:-dtcloud}"
DB_PASS="${DB_PASS:-dtcloud}"
FORCE=false

while [[ $# -gt 0 ]]; do
    case "$1" in
        --force) FORCE=true; shift ;;
        --db) DB_NAME="$2"; shift 2 ;;
        --db-user) DB_USER="$2"; shift 2 ;;
        --db-pass) DB_PASS="$2"; shift 2 ;;
        --branch) GIT_BRANCH="$2"; shift 2 ;;
        *) echo "未知参数: $1"; exit 1 ;;
    esac
done

# 1. 清理（如果需要）
if $FORCE && [ -d "$FRAMEWORK_DIR" ]; then
    echo "🗑 删除已有框架..."
    rm -rf "$FRAMEWORK_DIR"
fi

# 2. 克隆框架
if [ ! -f "$FRAMEWORK_DIR/dtcloud.py" ]; then
    echo "📦 克隆 DTCloud 框架 ($GIT_BRANCH)..."
    for i in 1 2 3; do
        git clone --depth 1 --branch "$GIT_BRANCH" "$GIT_URL" "$FRAMEWORK_DIR" 2>/dev/null && break
        rm -rf "$FRAMEWORK_DIR"
        sleep 5
    done
fi

if [ ! -f "$FRAMEWORK_DIR/dtcloud.py" ]; then
    echo "❌ 克隆失败"
    exit 1
fi

# 3. 创建 venv
if [ ! -d "$FRAMEWORK_DIR/.venv" ] || $FORCE; then
    echo "🐍 创建 Python venv..."
    rm -rf "$FRAMEWORK_DIR/.venv"
    $PYTHON -m venv "$FRAMEWORK_DIR/.venv"
fi

# 4. 安装依赖
echo "📦 安装 Python 依赖..."
sed -i 's/cryptography==44.0.1/cryptography>=44/' "$FRAMEWORK_DIR/requirements.txt" 2>/dev/null || true
"$FRAMEWORK_DIR/.venv/bin/pip" install -q -r "$FRAMEWORK_DIR/requirements.txt"

# 5. 创建数据库
echo "🗄 创建数据库 $DB_NAME..."
PGPASSWORD="$DB_PASS" createdb -U "$DB_USER" -h localhost "$DB_NAME" 2>/dev/null || \
    echo "  数据库已存在（跳过）"

# 6. 验证 import
echo "🔍 验证 import dtcloud..."
cd "$FRAMEWORK_DIR"
"$FRAMEWORK_DIR/.venv/bin/python" -c "import sys; sys.path.insert(0,'.'); import dtcloud; print('✅ import dtcloud 成功')"

# 7. 初始化 base
echo "🏗 初始化 base 模块..."
PGPASSWORD="$DB_PASS" "$FRAMEWORK_DIR/.venv/bin/python" "$FRAMEWORK_DIR/dtcloud.py" \
    -d "$DB_NAME" --db_host=localhost --db_user="$DB_USER" --db_password="$DB_PASS" \
    --init=base --stop-after-init

echo "✅ DTCloud 环境搭建完成"
```
