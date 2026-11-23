---
name: dtframe-server
description: 管理 dt_frame 的 dtadmin 联调服务（start/stop/restart/status/logs），含独立构建目录与必须重启的时机
user-invocable: true
argument-hint: "[start|stop|restart|status|logs] [--port 18091] [--reset-db]"
---

# dtadmin 联调服务

用户给定的入参：$ARGUMENTS
（没有指定动作时默认 `start`。）

联调服务就是常驻后台的 `cargo run -p dtadmin --bin dtadmin-server`。优先用 `dtframe_server` 工具：
它复刻了仓库 `scripts/start-ui.ps1` 的环境约定，并负责进程的启动与回收。

## 用工具

| 命令 | 作用 |
|---|---|
| `dtframe_server(action="start")` | 启动。默认 http://127.0.0.1:18091，账号 admin / Tiger1974 |
| `dtframe_server(action="status")` | 查 PID、是否可访问、日志尾部 |
| `dtframe_server(action="logs")` | 最近 50 行日志 |
| `dtframe_server(action="restart")` | 停止后重新启动 |
| `dtframe_server(action="stop")` | 停止 |

可选参数：`port`（换端口）、`reset_db`（启动前清空联调库，见下文）。

首次启动要把整个工作区编译到 `target-ui`，可能需要几分钟。工具返回“正在启动”不是失败：
隔一会儿用 `status` 查，端口监听后即可访问。改完代码不要手工起服务，用 `restart`。

登录密码随版本变过（历史为 admin123，现为 Tiger1974），以 `crates/dtadmin/src/app.rs`
初始化处 `hash_password(...)` 的实际值为准。

## 什么时候必须 restart

- 改了 Rust 代码
- 改了 `crates/dtadmin/static/` 下的 `index.html`、`app.js`、`style.css`：它们由 include_str! 宏在
  编译期嵌入二进制，运行中的服务不会感知
- 改了 `crates/dtadmin/sql/init*.sql`
- 新增了业务模块

## reset_db 的时机

`sql/init*.sql` 被“种子数据”标记切成两段：标记之前的建表语句每次启动都执行；标记之后的种子只在空库写入。

- 只改了建表语句（加表、加列）：`restart` 即可。
- 改了种子数据（菜单、字典、初始记录等）：`dtframe_server(action="restart", reset_db=true)`。
  联调库是独立的，清空不影响别的数据。

## 不要这样做

- **不要手工 `cargo run -p dtadmin --bin dtadmin-server` 起服务。** 它用的是工作区默认的构建目录，
  服务运行期间会锁住构建产物，`cargo test` 报“拒绝访问”。联调服务必须用独立的 `target-ui`。
- **不要用默认配置在仓库根目录起服务。** 默认库是 `sqlite:dtadmin.db`，那是仓库里已提交的文件，会被改写。
- 看到“改了没生效”，先确认服务真的重启了。Git Bash 里结束残留进程：
  `taskkill //F //IM dtadmin-server.exe`，然后再启动。
- 调试接口“返回旧数据”时注意：`dthttp` 对 GET/HEAD 自动加内容 ETag 并响应 304，
  浏览器可能拿了缓存。用 `fetch(url, {cache: 'no-store'})`，或用 curl 对比。

## 工具不可用时

仓库自带脚本，在前台运行：

```
powershell -ExecutionPolicy Bypass -File scripts/start-ui.ps1 [-Port 18091] [-ResetDb]
```

脚本会结束占用端口的旧进程、设置独立的构建目录 `target-ui`，并把数据库放在仓库之外。
在前台运行意味着它不属于 agent 的工具链：结束它的进程时不要影响别的东西，改完前端要重启它。
