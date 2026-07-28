---
name: dtcloud-server
description: 管理 DTCloud 开发服务器 (start/stop/restart/status/logs) — 跨平台
user_invocable: true
argument_hint: "[start|stop|restart|status|logs] [--port 8069]"
allowed_tools: ["Bash"]
---

# DTCloud 服务器管理 (跨平台)

启动、停止、重启 DTCloud 开发服务器。纯 Python，支持 Linux/macOS/Windows。

## 参数

| 命令 | 说明 |
|------|------|
| `start` | 启动服务器 |
| `stop` | 停止服务器 |
| `restart` | 重启服务器 |
| `status` | 查看运行状态 |
| `logs` | 查看日志 |

## 环境变量

| 变量 | 默认值 | 说明 |
|------|--------|------|
| `PORT` | 8069 | HTTP 端口 |
| `DB` | dtcloud_dev | 数据库名 |
| `ADDONS` | addons,addons_ai | 模块路径 |

## 使用方式

```
/skill dtcloud-server start
/skill dtcloud-server start --port 8080
/skill dtcloud-server stop
/skill dtcloud-server status
/skill dtcloud-server logs
```

## 实现

内置 `server.py` — 跨平台 Python 脚本:
- Linux/macOS: `os.fork()` + `os.kill()` 守护进程模式
- Windows: `subprocess.CREATE_NEW_PROCESS_GROUP` + `taskkill`
- 共享 PID 文件实现 start/stop 状态追踪
