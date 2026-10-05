#!/usr/bin/env bash
set -euo pipefail

MODE="${1:-full}"
if [[ "$#" -gt 1 || ( "$MODE" != "quick" && "$MODE" != "full" && "$MODE" != "release" ) ]]; then
    echo "usage: $0 [quick|full|release]" >&2
    exit 2
fi

node scripts/check-release-version.mjs
node --test scripts/*.test.mjs
# 棘轮门禁：unwrap/TODO 等债务指标只许减少（基线 scripts/ratchet-baseline.json）。
node scripts/check-ratchet.mjs
cargo fmt --all --check
# desktop/src-tauri 是独立 workspace，根 fmt/clippy 覆盖不到，需单独跑。
cargo fmt --manifest-path desktop/src-tauri/Cargo.toml --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets
npm run lint
npm run typecheck --workspaces --if-present
npm run check:i18n

if [[ "$MODE" == "quick" ]]; then
    # bundle 预算必须进 quick：!90 起设置中心静态导入把 entry 拱破基线
    # 数周无人发现（quick 不含 check:bundle，PR 全走 quick）。构建产物
    # 已由 npm run build 生成时此步只做尺寸断言，秒级。
    npm run build
    npm run check:bundle
    cargo test --workspace --lib
    npm test
    exit 0
fi

cargo test --workspace
cargo clippy --manifest-path desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path desktop/src-tauri/Cargo.toml
npm run build
npm run test:coverage
npm run check:bundle
npm run test:e2e

# JS 生产依赖漏洞扫描。npmmirror 镜像的 audit endpoint 返回 404，
# 固定走官方 registry，保证本机与 CI 行为一致。
npm audit --omit=dev --registry=https://registry.npmjs.org

if ! command -v cargo-deny >/dev/null 2>&1; then
    echo "cargo-deny is required for full/release checks; install it with 'cargo install cargo-deny'" >&2
    exit 127
fi
cargo deny check advisories licenses bans sources
# desktop 锁文件含全部 tauri 插件依赖，advisories/licenses 需单独扫描；
# 配置用 desktop 专属 deny.toml（含 gtk-rs unmaintained 家族 ignore 与
# LLVM-exception 许可，与根配置的差异见该文件头注释）。
cargo deny --manifest-path desktop/src-tauri/Cargo.toml --config desktop/src-tauri/deny.toml check advisories licenses bans sources

if [[ "$MODE" == "release" ]]; then
    for command in cargo-machete codespell; do
        if ! command -v "$command" >/dev/null 2>&1; then
            echo "$command is required for release checks" >&2
            exit 127
        fi
    done
    cargo machete
    codespell -S "*.lock,coverage,dist,target,node_modules" -L "ratatui,serde"
fi
