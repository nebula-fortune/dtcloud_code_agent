#!/usr/bin/env bash
# scripts/build-windows.sh
#
# 在 Linux/macOS 上零-sudo 交叉编译 DTCloud Code Agent 为 Windows x86_64 可执行文件。
#
# 工具链策略（全部无需 root）：
#   - zig 0.13         作为 C 交叉编译器（cc/c++/ar/ranlib），处理 ring/tree-sitter/sqlite 的 C 代码
#   - cargo-zigbuild   让 cargo 用 zig 作为链接器 + 自动注入 -target
#   - rustup target    x86_64-pc-windows-gnu（Rust 标准库）
#
# 产物：target/x86_64-pc-windows-gnu/release/dtcode.exe
#       静态链接 mingw 运行时，仅依赖 Windows 系统自带 DLL，单文件可在 Windows 10+ 直接运行。
#
# 用法：
#   ./scripts/build-windows.sh              # 编译 + 打包 zip
#   ./scripts/build-windows.sh --no-pack    # 仅编译，不打包
set -euo pipefail

# === 配置 ===
ZIG_VERSION="0.13.0"
TARGET="x86_64-pc-windows-gnu"
if [[ "${1:-}" == "--no-pack" ]]; then PACK=false; else PACK=true; fi

# zig 官方源（实测最可靠；单线程较慢，脚本会优先用 aria2c 多线程加速）
ZIG_URL_BASE="https://ziglang.org/download/${ZIG_VERSION}"
ZIG_TAR="zig-linux-x86_64-${ZIG_VERSION}.tar.xz"

LOCAL_BIN="${HOME}/.local/bin"
LOCAL_SHARE="${HOME}/.local/share"
ZIG_DIR="${LOCAL_SHARE}/zig-${ZIG_VERSION}"
ZIG_BIN="${LOCAL_BIN}/zig"

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

# === 颜色 ===
RED='\033[0;31m'; GREEN='\033[0;32m'; BLUE='\033[0;34m'; YELLOW='\033[0;33m'; NC='\033[0m'
info()  { echo -e "${BLUE}==>${NC} $*"; }
ok()    { echo -e "${GREEN}✔${NC} $*"; }
warn()  { echo -e "${YELLOW}!${NC} $*"; }
die()   { echo -e "${RED}✖${NC} $*" >&2; exit 1; }

# === 1. zig ===
ensure_zig() {
    if [[ -x "${ZIG_BIN}" ]] && "${ZIG_BIN}" version >/dev/null 2>&1; then
        ok "zig 已安装：$(${ZIG_BIN} version)"
        return
    fi
    info "安装 zig ${ZIG_VERSION} 到 ${ZIG_DIR}（零 sudo）"

    mkdir -p "${LOCAL_BIN}" "${LOCAL_SHARE}" /tmp/dtcode-zig
    local tmp="/tmp/dtcode-zig/${ZIG_TAR}"
    local url="${ZIG_URL_BASE}/${ZIG_TAR}"

    # 优先 aria2c 多线程（实测 627KB/s vs 单线程 ~30KB/s）
    if command -v aria2c >/dev/null 2>&1; then
        ok "使用 aria2c 多线程下载"
        aria2c -x16 -s16 -k1M --max-tries=5 --retry-wait=3 \
            --console-log-level=warn -d /tmp/dtcode-zig -o "${ZIG_TAR}" "${url}"
    elif command -v curl >/dev/null 2>&1; then
        warn "未找到 aria2c，回退到 curl（较慢，建议安装：apt install aria2）"
        curl -fL --retry 3 -o "${tmp}" "${url}"
    else
        die "需要 aria2c 或 curl 来下载 zig"
    fi

    tar -xf "${tmp}" -C /tmp/dtcode-zig
    rm -rf "${ZIG_DIR}"
    mv "/tmp/dtcode-zig/zig-linux-x86_64-${ZIG_VERSION}" "${ZIG_DIR}"
    ln -sf "${ZIG_DIR}/zig" "${ZIG_BIN}"
    rm -rf /tmp/dtcode-zig
    ok "zig 安装完成：$(${ZIG_BIN} version)"
}

# === 2. rust target ===
ensure_target() {
    if rustup target list --installed 2>/dev/null | grep -q "${TARGET}"; then
        ok "rust target 已安装：${TARGET}"
        return
    fi
    info "添加 rust target ${TARGET}（清华镜像加速）"
    RUSTUP_DIST_SERVER="https://mirrors.tuna.tsinghua.edu.cn/rustup" \
        rustup target add "${TARGET}"
    ok "rust target 安装完成"
}

# === 3. cargo-zigbuild ===
ensure_zigbuild() {
    if command -v cargo-zigbuild >/dev/null 2>&1; then
        ok "cargo-zigbuild 已安装"
        return
    fi
    info "安装 cargo-zigbuild"
    cargo install cargo-zigbuild --locked
    ok "cargo-zigbuild 安装完成"
}

# === 4. 编译 ===
build() {
    info "开始交叉编译（release）到 ${REPO_ROOT}"
    export PATH="${LOCAL_BIN}:${PATH}"

    # 确保 webui 前端资源存在（rust-embed 编译时嵌入；缺失则构建）
    if [[ ! -d "${REPO_ROOT}/webui/dist" ]]; then
        warn "webui/dist 不存在，构建 webui 前端..."
        (cd "${REPO_ROOT}/webui" && npm install && npm run build) \
            || die "webui 构建失败（可手动：cd webui && npm install && npm run build）"
    fi

    (cd "${REPO_ROOT}" && cargo zigbuild --target "${TARGET}" --release)

    local exe="${REPO_ROOT}/target/${TARGET}/release/dtcode.exe"
    [[ -f "${exe}" ]] || die "未找到产物：${exe}"

    ok "编译完成：${exe}"
    echo -e "  ${BLUE}类型：${NC}$(file -b "${exe}" | cut -d',' -f1-2)"
    echo -e "  ${BLUE}大小：${NC}$(du -h "${exe}" | cut -f1)"

    # 依赖检查：确认无 mingw 运行时 DLL 依赖（单文件可运行）
    if strings "${exe}" | grep -qiE 'libgcc_s|libstdc|libwinpthread'; then
        warn "产物依赖 mingw 运行时 DLL，分发时需随附"
    else
        ok "静态链接确认：无 libgcc/libstdc++/libwinpthread 依赖，单文件可运行"
    fi
}

# === 5. 打包 zip ===
pack() {
    [[ "${PACK}" == "true" ]] || { info "跳过打包（--no-pack）"; return; }

    local exe="${REPO_ROOT}/target/${TARGET}/release/dtcode.exe"
    local ver
    ver="$(grep -m1 '^version' "${REPO_ROOT}/Cargo.toml" | sed 's/.*= *"\(.*\)".*/\1/')"
    local zip_name="dtcode-v${ver}-windows-x86_64.zip"
    local dist="${REPO_ROOT}/dist-windows"

    mkdir -p "${dist}"
    cp "${exe}" "${dist}/dtcode.exe"
    rm -f "${REPO_ROOT}/${zip_name}"
    (cd "${dist}" && zip -j "${REPO_ROOT}/${zip_name}" dtcode.exe) || die "打包失败"

    ok "已打包：${REPO_ROOT}/${zip_name} ($(du -h "${REPO_ROOT}/${zip_name}" | cut -f1))"
}

# === 主流程 ===
info "DTCloud Code Agent — Windows x86_64 交叉编译"
ensure_zig
ensure_target
ensure_zigbuild
build
pack
ok "全部完成"
