# Batch 7.2 RFC：共享后台 daemon（opt-in）+ automations

> 建立日期：2026-10-21（分支 `feat/batch7-rfc`）
> 上游条目：[coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md) §3 Batch 7.2（工时 40h，红线见其 §5.1）。
> 对标证据：[codex-opencode.md](../../reports/oss-bench-2026-10/codex-opencode.md)（Codex 0.154→0.163 daemon 一手时间线）、[popular-cli-agents.md](../../reports/oss-bench-2026-10/popular-cli-agents.md)（DSH / OpenHands automations、goose v1.49）。
> 本 RFC 只做设计，不改生产代码；所有「现状」引用均为本仓代码实读（file:line，2026-10-21，`feat/batch7-rfc` 分支）。

---

## 0. 结论摘要

1. **daemon 内嵌 serve HTTP 层，不并行两套**：把 serve 的 axum Router + AppState（serve.rs:78-79、483-512）抽成可复用构建函数，daemon 进程 = SessionManager + TURNS + BgManager + TaskDispatcher + automations 调度器 + 同一份 Router。理由：TURNS（webui.rs:235-236）与 BgManager（bg_session.rs:38）都是进程内状态，两个常驻进程必然 split-brain。
2. **单实例 = IPC socket 本身**：Windows named pipe `\\.\pipe\dtcloud-code-daemon` / Unix domain socket `~/.dtcloud-code/daemon.sock`，首个实例独占创建，后续 `start` 探测到即报「已在运行」并退出，无需额外锁文件仲裁。
3. **automations 用独立时间调度器，执行层复用现有设施**：`task_dispatcher` 是「文件事件 + SQLite 认领」的跨进程协调器（task_dispatcher.rs:1-6），不是时间调度器；cron 触发判定在 daemon 内新增轻量循环，每次触发落到与 chat turn 相同的 Agent 执行路径。
4. **红线逐条硬化**：默认不自启、不装服务；`stop` 默认排空进行中 turn；自动更新默认关且 quiesce 前绝不换二进制；`/api/admin/stats`（serve.rs:512）扩展为 daemon 资源面板。
5. **迁移零破坏**：serve/webui/TUI/Desktop 现行为全部保留；attach 均为显式 opt-in，分四期落地（§6，合计 40h，与计划文档 Batch 7.2 一致）。

---

## 1. 现状盘点（实读证据）

### 1.1 serve：多会话 HTTP 服务，但生命周期是「前台进程」

| 事实 | 位置 |
|---|---|
| serve 用 `SessionManager`（cap=32）做每会话 agent 池 | serve.rs:435 `SessionManager::with_max_sessions(factory, 32)`；factory 见 serve.rs:11-36 |
| AppState 持有 `Arc<SessionManager>` 等共享状态 | serve.rs:78-79 |
| 路由表：/api/chat、/api/chat/stream（SSE）、/api/chat/cancel、session new/branch/delete/rename、history、pending、checkpoint、watch、resume、sessions、tools、mode(s)、admin/stats | serve.rs:483-512 |
| SSE 流：agent unbounded → 有界 1024 条转发，慢客户端截断断连 | serve.rs:1376（handler）、1468（容量）、1482（forwarder） |
| turn 注册表 TURNS 是进程内 `static LazyLock<Mutex<HashMap<String, JoinHandle>>>`；同会话新 turn abort 旧 turn | webui.rs:235-236、240-245、257-262（abort_turn，被 cancel_handler 使用） |
| WebUI 会话 token 仅存进程内 HashSet，注释明言「靠进程退出清理，无 TTL」 | webui.rs:151、216-218 |
| serve 监听 TCP、`axum::serve` **无 graceful shutdown**，Ctrl-C 即断 | serve.rs:455（提示语）、458-459 |
| 删除会话拒绝进行中 turn（先 abort 再 delete，409 可重试） | serve.rs:265 |

### 1.2 core：会话池、后台会话、任务派发

| 事实 | 位置 |
|---|---|
| `SessionManager`：`PoolState { agents: HashMap<String, Arc<Mutex<Agent>>>, last_access }`，每会话一把 tokio Mutex | session_manager.rs:43-48 |
| `get_or_create`：快路径 + `spawn_blocking` 构建/恢复历史 + 双检去重 | session_manager.rs:130-160 |
| 容量逐出：只逐最旧 **idle**；全员 busy 时容忍超限，绝不打断 live turn | session_manager.rs:184-208 |
| `evict`/`delete` 语义：busy 会话拒绝；历史持久化在 session_store 不受驱逐影响 | session_manager.rs:213-238 |
| `stats()`/`runtime_sessions()`：busy/idle 快照，供 /api/admin/stats | session_manager.rs:77、113 |
| `BgManager`（max 16 slots）：`/bg` 后台会话，spawn/cancel（CancellationToken）/update_status/list | bg_session.rs:37-42、61-65、107-118、145、159 |
| `/bg` 的 BgManager **每 REPL/TUI 进程一份** | repl.rs:47-49；tui/app/commands.rs:660、834-839；handlers/background.rs:5-19 |
| `TaskDispatcher`：notify watcher 监视 `~/.dtcode-task-queue/tasks/`，新任务文件 fork `dtcode task-run`；子进程原子 `claim_task` 防双跑 | task_dispatcher.rs:1-6、88、101、107-119；task_registry.rs:133-138 |
| `TaskWatcher`：watch inbox/<parent>/ 完成事件，watcher 必须在 blocking 线程保活 | task_dispatcher.rs:273-308 |
| 跨进程登记：`~/.dtcode-task-queue/registry.db`，WAL + synchronous NORMAL | task_registry.rs:1-4、72-73 |
| 派发器为进程内 lazy 单例 | task_dispatcher.rs:254-259；subagent.rs:252 |
| Windows 事件适配：原子写 temp+rename、rename 事件映射 Modify | task_dispatcher.rs:57-64、80 |

### 1.3 三端连接形态（当前互相独立）

| 端 | 形态 | 证据 |
|---|---|---|
| WebUI（浏览器） | 连 `dtcode serve`（127.0.0.1:8787）或 `dtcode webui`（127.0.0.1:18787，一次性 token + 自动开浏览器） | main.rs:206、225-226 |
| TUI / chat REPL | **进程内**自建 Agent 与 BgManager，不经过 serve | repl.rs:47-49 |
| Desktop（Tauri） | **独立 workspace**，直接 path 依赖 core，进程内 `Agent::new`，隐式单会话 | desktop/src-tauri/Cargo.toml（`[workspace]` + `dtcloud-code-core = { path = ... }`）；chat.rs:369、489-490 |

### 1.4 结论：缺的是「跨端共享的常驻宿主」

会话持久层（session_store）、任务登记（registry.db）、turn 恢复（pending/resume，serve.rs:496/507）都已是共享或可共享的；不共享的只有**进程内运行态**：SessionManager 池、TURNS、BgManager、dispatcher。daemon 的本质 = 把这四样搬进一个显式生命周期可控的常驻进程，并给三端一个 IPC 通道。

---

## 2. 架构决策

### D1 常驻进程形态与单实例标识（对应任务 ①⑤）

**CLI**：`main.rs:160` 的 `enum Commands` 新增（沿现有 clap 声明式风格）：

```
dtcode daemon start   [--addr <ipc>] [--http <addr>] [--detach]
dtcode daemon stop    [--timeout <secs>] [--force]
dtcode daemon status  [--json]
dtcode daemon restart
```

**单实例标识：socket 即锁**，不引入第二个仲裁物：

- Windows：named pipe `\\.\pipe\dtcloud-code-daemon`（`tokio::net::windows::named_pipe`）。`start` 先以 `ClientOptions` connect：连通 ⇒ 已有实例（读其 `/daemon/whoami` 取 pid/version 后退出，exit 0 + 明确提示）；`ERROR_FILE_NOT_FOUND` ⇒ 本实例成为 server。
- Unix：`$XDG_RUNTIME_DIR/dtcloud-code/daemon.sock`（回退 `~/.dtcloud-code/daemon.sock`，chmod 600）。socket 文件存在 ⇒ 尝试 connect：成功 ⇒ 已运行退出；ECONNREFUSED ⇒ 陈旧 socket，删除后 bind（bind 后以 `stat` 校验自己持有，防并发 start 竞态）。
- **不用 Windows 服务 / launchd 常驻做默认形态**：服务化引入 SYSTEM 账户与会话 0 隔离问题，与红线「默认 opt-in」冲突；macOS/Windows 的开机自启仅提供**用户级**、需显式确认的模板（§4.4）。

**IPC 协议**：socket 上跑 HTTP/1.1 + SSE（与 /api/* 同构），复用 axum Router 直接 `serve` 在 UDS/named pipe 上。CLI 控制命令（start/stop/status/automation 管理）走同一 socket 的 `/daemon/*` 端点，避免再造一套 RPC。

### D2 与 serve 的关系：内嵌同一套 HTTP 层（对应任务 ②）

**决策：内嵌，不是并行两套。**

- 把 serve.rs:483-512 的 Router 构建（含 auth 中间件）抽为 `pub fn build_router(state: AppState) -> Router`；serve 与 daemon 共用。`ServeAgentFactory`（serve.rs:11-36）、`AppState`（serve.rs:78-79）原样复用。
- daemon 进程内只存在一份 SessionManager / TURNS / BgManager / dispatcher，WebUI 经 HTTP、TUI/Desktop 经 IPC 连接的是**同一份运行态**。并行两套会出现「TUI 的 /bg 与 WebUI 的会话互不可见、且双方都持有同名 session 的 agent」的 split-brain——TURNS 的「同会话串行」约束（webui.rs:240-245）只在单进程内有意义。
- serve 的 HTTP 监听（TCP 127.0.0.1）在 daemon 内**默认关闭**，`start --http` 或 `[daemon] http_addr` 显式开启；默认只有本机用户可连的 UDS/named pipe。`dtcode serve`/`dtcode webui` **保持现状不动**（§5 迁移）。

### D3 三端如何连接（对应任务 ①）

| 端 | daemon 模式 | 说明 |
|---|---|---|
| WebUI | `daemon --http 127.0.0.1:<port>` 开启 loopback TCP 后，WebUI 以现有 HTTP 客户端直连；auth 沿用 webui.rs 一次性 bootstrap + session token 范式 | daemon 常驻后 webui.rs:216-218 「靠进程退出清理」的前提失效，session token 需补 TTL（§4.5） |
| TUI | `dtcode chat --daemon` / `[daemon] attach = true`：chat REPL 与 TUI 改为 IPC 客户端；turn 流复用 SSE 事件协议（`StreamEvent`），本地不建 Agent | TUI 的 `/bg`（tui/app/commands.rs:660）与 REPL 的 `/bg`（handlers/background.rs）改查 daemon 的 BgManager；**修复现有缺陷**：REPL 退出即丢 bg 任务（BgManager 是进程内的，repl.rs:47） |
| Desktop | Phase 4 提供「连接模式：本进程 / 共享 daemon」设置，默认本进程（chat.rs:369 现状不动）；daemon 模式下走 shared-ui 协议类型 + daemon IPC | Desktop 是独立 workspace，不能引 crates/cli；IPC 客户端放 `packages/shared-ui`（TS）+ `crates/core`（Rust，供 Tauri command 复用） |

会话语义约束（跨端共享后必须成立）：

1. 同一 session 全系统同一 agent 实例（SessionManager 池语义，session_manager.rs:130-160），串行 turn 语义由 TURNS + agent Mutex 共同保证；
2. 一端 abort turn（webui.rs:257）对其他端**可见**：cancel 事件走 daemon 广播（每客户端一个 SSE 频道，复用 serve.rs:1482 转发范式）；
3. 持久层不变：两端通过同一 session_id 读到的历史一致（session_store 为唯一事实源）。

### D4 automations：独立调度器 + 复用执行层（对应任务 ③）

**决策：调度与执行分离。**

- **调度器**（daemon 内新模块 `core::automation`）：`tokio::select!` 循环 + `sleep_until(next_fire)`，cron 表达式解析用 `cron` crate（新依赖进根 `[workspace.dependencies]`，成员 `workspace = true`，遵守项目约定）；每 tick 经 `CancellationToken` 可取消（遵守异步可取消红线）。
- **不把 cron 塞进 task_dispatcher**：task_dispatcher 的模型是「进程外协调」（watcher 看文件、fork 子进程、claim_task 防双跑，task_dispatcher.rs:1-6、202），没有时间维度，且 dispatcher 是 lazy 单例（:254-259）、生命周期与 REPL 绑定。daemon 有自己的调度循环，二者并存：automations 的**登记/可见性**复用 registry.db 的表结构范式（WAL、原子写事件、`INSERT OR REPLACE` upsert，task_registry.rs:72-73、97）。
- **执行**：automation 触发 = 在 daemon 进程内构造一次标准 turn（经 SessionManager `get_or_create(automation 专属 session)`，session_manager.rs:130），走与 chat 完全相同的 permission gate / Guardian / 脱敏路径；重活仍可经 registry.db fork `task-run` 子进程（复用 claim_task 防双跑，task_registry.rs:133-138），由 automation run 记录关联 task_id。
- **权限模型**（对标 OpenHands #17105 的 view/manage 分离，popular-cli-agents.md §五）：automation 定义/启停是 `manage`，查看 run 历史 `view`。daemon 模式下 automation 运行中的 ask 类权限**不弹交互**：策略为「automation 绑定 mode preset，缺省 restricted；遇到 ask 即拒并记入 run log」，杜绝无人值守挂起。

### D5 持久化与错过的触发（对应任务 ③）

- **存储**：新库 `~/.dtcloud-code/automations.db`（独立于 sessions 库，避免把调度元数据混进会话历史库；打开范式复用 WAL + busy_timeout，task_registry.rs:72-73）。两张表：
  - `automations(id, name, cron, prompt, session_policy, mode_preset, enabled, created_at, last_fired_at, next_run_at, missed_policy)`；
  - `automation_runs(id, automation_id, fired_at, started_at, finished_at, status, session_id, task_id, error)`——run 记录落库先于执行（crash 后可见「已触发未完成」）。
- **迁移可重复执行**：`CREATE TABLE IF NOT EXISTS` + 版本号，遵守「schema 迁移必须可重复执行、失败可诊断」约定；为空库→v1、v1→v2 各留回归测试。
- **错过的触发**：每条 automation 持久化 `next_run_at`。daemon 启动/恢复时扫描 `next_run_at <= now` 的项，按 `missed_policy` 处理：
  - `run_once`（**默认**）：合并为一次执行，run log 记 `missed: n`；
  - `skip`：直接推进 `next_run_at` 到未来，记 skipped；
  - `catchup`：逐次补跑（上限 5 次/条，防风暴；仅显式配置）。
  - 依据：daemon 停机是常态（用户主动 stop、重启机器），补齐全部历史时刻既危险也无必要——对标实现（DSH/OpenHands）均为「到点才触发」语义，无补跑承诺（popular-cli-agents.md §二、§五）。

### D6 红线逐条落成设计约束（对应任务 ④；计划文档 §5.1）

计划文档 §5.1 红线原文：常驻服务必须 **opt-in、显式生命周期、更新不中断 turn**（Codex 0.157 默认自启 daemon、374MB 常驻、每小时自更新强杀进行中 turn，引发 issue #48195）。逐条映射：

| # | 红线 | 设计约束（可验收） |
|---|---|---|
| 1 | 默认 opt-in | 无任何默认自启：安装器不注册、`serve`/`webui`/`chat` 不隐式拉起 daemon；`[daemon] autostart` 默认缺省=关，开启需用户显式写配置并打印一条提醒日志。Desktop「连接 daemon」默认不勾选 |
| 2 | 显式生命周期（stop 干净退出） | `daemon stop`：① scheduler CancellationToken 取消，不再触发 ② `/daemon/*` 进入 draining，拒绝新 turn ③ 等待进行中 turn 与 bg 任务完成，超时 `--timeout`（默认 120s）后**失败退出并列出 busy session**，不杀 turn；`--force` 才 abort（对应 webui.rs:257 的 abort 语义）④ 释放 socket/pid，写一条 shutdown 摘要到 daemon log。**不允许**出现「stop 成功但 turn 半截」的状态 |
| 3 | 自动更新绝不中断 turn | `daemon update` / 定时检查（**默认关**）流程：下载 → 暂存 → 写 `update_pending` 标记 → 等待 quiesce（0 busy turn、0 running bg/automation）→ 原子换二进制 → 重启接管 socket → 若 quiesce 等待超时则**推迟**，绝不停机强换。进行中 turn 的存活优先级高于更新。这与 Codex 0.154 的「托管更新 + 优雅关闭」同构（codex-opencode.md §1.1/§1.2），且明确不做其 0.157 的强杀路径 |
| 4 | 资源占用透明 | `/api/admin/stats`（serve.rs:512）扩展 `daemon` 块：RSS 内存（Windows `GetProcessMemoryInfo` / Unix 读 `/proc/self/status`，**不加新依赖**）、uptime、活跃 turn 数、bg 会话数、automation 数、最近 10 次 run 摘要；`daemon status --json` 与 WebUI 设置页同源展示。对标 Codex Command Center 的任务置顶面板（codex-opencode.md §1.1 0.162） |

补一条本仓特有的红线：**daemon 常驻使 webui.rs:216-218 的「进程退出即清 token」失效**，session token 必须补 TTL/过期（默认 24h 滑动），作为 §4.5 交付项，否则常驻进程上堆积的浏览器 token 成为长期攻击面。

### D7 跨平台差异（对应任务 ⑤）

| 维度 | Windows | Unix（Linux/macOS） |
|---|---|---|
| IPC | named pipe（`tokio::net::windows::named_pipe`）；~~默认 DACL 仅当前用户~~（**更正（2026-11-27）**：默认 DACL 实测并不仅限当前用户，见 §4「IPC 访问边界加固」）→ 现为**显式 DACL `D:P(A;;GA;;;<用户 SID>)` + 连接时对端主令牌 SID 校验** | UDS；目录 700 + socket 600；可选 `SO_PEERCRED` 留作后续硬化 |
| 单实例 | pipe 创建权即锁 | socket bind 即锁 + 陈旧 socket 清理（§D1） |
| 事件适配先例 | 项目已有 notify/ReadDirectoryChangesW 的 rename 事件适配经验（task_dispatcher.rs:57-64、80），daemon 无文件 watcher 需求，此坑不重现 | inotify |
| 自启（opt-in） | HKCU Run 键（**非服务**，不引 SYSTEM、不需要管理员权限）；登记的是 `"<exe>" daemon start --detach --cwd <工作区>` | macOS LaunchAgent（`~/Library/LaunchAgents/`，前台运行、由 launchd 托管）/ Linux XDG autostart（systemd user unit 未做）；三者均由 `dtcode daemon autostart enable\|disable\|status` 管理（原文的 `enable-autostart` 是规划名）。自启项总是显式带 `--cwd`——daemon 是单工作区的，而启动器的工作目录不可控（!209 立项时查明，见 [platform_gaps_g1_daemon_autostart.md](platform_gaps_g1_daemon_autostart.md)） |
| 停机信号 | pipe 上的 `/daemon/stop`（Ctrl+C 处理器同步触发 drain） | 同左 + SIGTERM handler（SIGKILL 无解，文档声明 stop --force 与 kill -9 的等价性） |
| 内存采样 | GetProcessMemoryInfo | /proc/self/status |

### D8 与现有 /bg、serve 的兼容与迁移路径（对应任务 ⑥）

原则：**所有现有入口的默认行为不变**；daemon 是叠加项。

| 阶段 | 改动 | 兼容性 |
|---|---|---|
| M0 | serve Router 构建抽函数（纯重构，行为等价） | 无变化；serve 既有测试全部应绿 |
| M1 | daemon start/stop/status + 单实例 + 内嵌 Router + stats 扩展 + graceful shutdown | `serve`/`webui` 照旧；daemon 与 serve 并存时**拒绝双跑同配置**（D1 单实例只管 daemon 自身；serve 是前台进程不受影响） |
| M2 | automations（调度器 + automations.db + `/daemon/automation/*` API + TUI `/automation` 命令 + WebUI 面板） | 纯新增；不触发不占用 |
| M3 | TUI/REPL `--daemon` attach + `/bg` 上移 daemon（BgManager 移入 daemon，REPL 侧改为客户端） | 不带 `--daemon` 时维持进程内 BgManager（repl.rs:47 现状）；`/bg` 两种模式下命令面不变 |
| M4 | Desktop 连接模式设置项 + shared-ui 协议类型收敛 | 默认本进程（chat.rs:369 现状）；协议类型先在 shared-ui 对齐 SSE/session 契约，Tauri command 侧加 transport 分支 |

顺带修复（属本 RFC 范围的既有缺陷，非顺手改）：serve.rs:458-459 无 graceful shutdown——M1 引入 `with_graceful_shutdown`，serve 同步受益；`/bg` 后台任务随 REPL 退出而孤儿化——M3 归 daemon 后消除。

---

## 3. 详细设计要点

### 3.1 进程与模块布局

```
crates/cli/src/commands/daemon.rs      # start/stop/status/restart 编排 + 单实例
crates/cli/src/commands/serve.rs       # build_router 抽取（M0）
crates/core/src/automation.rs          # 调度器、cron、missed 策略
crates/core/src/automation_store.rs    # automations.db（WAL、可重复迁移）
crates/core/src/daemon_state.rs        # 跨 crate 复用的运行态容器（SessionManager/BgManager/stats）
packages/shared-ui/src/daemon-protocol # TS 侧 IPC/SSE 类型（Desktop/WebUI 共用）
```

- daemon 主循环：`tokio::select! { IPC serve, scheduler, shutdown_rx }`；所有等待点可取消（CancellationToken 贯穿 scheduler / turn / bg / stop drain）。
- turn 执行沿用 chat_stream_handler 的「unbounded → 有界 1024 转发」结构（serve.rs:1468、1482），IPC 客户端各自一个频道，agent 只 emit 一次（改为每 session 一个广播 hub，事件扇出到各订阅端——多端同时观察同一 turn 的前提）。
- 事件广播是 M1 的关键新增：现版 `swap_chunk_sender` 是单发送端（serve.rs:1418-1420「立即释放上一条流的发送端」语义），多端共享后必须改为 `tokio::sync::broadcast`（容量沿用 1024 + 慢客户端截断策略不变）。

### 3.2 `/daemon/*` API（IPC 与 TCP 同一路由）

```
GET  /daemon/whoami          # pid/version/boot_id（start 冲突探测用）
GET  /daemon/status          # stats + automations 摘要（D6-4）
POST /daemon/stop            # draining 流程（D6-2）
GET  /daemon/automation      # 列表；POST 新建；PATCH 启停/改期；DELETE 删除
GET  /daemon/automation/:id/runs
```

全部走 serve 现有 auth 中间件（webui.rs 的 session/bootstrap 范式）；CLI 子命令即这些端点的薄客户端。

### 3.3 automations 数据流

```
用户定义 → automations.db(upsert) → scheduler 重载
到点 → run 记录(status=running, 先落库) → SessionManager 构造 automation session turn
     → permission: automation 绑定 preset，ask ⇒ 自动拒绝并记录（D4）
     → 完成/失败回写 automation_runs（终态 finished_at，范式同 task_registry.rs:107-109）
崩溃恢复 → 启动扫描 status=running 的孤儿 run 标记 interrupted + missed_policy 处理 next_run_at（D5）
```

---

## 4. 测试计划（对应任务 ⑦）

| 层 | 用例 | 断言要点 | 落点 |
|---|---|---|---|
| 单元 | 单实例互斥（Windows pipe / Unix socket 两实现各一） | 第二个 start 探测后退出且不破坏第一个；陈旧 socket 清理后可 start | daemon.rs（cfg(windows)/cfg(unix) 分别跑） |
| 单元 | cron 解析与 next_fire | DST 切换日（固定时区注入）、月末/周日语义、非法表达式报错 | automation.rs |
| 单元 | missed 三策略 + 孤儿 run 恢复 | 停机跨过 3 个触发点：run_once 合并记 `missed:3`；skip 推进；catchup 上限 5 | automation.rs / automation_store.rs |
| 单元 | automations.db 迁移幂等 | 连续两次 init 无错无重复列；损坏库启动可诊断 | automation_store.rs（范式同 task_registry.rs 的 tempdir 用例） |
| 集成 | 多端共享会话 | 两个 IPC 客户端 + daemon TCP WebUI 各建会话：`/api/sessions` 同池可见；同 session 并发 post 第二 turn 触发 first-turn abort（webui.rs:240 语义跨端成立）；事件广播两端同收 | daemon.rs 集成测试（MockProvider） |
| 集成 | stop 不杀 turn | MockProvider 慢 turn 进行中发 stop：stop 阻塞至 turn 完成、历史完整落 session_store；`--force` 才中断；超时路径返回 busy 列表 | daemon.rs |
| 集成 | 更新 quiesce | busy turn 存在时 update 不换二进制（marker 校验 + 二进制 mtime 不变）；空闲时完成换装 | daemon.rs（更新器注入 staging 路径，测试不碰真实安装目录） |
| e2e（Playwright，e2e/） | WebUI 连 daemon | 启 daemon --http，两个 browser context 各自会话互不串；automation 面板创建→触发→run log 可见 | e2e/ 新 spec——**已落地（2026-11-26，工单③）**：`e2e/automation-attach.spec.ts` + `scripts/e2e-daemon.mjs`（隔离 HOME + echo provider，见下） |
| 平台矩阵（手工，发布前） | Windows pipe ACL（另一用户连接被拒）；macOS LaunchAgent opt-in 开关；Linux systemd user unit | 对照 D7 表逐项勾选 | 手工清单记入 PR 描述 |

门禁：每期完成跑 `npm run quality:quick`；M1/M2 完成属跨端协议改动，跑 `npm run quality:full`（项目约定）；Rust 侧 `cargo test --workspace` + `cargo clippy --workspace --all-targets --all-features -- -D warnings`。

### e2e 落地实施记录（工单③，2026-11-26）

- **形态**：真 daemon 进程全链路（不 mock 任何 /api/*）——`scripts/e2e-daemon.mjs` 作为 Playwright webServer 包装器：建隔离 HOME（os.tmpdir/dt-e2e-daemon-home，RUSTUP_HOME/CARGO_HOME 显式钉回真实位置——裸改 HOME 会让 rustup 重拉工具链）写 echo provider 配置，spawn `dtcode daemon start --http 127.0.0.1:4192`，从 stdout 提取一次性 bootstrap token，**Node 侧直接 fetch 交换**（webui_root 返回 303 + Set-Cookie）产出现成 Playwright storageState——spec 各 worker/测试零竞态复用。
- **echo provider**：新增 `crates/provider-echo`（kind="echo"，固定回显最后一条用户输入前 200 字符，无外部调用）。与进程内 MockProvider 的区别：echo 是生产二进制注册的 kind（MockProvider 是 cfg(test/feature)），配置显式写 `kind="echo"` 才选中；供 e2e / 本地联调，正常配置不经过。注册点 provider_setup（幂等，与 openai/claude 同构）。
- **spec 两个用例**：① 两个 browser context attach 同一 daemon——A 发消息等 echo 回复、B（storageState 复用）会话面板搜索可见同池、B 新建会话发 beta、`/api/sessions` 断言同池 ≥2；② automation 面板——清残留→侧栏「更多功能」→「定时任务」→ 新建（cron `*/3 * * * * *` 秒级 6 字段）→ API 轮询 runs 到 status=done → UI 执行历史可见 → 停用+删除。
- **踩坑**：① daemon 的「新建」在侧栏 complementary 里，main 区同名按钮是对话的新会话；② `/daemon/automation` TCP 面有 require_session（D7 鉴权已落地），无 cookie 401；③ daemon 重启后旧 storageState cookie 全失效（session 在进程内存），必须与 token 一起清。
- **门禁**：全套 playwright 23 passed（旧 21 + 新 2，35s）；workspace lib 测试失败项=环境基线（bash 28 + config device 2）零新增；clippy 根+tauri、fmt、ratchet 83、npm test/lint/build 全绿。
- **安全补齐（同轮顺带）**：e2e 落地过程中证实 `/daemon/whoami|status|stop` 在 TCP 面无鉴权（automation 路由有，daemon_routes 没有）——stop 是有副作用的危险路由（同机任意进程可 DoS daemon）。修复：`daemon_routes(tcp_face)` 拆层，TCP 面 stop 叠 `require_session`（与 automation 同范式），IPC 面不变（OS DACL 保护）；whoami/status 是只读低危保持公开（无凭据就绪探测依赖；会话数据本体在 /api/* 下仍受 cookie 保护）。daemon.rs +2 单测（TCP 面 401/cookie 放行、IPC 面直通），e2e 补 stop 401 回归断言。
- **IPC 访问边界加固（平台矩阵缺口 G3，2026-11-27）**：本 RFC D7 与缺口复查
  原文都写「默认 DACL 仅当前用户」——**实测不成立**。`CreateNamedPipeW` 收到
  NULL 安全属性时的默认安全描述符（Win10 19045 实测，与官方文档一致）：
  `D:(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;<创建者>)(A;;FR;;;WD)(A;;FR;;;AN)`
  ——SYSTEM/Administrators/创建者完全控制，**Everyone 与 Anonymous 只读**。
  只读客户端发不了请求、读不到响应（每条连接独占一个实例），但能连上并
  **占住实例**（上限 255），同机其他用户足以把 IPC 饿死；提权进程则可无
  凭据直连 IPC 面。修复（`core::daemon_ipc_security::PipeSecurity`，零新
  依赖、零 lock 变更）两层独立边界，语义对齐 Unix 的 0700/0600：
  ① 每个 pipe 实例（含 accept 补位实例）带受保护 DACL `D:P(A;;GA;;;<用户 SID>)`；
  ② accept 后经 `GetNamedPipeClientProcessId` 比对客户端**进程主令牌**用户
  SID（DACL 查的是连接线程的有效令牌，持 SeImpersonatePrivilege 的进程可
  模拟用户后通过①，②独立兜住）。两层均 fail-closed：访问边界建不起来则
  `daemon start` 拒绝监听（明确报错，不回落默认 DACL）；单条连接验不出
  对端身份即丢弃，listener 继续服务后续客户端。单测 6 个（Windows，CI 仅
  ubuntu 故**只在本机验证**）：DACL 精确等于预期（首实例 + 补位实例）、同
  用户放行、异 SID 拒绝（文案带 PID 与两侧 SID）、查不到对端即 Err、SID
  往返、`Listener` 拒绝后存活。遗留观察（未处理）：pipe 名是机器级全局
  （`\\.\pipe\dtcloud-code-daemon`），多用户机器上第二个用户无法启动自己
  的 daemon（加固前亦然，非回归）；如需支持应改为按用户区分的 pipe 名。

### 工单①（Desktop 完整切换）盘点与切片 1（2026-11-26）

- **盘点**：desktop 共 85 个 Tauri command（26 文件）。只有依赖进程内 agent 运行时的命令需要 daemon 分支：`tasks.rs`（task_create/subagent_run 进程内 `Agent::new`）与 `chat.rs`（M4 已切）。其余为本地资源类（fs/git/ssh/terminal）或静态/文件类（agents 的 md 读写、rules/skills/memory/mcp）——本质本地，不属切换范围。daemon 侧 `/daemon/bg`（GET/POST/cancel/DELETE）能力完整覆盖 tasks，**无需新端点**。
- **切片 1（tasks）**：三命令双 transport——shared 模式 task_create → `POST /daemon/bg`（任务进 daemon 会话池，与 chat/automation 同池，stop 排空可感知）；list_tasks 合并内存表 + `GET /daemon/bg`；delete_task 对 `bg-{n}` 走 `DELETE /daemon/bg/{n}`。bg 契约无 title 字段：create 以 `{title}\n{prompt}` 首行前缀承载、list 侧首行还原——daemon 的 agent 收到含标题的 prompt（对任务理解反而更完整）。daemon 未运行时返回 `[daemon_off]` 前缀（与 chat.rs 约定一致，绝不隐式拉起）。TasksPanel 补「有 running 任务才轮询（5s）」——shared 无 task-event 推送的兜底，in_process 下也无害。
- **剩余切片**：subagent_run（需 daemon 侧支持指定 agent——bg spawn 现仅收 prompt）；solo.rs（3 命令，待逐个判定是否运行时常驻）。
- **切片 2 实施方案（subagent，待实施）**：
  - *缺口*：`SessionManager::create_new()`（session_manager.rs:176）无定制参数；
    `Agent::with_sandbox` 是 builder（消费 self），池里的 `Arc<Mutex<Agent>>`
    需要后置 setter——因此 desktop 的 subagent preset（按 agent 类型的
    system_prompt + 只读沙箱 `Sandbox::from_config(cwd, &[], &[], &[])`，
    agents.rs）无法经 `/daemon/bg` 传达；直接切 = 子代理获得全量写权限，
    **不可接受**。
  - *方案*：
    - **S2a（daemon 能力）**：`Agent` 加 `set_sandbox`（与 `set_system_prompt`
      同型 setter）；`BgHub::spawn` 增 options `{ system_prompt: Option<String>,
      read_only: bool, workspace_root: Option<String>, max_steps: Option<u32> }`
      （read_only 时 daemon 侧构只读 Sandbox）；bg_api 透传。单测覆盖 options 生效。
    - **S2b（desktop 接线）**：agents.rs 的 `subagent_run` shared 分支 →
      `POST /daemon/bg` 携 options；in_process 不变。agent 类型→system_prompt
      映射表**留在 desktop**（daemon 不做 preset 知识）。
    - **S2c（UI 兜底）**：shared 模式无 `subagent-event` 推送（daemon bg 只有列表
      查询）——SubagentPanel 需照 TasksPanel 的「running 才轮询」范式补兑底，
      否则子代理面板在 shared 下不实时。
  - *风险*：① **沙箱根错位**——desktop 与 daemon 的 cwd 可能不同（daemon 长驻），
    只读沙箱必须以显式传入的 workspace_root 为根，不得用 daemon 进程 cwd；
    ② max_steps/context 等 AgentConfig 字段同样需透传，否则用会话池默认值；
    ③ agent preset 的 system_prompt 表若上移 daemon 会扩散知识面（本方案不迁移）。
  - *工作量*：daemon 侧 ~80 行 + desktop ~40 行 + UI 轮询 ~15 行 + 测试/文档，0.5–1 天。
  - *实施状态（2026-11-26）*：**S2a 已落地**——Agent::set_max_steps（set_sandbox
    既有于 config.rs，直接复用）+ BgHub::spawn(prompt, BgSpawnOptions{system_prompt,
    read_only_root, max_steps}) + /daemon/bg handler 透传；单测 2 个（core setter、
    handler 携 options 入池）。严格零行为变更：缺省 Default 等价旧路径。
    **S2b 已落地（2026-11-26）**：`subagent_run` shared 分支——preset 映射提为
    `subagent_system_prompt`（表留 desktop），经 `/daemon/bg` 传 system_prompt +
    只读沙箱根（显式 current_dir）+ max_steps=5；in_process 路径不变。**S2c 经核实
    不需要**：`subagentRun`/`onSubagentEvent` 在 tauri.ts 只有导出、全前端无调用方，
    不存在「shared 模式下 UI 失去实时性」的面；未来若做进度面板，按 TasksPanel
    的「running 才轮询 /daemon/bg」范式即可。至此工单① 切片 2（subagent）完成。
  - *切片 3（solo）判定：**不切 daemon**（2026-11-26）*。solo 是两阶段交互式命令
    （`solo_start` 规划：只读沙箱 + max_steps=10 + `plan` 事件流；`solo_confirm`
    人工确认后执行；`solo_cancel` 取消）——与 daemon bg 的一次性后台任务模型
    本质不匹配：① bg 无确认通道（automation 用 restricted posture 自动拒绝，
    不是「等人点头」）；② 规划阶段的 `plan` 文本流是 desktop UI 的核心交互，
    bg 只有列表轮询无法承载；③ 强行切需新增 daemon 端点族（plan/confirm/
    execute + 事件流）与桌面确认握手协议，复杂度过高而收益低——solo 的会话是
    一次性任务，不需要跨端可见的共享会话池。**结论：solo 保持 in_process，
    不作为共享模式的切换目标**（与 fs/git/terminal 等本地资源类同类处置）。
    工单① 主线至此完成（tasks ✅ / subagent ✅ / solo 判定非目标）。
- 单测：tasks.rs 纯函数 4 个（bg 行→TaskInfo、状态词表一致、缺 id 跳过、bg-id 解析）；门禁：src-tauri check/clippy/fmt、npm lint/test(216)/build、ratchet 83。

---

## 5. 分期与工时（对应任务 ⑧；合计 40h，对齐计划文档 Batch 7.2）

| 期 | 内容 | 工时(h) |
|---|---|---|
| M0 | serve Router/AppState 抽取为可复用构建（含 serve 补 graceful shutdown 的空实现位） | 4 |
| M1 | daemon start/stop/status + 单实例（pipe/UDS）+ 内嵌 Router + 事件广播改造 + /daemon/* + stats 扩展 + stop drain | 10 |
| M2 | automations：automation.rs/store + missed 策略 + API + TUI `/automation` + WebUI 面板 + token TTL | 12 |
| M3 | TUI/REPL attach + BgManager 上移 daemon + `/bg` 双模式 | 8 |
| M4 | Desktop 连接模式 + shared-ui 协议类型收敛 + 平台矩阵手工验证 | 6 |

每期独立可交付、可回退（M1 起 daemon 是纯新增入口，回退=不发布该子命令）。

---

## 6. 风险与证据边界

1. **Codex「OpenCode 2 shared daemon」仅二手来源**（saascity.io，codex-opencode.md §2.4）——本 RFC 的对标依据采用 Codex 一手时间线（0.154/0.162/0.163，codex-opencode.md §1.1），不采信 OpenCode daemon 细节。
2. **TURNS→broadcast 改造是最大风险点**：现版单发送端语义（serve.rs:1418-1420 注释）在多端下必须重写，涉及 SSE/IPC 所有消费者；M1 内先于其他改动完成并单独出回归（serve 旧路径行为等价）。
3. **Desktop attach 工时可能低估**：Desktop 是独立 workspace 且大量 Tauri command 进程内直调（chat.rs:369 一处即 30+ commands 之一），M4 只做传输层骨架与两条打通路径（chat 流、session 列表）；完整切换另立工单。
4. **cron crate 为新增依赖**：按约定进根 `[workspace.dependencies]`；如评审不收依赖，备选是自写受限 cron（5 字段 + 年内 DST 处理），工时 +4h，待评审定夺。
5. 本 RFC 引用的全部行号来自 2026-10-21 的 `feat/batch7-rfc` 分支工作区，实现时若主干已前移需以 grep 复核。
