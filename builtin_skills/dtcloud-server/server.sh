#!/bin/bash
# dtcloud-server.sh — DTCloud 服务器管理

FRAMEWORK="${HOME}/.dtcloud-code/dtcloud"
CMD="${1:-start}"
PORT="${PORT:-8069}"
DB="${DB:-dtcloud_dev}"
ADDONS="${ADDONS:-addons,addons_ai}"
PIDFILE="${FRAMEWORK}/.dtcloud-server.pid"

case "$CMD" in
    start)
        if [ -f "$PIDFILE" ] && kill -0 $(cat "$PIDFILE") 2>/dev/null; then
            echo "⚠ 服务器已在运行 (PID $(cat $PIDFILE))"; exit 1
        fi
        echo "🚀 启动 (端口 $PORT)..."
        PGPASSWORD=dtcloud nohup "${FRAMEWORK}/.venv/bin/python" "${FRAMEWORK}/dtcloud.py" \
            -d "$DB" --db_host=localhost --db_user=dtcloud --db_password=dtcloud \
            --addons-path="$ADDONS" --http-port="$PORT" \
            > "${FRAMEWORK}/dtcloud-server.log" 2>&1 &
        echo $! > "$PIDFILE"
        sleep 3
        kill -0 $(cat "$PIDFILE") 2>/dev/null && echo "✅ 已启动 ($(cat $PIDFILE))" || echo "❌ 失败: ${FRAMEWORK}/dtcloud-server.log"
        ;;
    stop)
        [ -f "$PIDFILE" ] && kill $(cat "$PIDFILE") 2>/dev/null && rm -f "$PIDFILE" && echo "✅ 已停止" || echo "⚠ 未运行"
        ;;
    restart) bash "$0" stop; sleep 2; bash "$0" start ;;
    status)
        [ -f "$PIDFILE" ] && kill -0 $(cat "$PIDFILE") 2>/dev/null && echo "✅ 运行中 PID $(cat $PIDFILE)" || echo "⏸ 未运行"
        ;;
    logs) tail -f "${FRAMEWORK}/dtcloud-server.log" ;;
    *) echo "用法: dtcloud-server {start|stop|restart|status|logs}" ;;
esac
