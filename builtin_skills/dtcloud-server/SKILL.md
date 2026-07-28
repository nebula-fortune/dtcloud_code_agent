---
name: dtcloud-server
description: 管理 DTCloud 开发服务器（启动、停止、重启、状态检查）
user_invocable: true
argument_hint: "[start|stop|restart|status|logs] [--port 8069]"
allowed_tools: ["Bash"]
---

# DTCloud 服务器管理

一键管理 DTCloud 开发服务器，避免手动拼接长长的命令行参数。

## 参数

| 参数 | 默认值 | 说明 |
|------|--------|------|
| `start` | - | 启动服务器 |
| `stop` | - | 停止服务器 |
| `restart` | - | 重启服务器 |
| `status` | - | 查看运行状态 |
| `--port` | 8069 | HTTP 端口 |
| `--db` | dtcloud_dev | 数据库名 |
| `--addons` | addons,addons_ai | 模块路径 |
| `--workers` | 0 | Worker 数量（0=开发模式） |

## 使用方式

```
/skill dtcloud-server start
/skill dtcloud-server start --port 8080 --db mydb
/skill dtcloud-server stop
/skill dtcloud-server status
```

## 脚本

```bash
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
            echo "⚠ 服务器已在运行 (PID $(cat $PIDFILE))"
            exit 1
        fi
        echo "🚀 启动 DTCloud 服务器 (端口 $PORT)..."
        PGPASSWORD=dtcloud nohup "${FRAMEWORK}/.venv/bin/python" "${FRAMEWORK}/dtcloud.py" \
            -d "$DB" --db_host=localhost --db_user=dtcloud --db_password=dtcloud \
            --addons-path="$ADDONS" --http-port="$PORT" \
            > "${FRAMEWORK}/dtcloud-server.log" 2>&1 &
        echo $! > "$PIDFILE"
        sleep 3
        if kill -0 $(cat "$PIDFILE") 2>/dev/null; then
            echo "✅ 服务器已启动 (PID $(cat $PIDFILE), 端口 $PORT)"
        else
            echo "❌ 启动失败，查看日志: ${FRAMEWORK}/dtcloud-server.log"
        fi
        ;;
    stop)
        if [ -f "$PIDFILE" ]; then
            PID=$(cat "$PIDFILE")
            echo "🛑 停止服务器 (PID $PID)..."
            kill "$PID" 2>/dev/null && rm -f "$PIDFILE"
            echo "✅ 已停止"
        else
            echo "⚠ 没有运行中的服务器"
        fi
        ;;
    restart)
        bash "$0" stop
        sleep 2
        bash "$0" start
        ;;
    status)
        if [ -f "$PIDFILE" ] && kill -0 $(cat "$PIDFILE") 2>/dev/null; then
            PID=$(cat "$PIDFILE")
            PORT_INFO=$(ss -tlnp 2>/dev/null | grep "$PID" | awk '{print $4}' || echo "未知")
            echo "✅ 运行中 — PID $PID, 端口 $PORT_INFO"
        else
            echo "⏸ 未运行"
        fi
        ;;
    logs)
        tail -f "${FRAMEWORK}/dtcloud-server.log"
        ;;
    *)
        echo "用法: dtcloud-server {start|stop|restart|status|logs}"
        ;;
esac
```
