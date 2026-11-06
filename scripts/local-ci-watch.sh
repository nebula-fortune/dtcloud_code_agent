#!/usr/bin/env bash
# 本机轮询 CI（AtomGit Actions/Runner 未开放时的替代）：watch master 新提交，
# 自动跑 quality:quick 并落状态文件。由 systemd user 单元（dtcode-ci.service）
# 常驻拉起；也可手动前台运行。
#
# 用法：scripts/local-ci-watch.sh [仓库路径]（默认 $HOME/codes/dtcloud_code_agent）
# 状态：~/.dtcloud-code/ci-watch/status.json + ci-watch.log
# 停止：systemctl --user stop dtcode-ci
#
# 隔离设计：门禁在专用 git worktree（~/.dtcloud-code/ci-watch/worktree，
# detach 到 origin/master）上跑——用户主 checkout 的未提交改动不受影响；
# cargo target 与主开发共享（CARGO_TARGET_DIR=主仓 target）避免全量重编；
# node_modules 在 worktree 内首次 npm ci 安装（后续复用）。
set -euo pipefail

REPO="${1:-$HOME/codes/dtcloud_code_agent}"
STATUS_DIR="$HOME/.dtcloud-code/ci-watch"
WORKTREE="$STATUS_DIR/worktree"
STATUS_JSON="$STATUS_DIR/status.json"
LOG="$STATUS_DIR/ci-watch.log"
INTERVAL="${DT_CI_INTERVAL:-60}"
# 每日 full 档（quality:full ≈25min，含 e2e/deny/coverage）——quick 档无
# e2e，满载 flaky 只有 full 能暴露（!153 的教训）。每天首次过阈值时把
# 当轮门禁升级为 full。
FULL_AT="${DT_CI_FULL_AT:-03:00}"
LAST_FULL_FILE="$STATUS_DIR/last_full_date"

mkdir -p "$STATUS_DIR"
cd "$REPO"

# rustup 环境：systemd user 服务的 PATH 只有系统 cargo（本机曾是 1.81），
# 解析 edition2024 依赖 manifest 直接失败——watcher 连败两次的根因。
# 主开发环境的 toolchain 由 rust-toolchain.toml 管理（当前 1.90），
# watcher 必须同一解析路径。rustup 缺失时保留系统 cargo 并记日志。
if [ -f "$HOME/.cargo/env" ]; then
    # shellcheck disable=SC1091
    . "$HOME/.cargo/env"
fi

log() { echo "$(date '+%F %T') $*" | tee -a "$LOG"; }
log "cargo: $(cargo --version 2>/dev/null || echo '未找到')"

exec 9>"$STATUS_DIR/watch.lock"
flock -n 9 || { echo "已有实例在运行" >&2; exit 0; }

# 专用 worktree：detach 到 origin/master，主 checkout 与分支完全不受影响。
if [ ! -d "$WORKTREE" ]; then
    git worktree add --detach "$WORKTREE" origin/master >>"$LOG" 2>&1
    log "创建 CI worktree: $WORKTREE"
fi

last_head=""
log "本地 CI watcher 启动：repo=$REPO worktree=$WORKTREE interval=${INTERVAL}s"

while true; do
    git fetch origin master --quiet 2>>"$LOG" || { sleep "$INTERVAL"; continue; }
    head_now="$(git rev-parse origin/master 2>/dev/null || echo "")"

    if [ -z "$last_head" ]; then
        # 首轮只记录基线，不触发（避免启动即跑长门禁）。
        last_head="$head_now"
        log "基线: ${head_now:0:12}"
        sleep "$INTERVAL"
        continue
    fi

    if [ "$head_now" != "$last_head" ] && [ -n "$head_now" ]; then
        log "检测到新提交 ${head_now:0:12}，开始 quality:quick"
        ts_start=$(date +%s)
        # 每日 full：新提交到达且过了 FULL_AT 时刻、今天还没跑过 → 升级 full。
        gate="quick"
        today="$(date +%F)"
        if [ "$(date +%H:%M)" \> "$FULL_AT" ] && [ "$(cat "$LAST_FULL_FILE" 2>/dev/null || echo)" != "$today" ]; then
            gate="full"
            echo "$today" > "$LAST_FULL_FILE"
            log "每日 full 档触发（上次: $(cat "$LAST_FULL_FILE" 2>/dev/null || echo '从未')）"
        fi

        # worktree 更新到新提交（detached reset 安全，无本地改动可丢）。
        git -C "$WORKTREE" fetch origin master --quiet
        git -C "$WORKTREE" reset --hard FETCH_HEAD --quiet

        # 共享 cargo 编译缓存（与主开发同一 target/），node_modules 首次装。
        export CARGO_TARGET_DIR="$REPO/target"
        if [ ! -d "$WORKTREE/node_modules" ]; then
            (cd "$WORKTREE" && npm ci --no-audit --no-fund >>"$LOG" 2>&1)
        fi

        if (cd "$WORKTREE" && npm run "quality:$gate" >>"$LOG" 2>&1); then
            verdict="pass"
        else
            verdict="fail"
        fi
        ts_end=$(date +%s)
        dur=$((ts_end - ts_start))

        printf '{"commit":"%s","verdict":"%s","duration_secs":%d,"finished_at":"%s"}\n' \
            "$head_now" "$verdict" "$dur" "$(date '+%F %T')" > "$STATUS_JSON"
        printf '{"commit":"%s","gate":"%s","verdict":"%s","duration_secs":%d}\n' \
            "$head_now" "$gate" "$verdict" "$dur" >> "$LOG"
        log "完成: $verdict（${dur}s）"

        last_head="$head_now"
    fi

    sleep "$INTERVAL"
done
