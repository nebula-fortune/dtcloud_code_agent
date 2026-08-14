#!/usr/bin/env bash
set -euo pipefail

# dtcloud-code — 一键安装脚本
# Usage: git clone https://atomgit.com/zyfsz/dtcloud_code_agent.git &&
#        bash dtcloud_code_agent/install.sh

APP_NAME="dtcode"
REPO="zyfsz/dtcloud_code_agent"
ATOMGIT_BASE="https://atomgit.com"
BIN_DIR="${XDG_BIN_HOME:-$HOME/.local/bin}"
INSTALL_DIR="${INSTALL_DIR:-$BIN_DIR}"

# --- 颜色 ---
RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
NC='\033[0m' # No Color

echo -e "${BLUE}==>${NC} Installing ${APP_NAME}…"

# 确保目标目录存在
mkdir -p "$INSTALL_DIR"

# 检测平台
OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Linux)  TARGET="x86_64-unknown-linux-gnu" ;;
    Darwin)
        case "$ARCH" in
            arm64) TARGET="aarch64-apple-darwin" ;;
            x86_64) TARGET="x86_64-apple-darwin" ;;
            *) echo -e "${RED}Unsupported architecture: ${ARCH}${NC}"; exit 1 ;;
        esac
        ;;
    *) echo -e "${RED}Unsupported OS: ${OS}${NC}"; exit 1 ;;
esac

# 尝试使用预编译二进制（如果 release 里有）
ARCHIVE="${APP_NAME}-${TARGET}.tar.gz"
SUMS="SHA-256SUMS"
RELEASE_BASE="${ATOMGIT_BASE}/${REPO}/releases/latest/download"
ARCHIVE_PATH="/tmp/${ARCHIVE}"
SUMS_PATH="/tmp/${APP_NAME}-${SUMS}"
# 只允许 HTTPS + TLS 1.2+，拒绝降级到明文或旧协议
CURL_OPTS=(--proto "=https" --tlsv1.2 -fsSL)

# sha256sum 在 macOS 上默认缺失，退回 shasum
sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    else
        shasum -a 256 "$1" | awk '{print $1}'
    fi
}

checksum_fail() {
    echo -e "${RED}✖${NC} $1" >&2
    rm -f "$ARCHIVE_PATH" "$SUMS_PATH"
    exit 1
}

if curl "${CURL_OPTS[@]}" -o "$ARCHIVE_PATH" "${RELEASE_BASE}/${ARCHIVE}" 2>/dev/null; then
    # 二进制已下载：必须完成 SHA-256 校验，任何一步失败都明确报错退出，
    # 不允许静默安装未校验的产物。
    curl "${CURL_OPTS[@]}" -o "$SUMS_PATH" "${RELEASE_BASE}/${SUMS}" 2>/dev/null \
        || checksum_fail "Failed to download ${SUMS}; refusing to install unverified binary"
    EXPECTED="$(awk -v f="$ARCHIVE" '$2 == f {print $1}' "$SUMS_PATH")"
    [ -n "$EXPECTED" ] || checksum_fail "${ARCHIVE} not listed in ${SUMS}; refusing to install"
    ACTUAL="$(sha256_of "$ARCHIVE_PATH")"
    [ "$EXPECTED" = "$ACTUAL" ] \
        || checksum_fail "SHA-256 mismatch for ${ARCHIVE}: expected ${EXPECTED}, got ${ACTUAL}"
    echo -e "${GREEN}✔${NC} Checksum verified"
    tar tzf "$ARCHIVE_PATH" "${APP_NAME}" >/dev/null 2>&1 \
        || checksum_fail "Archive ${ARCHIVE} does not contain ${APP_NAME}"
    echo -e "${GREEN}✔${NC} Downloaded pre-built binary"
    tar xzf "$ARCHIVE_PATH" -C /tmp/
    mv /tmp/${APP_NAME} "${INSTALL_DIR}/${APP_NAME}"
    rm -f "$ARCHIVE_PATH" "$SUMS_PATH"
else
    rm -f "$ARCHIVE_PATH" "$SUMS_PATH"
    # 没有预编译二进制 → 从源码构建
    echo -e "${BLUE}==>${NC} No pre-built binary found. Building from source…"
    echo -e "${BLUE}==>${NC} This requires Rust to be installed: https://rustup.rs"

    if ! command -v cargo &>/dev/null; then
        echo -e "${RED}✖${NC} cargo not found. Please install Rust first:"
        echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
        exit 1
    fi

    BUILD_DIR=$(mktemp -d)
    git clone --depth 1 "${ATOMGIT_BASE}/${REPO}.git" "$BUILD_DIR" 2>/dev/null || {
        echo -e "${RED}✖${NC} Failed to clone repository"
        rm -rf "$BUILD_DIR"
        exit 1
    }

    cd "$BUILD_DIR"
    echo -e "${BLUE}==>${NC} Building release binary (this may take a few minutes)…"
    # `release-lto` profile: `lto = "fat"` + `codegen-units = 1` — produces a
    # ~15-20% smaller binary than the default `release` profile (which uses
    # `lto = "thin"`). Build time is ~3-5x longer (currently ~5 min on a
    # modern laptop), so a `DTCODE_SKIP_LTO=1` env var is honoured for fast
    # dev installs.
    if [ -n "${DTCODE_SKIP_LTO:-}" ]; then
        echo -e "${BLUE}==>${NC} DTCODE_SKIP_LTO set; using default release profile (faster)"
        cargo build --release --quiet 2>&1 | tail -5
        cp "target/release/${APP_NAME}" "${INSTALL_DIR}/${APP_NAME}"
    else
        cargo build --profile release-lto --quiet 2>&1 | tail -5
        cp "target/release-lto/${APP_NAME}" "${INSTALL_DIR}/${APP_NAME}"
    fi
    cd / && rm -rf "$BUILD_DIR"
fi

chmod +x "${INSTALL_DIR}/${APP_NAME}"

echo -e "${GREEN}✔${NC} Installed to ${INSTALL_DIR}/${APP_NAME}"
echo ""

# 检查 PATH
case ":$PATH:" in
    *:"$INSTALL_DIR":*) ;;
    *)
        echo -e "${BLUE}==>${NC} ${INSTALL_DIR} is not in your PATH. Add it:"
        echo "  export PATH=\"\$PATH:${INSTALL_DIR}\""
        echo "  # 然后:"
        echo "  dtcode setup"
        ;;
esac

echo -e "${GREEN}✔${NC} Done! Run ${APP_NAME} --help to get started."
echo "  ${APP_NAME} setup    # 首次配置"
echo "  ${APP_NAME} chat     # 交互式聊天"
