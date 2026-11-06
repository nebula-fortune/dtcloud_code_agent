#!/usr/bin/env bash
# 安装本机 CI watcher 为 systemd user 常驻服务（免 root）：
#   scripts/install-local-ci.sh          # 安装并启动 + 开机自启
#   systemctl --user status dtcode-ci    # 查看状态
#   journalctl --user -u dtcode-ci -f    # 跟日志
#   systemctl --user disable --now dtcode-ci   # 卸载（服务文件可删）
set -euo pipefail
REPO="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p ~/.config/systemd/user
cat > ~/.config/systemd/user/dtcode-ci.service <<UNIT
[Unit]
Description=dtcode local CI watcher (quality:quick on master changes)
After=network-online.target

[Service]
ExecStart=$REPO/scripts/local-ci-watch.sh $REPO
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable --now dtcode-ci
systemctl --user status dtcode-ci --no-pager | head -5
