#!/bin/bash
# dtcloud-setup.sh — DTCloud 环境一键搭建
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
        --force) FORCE=true ;;
        --db) DB_NAME="$2"; shift ;;
        --db-user) DB_USER="$2"; shift ;;
        --db-pass) DB_PASS="$2"; shift ;;
        --branch) GIT_BRANCH="$2"; shift ;;
        --python) PYTHON="$2"; shift ;;
        -h|--help)
            echo "用法: dtcloud-setup [选项]"
            echo "  --force      强制重建"
            echo "  --db NAME    数据库名 (默认 dtcloud_dev)"
            echo "  --db-user U  数据库用户 (默认 dtcloud)"
            echo "  --db-pass P  数据库密码 (默认 dtcloud)"
            echo "  --branch B   Git 分支 (默认 DTCloud-5.18)"
            echo "  --python P   Python 版本 (默认 python3.11)"
            exit 0 ;;
        *) echo "未知参数: $1"; exit 1 ;;
    esac
    shift
done

# 1. 清理
if $FORCE && [ -d "$FRAMEWORK_DIR" ]; then
    echo "🗑 删除已有框架..." && rm -rf "$FRAMEWORK_DIR"
fi

# 2. 克隆
if [ ! -f "$FRAMEWORK_DIR/dtcloud.py" ]; then
    echo "📦 克隆 DTCloud ($GIT_BRANCH)..."
    for i in 1 2 3; do
        git clone --depth 1 --branch "$GIT_BRANCH" "$GIT_URL" "$FRAMEWORK_DIR" 2>/dev/null && break
        rm -rf "$FRAMEWORK_DIR"; sleep 5
    done
fi
[ -f "$FRAMEWORK_DIR/dtcloud.py" ] || { echo "❌ 克隆失败"; exit 1; }

# 3. venv
if [ ! -d "$FRAMEWORK_DIR/.venv" ] || $FORCE; then
    echo "🐍 venv..." && rm -rf "$FRAMEWORK_DIR/.venv"
    $PYTHON -m venv "$FRAMEWORK_DIR/.venv"
fi

# 4. 依赖
echo "📦 pip install..."
sed -i 's/cryptography==44.0.1/cryptography>=44/' "$FRAMEWORK_DIR/requirements.txt" 2>/dev/null || true
"$FRAMEWORK_DIR/.venv/bin/pip" install -q -r "$FRAMEWORK_DIR/requirements.txt"

# 5. 数据库
echo "🗄 数据库 $DB_NAME..."
PGPASSWORD="$DB_PASS" createdb -U "$DB_USER" -h localhost "$DB_NAME" 2>/dev/null || echo "  已存在"

# 6. 验证 import
echo "🔍 import dtcloud..."
cd "$FRAMEWORK_DIR"
"$FRAMEWORK_DIR/.venv/bin/python" -c "import sys; sys.path.insert(0,'.'); import dtcloud; print('✅ import OK')"

# 7. 初始化 base
echo "🏗 init base..."
PGPASSWORD="$DB_PASS" "$FRAMEWORK_DIR/.venv/bin/python" "$FRAMEWORK_DIR/dtcloud.py" \
    -d "$DB_NAME" --db_host=localhost --db_user="$DB_USER" --db_password="$DB_PASS" \
    --init=base --stop-after-init

echo "✅ DTCloud 环境搭建完成"
