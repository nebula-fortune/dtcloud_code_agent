# M0 RFC D-01：后台子代理与任务队列

状态：**已拍板**（2026-12-20，M0 评审；对应 2026-12 第三轮计划 §0.2 OD-1 / OD-2，按推荐采纳）。
实现工作包：15.1（后台执行接线）、15.2a（任务队列加固）、15.2b（task-run v2 协议）、15.3（状态聚合/API）、15.4（三端 UI）。
关联：`crates/core/src/bg_session.rs`（进程内通道）、`task_registry.rs` / `task_dispatcher.rs` / `task-run`（跨进程通道，现状 `Commands::TaskRun { task_id }` 只回放结果）。

## 1. 拍板结论

### OD-1 进程模型：按入口分策略

| 入口 | 后台子代理通道 | 理由 |
|---|---|---|
| CLI（TUI/REPL）/ daemon / serve / ACP | **进程内** `tokio::spawn`（`BgManager::spawn`） | `Agent::run` 是 Send（bg_session.rs:86 已在跑）；同进程共享 Registry/Sandbox/审批通道，事件与结果零序列化损耗 |
| 跨进程（可选强隔离） | **`task-run` v2**：需要「宿主退出后任务继续存活」或强隔离时显式选用 | 复用既有 task_registry / task_dispatcher，不新增第三条通道 |
| Desktop / WebUI | 走 **daemon / 进程内**，**禁止 `current_exe()` 假设**拉起 task-run——桌面壳里 `current_exe` 指向 Tauri 壳不是 dtcode CLI | Desktop 并发会话已有多 manager 重复 spawn 问题，后台代理一并收敛到同一通道 |

退出存活需求（如长任务跨 CLI 退出）→ 用 `task-run` v2；默认进程内。**不新增**通道形态。

### OD-2 Ask 权限：转发宿主 + fail-closed

- 有审批通道（TUI 前台、serve/WebUI、Desktop 窗口、ACP `session/request_permission`）→ 转发宿主审批；宿主离线/超时按既有 fail-closed 语义。
- 无通道（daemon 无人值守、CLI 后台、task-run v2）→ 该工具调用**立即失败并记录**（`permission_denied: background no approver`），任务继续走可完成的部分；**绝不**挂起等待、**绝不**自动允许。
- 审批状态持久化：`pending_approval` 记入任务事件流（task-run v2 事件），宿主重连后可查看「哪一步被拒了」，但不提供「事后补批」——补批只能重跑任务。

## 2. 进程内 vs 跨进程的边界（矩阵）

| 维度 | 进程内（默认） | task-run v2（显式选用） |
|---|---|---|
| 退出存活 | 否 | 是 |
| 强隔离（崩溃/内存） | 否 | 是 |
| 事件 | StreamEvent 内存直投 | 文件事件流（`get_tasks_dir()`，`write_event_atomic`） |
| 结果 | 内存 + session | payload/result 文件（见 §3） |
| 取消 | CancellationToken 直达 | 取消文件 + 进程树信号 |
| 审批 | 转发宿主 | fail-closed（v2 内无审批通道） |

## 3. task-run v2 协议（替换现状「只回放结果」）

- **payload**：`task-run start --payload <json|file>`——role / model override / workdir / 初始 prompt / 预算（steps/tokens）/ policy（mode、trust 快照）。payload 以**启动时刻**的信任状态快照固定，运行中工作区信任变化不追加权限。
- **事件**：沿用事件流目录，新增类型：`started` / `tool_call` / `tool_result` / `permission_denied` / `usage` / `completed` / `failed` / `cancelled`。每事件带单调 `seq` + **nonce**（随机 id，消费者用来去重/检测重放竞态）。
- **取消**：`task-run cancel <id>`：写取消标记 + 对进程树发信号（Windows Job Object / Unix 进程组），被取消的任务产生 `cancelled` 事件而非 `failed`。
- **结果**：`result.json`（最终回复、退出原因、usage：steps/tokens/provider 成本归因字段对齐 usage.jsonl v2）。
- **安全模型**：任务目录 0700、文件 0600；全部写入走 `write_event_atomic`（temp+rename）；路径只接受 dispatcher 派发的 id（无 `..` 分量，打开前 canonicalize 校验在任务目录内）；HOME 解析统一走 `util::home_dir`（MSYS `/home/...` 不认，见既有回归）。

## 4. 并发 / 扇出 / 深度 / 预算

- 单会话后台并发默认 **4**（`AgentConfig` 新键 `bg_concurrency`，0 = 禁用后台）；全局（daemon）上限 16。
- 扇出深度：后台子代理内部再 spawn 后台子代理默认**禁止**（深度 1）；显式 `--allow-nested` 时上限 2。
- 预算：每任务 steps / tokens 上限必填默认值（复用 goal 预算的命令行接口形态）；超限产生 `failed(budget_exceeded)`。

## 5. 三端可见

- CLI/TUI：`/tasks` 列表 + 任务树（复用 task_registry 现状）。
- serve/WebUI：状态聚合 API（15.3）暴露进程内 + task-run 两通道的统一视图。
- Desktop：扩展现有 `TasksPanel`（不重建），后台任务卡片复用 pending banner 交互。

## 6. 测试计划

- 无人值守 fail-closed：后台任务触发 ask 级工具 → 工具失败、任务不挂起、事件含 `permission_denied`。
- task-run v2：payload 启停、事件 nonce 去重、取消（进程树回收无孤儿）、退出存活、usage 归因。
- 并发/深度上限；任务目录权限（0700/0600）；路径逃逸拒绝。
- Desktop：`current_exe` 假设的回归测试（壳内拉起必须走 daemon/进程内）。
