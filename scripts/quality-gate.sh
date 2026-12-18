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
# scripts/tui-smoke/probe 同理（TUI 冒烟探针）；fmt 与平台无关，处处都查。
cargo fmt --manifest-path scripts/tui-smoke/probe/Cargo.toml --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets
# 探针只在 Windows 上构建运行（ConPTY / winapi），CI 是 Ubuntu，所以 clippy
# 与单测只在 Windows 上查；改了探针源码的开发机门禁必须过这一关。
if [[ "${OSTYPE:-}" == msys || "${OSTYPE:-}" == cygwin ]]; then
    cargo clippy --manifest-path scripts/tui-smoke/probe/Cargo.toml --all-targets --locked -- -D warnings
    cargo test --manifest-path scripts/tui-smoke/probe/Cargo.toml --locked --lib
fi
npm run lint
npm run typecheck --workspaces --if-present
npm run check:i18n
# 协议 schema 单一来源（ts-rs 生成物）与 Rust 源同步性检查（quick/full 共通）。
node scripts/check-protocol-schema.mjs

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
# deny 检查带网络韧性：advisory-db 从 github 拉取，受限网络下会
# Connection reset/timeout 而检查本体其实可用缓存库通过。先正常联网跑
#（能刷新 DB）；失败时回落 --offline（缓存库全量校验，语义不减，仅
# 可能滞后最新公告），并在输出中显著标注要求人工知悉。
#
# 参数位置敏感：
#   - `--manifest-path` / `--offline` 是**全局**选项，必须位于子命令之前；
#   - `--config` 的位置**跨版本不同**：0.19 是 `check` 的子命令选项，0.22 又
#     移回全局选项（写在 `check` 之后会 `unexpected argument '--config'`）。
# 写死任一种都会让另一版本上的三条 deny 检查整体失效（参数解析错误被下面的
# 离线回落吞掉，表现为「检查通过」而实际什么都没验）。这里探测一次，两种
# 布局各用各的位置。
#
# 用法：deny_check [manifest-path] [config-path]
deny_config_after_check=""

# 用退出码而不是 `| grep -q`：grep 命中即退出会关闭管道，cargo-deny 收到
# SIGPIPE，在 `set -o pipefail` 下这条管道被判为失败，探测随之误判。
if cargo deny check --config /dev/null --help >/dev/null 2>&1; then
    deny_config_after_check="1"
fi

deny_check() {
    local manifest="${1:-}" config="${2:-}"
    local -a global=() check_opts=()
    [[ -n "$manifest" ]] && global=(--manifest-path "$manifest")
    if [[ -n "$config" ]]; then
        if [[ -n "$deny_config_after_check" ]]; then
            check_opts=(--config "$config")
        else
            global+=(--config "$config")
        fi
    fi
    if ! cargo deny "${global[@]}" check "${check_opts[@]}" advisories licenses bans sources; then
        echo "WARN: cargo deny 联网运行失败——回落离线缓存 advisory-db（检查语义不变，公告库可能滞后，建议网络恢复后重跑刷新）" >&2
        cargo deny --offline "${global[@]}" check "${check_opts[@]}" advisories licenses bans sources
    fi
}
deny_check
# desktop 锁文件含全部 tauri 插件依赖，advisories/licenses 需单独扫描；
# 配置用 desktop 专属 deny.toml（含 gtk-rs unmaintained 家族 ignore 与
# LLVM-exception 许可，与根配置的差异见该文件头注释）。
deny_check desktop/src-tauri/Cargo.toml desktop/src-tauri/deny.toml
# TUI 冒烟探针的锁文件单独审计；配置用探针专属 deny.toml（allow 只含这棵树里
# 实际出现的协议，照搬根列表会产生 unmatched allowance 噪声）。
deny_check scripts/tui-smoke/probe/Cargo.toml scripts/tui-smoke/probe/deny.toml

if [[ "$MODE" == "release" ]]; then
    for command in cargo-machete codespell; do
        if ! command -v "$command" >/dev/null 2>&1; then
            echo "$command is required for release checks" >&2
            exit 127
        fi
    done
    cargo machete
    # 词表忽略：ratatui/serde 为专有名词；unparseable 为项目内既定拼写。其余
    # 为测试字面量（子序列匹配 "abd"、base64 "fo"、截断 fixture "hel"/"thi"、
    # 部分词 "alph"、Latin-1 字节 "caf\xe9"），不是文档错别字。playwright-report/
    # 与 test-results/ 是 e2e 生成产物（本步骤在其后才跑，但本地重跑会残留）；
    # target-windows/ 与 dist-windows/ 是 build-windows.sh 的交叉构建输出（第三方
    # 生成 C 代码），与 target/ 同理排除。
    codespell -S "*.lock,coverage,dist,target,target-windows,dist-windows,node_modules,playwright-report,test-results" \
        -L "ratatui,serde,ser,unparseable,abd,hel,fo,thi,alph,caf"
fi
