#!/usr/bin/env bash
set -euo pipefail

MODE="${1:-full}"
if [[ "$#" -gt 1 || ( "$MODE" != "quick" && "$MODE" != "full" && "$MODE" != "release" ) ]]; then
    echo "usage: $0 [quick|full|release]" >&2
    exit 2
fi

node scripts/check-release-version.mjs
node --test scripts/*.test.mjs
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets
npm run lint
npm run typecheck --workspaces --if-present

if [[ "$MODE" == "quick" ]]; then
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
