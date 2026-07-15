# 多进程递归任务链（Cross-Process Task Chain）设计文档

## 1. 概述

DTCloud Code Agent 新增跨进程递归任务链能力：当 Agent 在执行任务时检测到环境依赖缺失，可自动将依赖安装拆解为子任务，fork 独立的 `dtcode task-run` 进程执行，并通过共享文件系统 + SQLite + inotify 实现进程间协调和完成通知，形成可嵌套的调用链，直到所有依赖就绪后原任务恢复执行。

## 2. 设计约束

- **多进程多会话**：每个子任务是一个独立 `dtcode` fork 进程，非进程内 Agent 实例
- **零外部依赖**：仅使用 SQLite、文件系统和 inotify，不引入 Redis 或其他中间件
- **复用 subagent 工具**：扩展现有 `subagent` 工具，新增 `mode` 参数切换为 `cross_process`
- **用户优先错误处理**：子任务失败先通知用户介入，用户放弃后才向上冒泡

## 3. 架构

### 3.1 整体结构

```
~/.dtcode-task-queue/
├── registry.db          # SQLite 任务注册表（多进程 WAL 模式）
├── tasks/               # 任务 JSON 文件（inotify 监听入口）
│   └── <task-id>.json
└── inbox/               # 完成/错误事件文件（inotify 监听入口）
    └── <parent-task-id>/
        └── done-<child-task-id>.json
        └── error-<child-task-id>.json
        └── blocked-<child-task-id>.json
```

### 3.2 进程角色

| 角色 | 说明 |
|------|------|
| **编排者 (Coordinator)** | 普通 dtcode 进程，通过 subagent cross_process 模式 spawn 子任务 |
| **执行者 (Task Runner)** | `dtcode task-run` 子进程，加载任务执行，可递归 spawn 孙子任务 |
| **Task Dispatcher** | 编排者进程内运行的 inotify watcher，监听 tasks/ 目录新文件 → fork task-runner |
| **Task Watcher** | 编排者进程内运行的 inotify watcher，监听 inbox/ 目录完成事件 → 注入编排者 |

### 3.3 调用链示例

```
[session_1 / 编排者] "做一个演示模块"
  │
  ├─ 检测到 DTCloud 不存在
  ├─ subagent mode=cross_process → 写 tasks/install-dtcloud.json
  │   └─ Task Dispatcher 监听 → fork session_2
  ├─ 等待 done 事件...
  │
  ▼
[session_2 / task-runner] 加载任务 install_dtcloud
  │
  ├─ 检测到 PostgreSQL 未安装
  ├─ subagent mode=cross_process → 写 tasks/install-db.json
  │   parent=install-dtcloud
  │   └─ Task Dispatcher 监听 → fork session_3
  ├─ 等待 done 事件...
  │
  ▼
[session_3 / task-runner] 安装 PostgreSQL
  ├─ 成功 → 写 inbox/install-dtcloud/done-install-db.json
  └─ 进程退出
  │
  ▼
[session_2] 收到 done 事件
  ├─ 继续安装 DTCloud → 成功
  ├─ 写 inbox/session_1/done-install-dtcloud.json
  └─ 进程退出
  │
  ▼
[session_1] 收到 done 事件
  └─ 继续: 创建演示模块 ✅
```

## 4. SQLite 任务注册表

### 4.1 表结构

```sql
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    type TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    payload TEXT,
    parent_id TEXT,
    session_id TEXT,
    error TEXT,
    created_at TEXT NOT NULL,
    finished_at TEXT
);
```

### 4.2 状态机

```
pending → running → done
                    → error
                    → blocked (等待用户介入)
```

### 4.3 WAL 模式配置

```rust
conn.pragma_update(None, "journal_mode", "WAL")?;
conn.pragma_update(None, "synchronous", "NORMAL")?;
```

## 5. 任务文件格式

### 5.1 tasks/<task-id>.json

```json
{
    "id": "uuid-xxx",
    "type": "install_dtcloud",
    "status": "pending",
    "payload": { "target": "/path/to/dtcloud", "version": "latest" },
    "parent_id": "uuid-yyy",
    "callback_inbox": "~/.dtcode-task-queue/inbox/uuid-yyy/"
}
```

### 5.2 inbox 事件文件

**完成事件** `done-<child-task-id>.json`：
```json
{
    "type": "done",
    "task_id": "uuid-xxx",
    "result": { "message": "DTCloud 安装成功" }
}
```

**错误事件** `error-<child-task-id>.json`：
```json
{
    "type": "error",
    "task_id": "uuid-xxx",
    "error": { "message": "网络超时", "detail": "..." }
}
```

**阻塞事件** `blocked-<child-task-id>.json`：
```json
{
    "type": "blocked",
    "task_id": "uuid-xxx",
    "blocked_at": "2026-07-13T10:00:00Z",
    "reason": "需要用户介入处理安装权限",
    "status_url": "~/.dtcode-task-queue/inbox/uuid-yyy/blocked-uuid-xxx.json"
}
```

## 6. 错误处理策略

### 6.1 失败处理流程

1. 子任务执行失败 → 写 `inbox/parent/blocked-<child>.json`（**不是直接 error**）
2. 编排者收到 blocked 事件 → 通知用户：
   - 显示失败信息和上下文
   - 提供用户介入选项（重试、手动修复、跳过、终止链）
3. 用户操作后：
   - **重试**：编排者删除 blocked 文件，重新 fork 子任务
   - **手动修复**：用户自行修复后手动触发完成
   - **跳过**：编排者将该子任务标记为 skipped，继续执行链
   - **终止链**：编排者向上通知父任务（若存在），整条链终止
4. 用户超时未响应（默认 10min）→ 自动升级为 error，向上冒泡

### 6.2 错误冒泡

- blocked 超时 → error 事件写入 inbox → 父进程收到 error → 通知用户
- 若父进程也是 task-runner（非根编排者），则向上一级 inbox 写 error
- 根编排者收到 error → 通知用户，整条链终止

### 6.3 状态文件变更通知

父进程只关心 inbox 目录下新文件创建事件，不需要关心文件内容变更。每次事件文件都是全新的，避免重复触发。

## 7. 超时与熔断

| 任务级别 | TTL | 行为 |
|----------|-----|------|
| 子任务 | 30min（可配置） | 超时写 error 事件，通知父进程 |
| 阻塞等待 | 10min（可配置） | 超时从 blocked 升级为 error |
| 进程崩溃 | — | SQLite 中 running 状态的任务自动回滚为 pending，下次派发前恢复 |

## 8. dtcode 核心改动

### 8.1 subagent 工具扩展

**文件**：`crates/core/src/agent/mod.rs`

新增 `mode` 参数：
- `"inline"`（默认）：当前进程内 spawn 子 Agent
- `"cross_process"`：写入 tasks/，fork task-runner 进程

```rust
// execute_subagent 新增分支
if mode == "cross_process" {
    return self.execute_cross_process_subagent(&args).await;
}
```

### 8.2 Task Registry

**新文件**：`crates/core/src/task_registry.rs`

- SQLite 操作封装：`create_task()`, `update_status()`, `get_task()`, `list_tasks()`
- 初始化：`init_registry()` 创建表和 WAL 配置

### 8.3 Task Dispatcher

**新文件**：`crates/core/src/task_dispatcher.rs`

- inotify 监听 `tasks/` 目录新文件
- 收到新文件 → 读取 JSON → fork `dtcode task-run --task-id <uuid>`
- 单任务派发前检查 registry 状态，跳过已 running/done 的任务

### 8.4 Task Watcher

**同 `task_dispatcher.rs`**

- inotify 监听 `inbox/<own-task-id>/` 目录
- 收到 done 文件 → 注入编排者 session，标记等待完成
- 收到 error/blocked 文件 → 注入编排者 session，触发错误处理流程

### 8.5 CLI task-run 子命令

**新文件**：`crates/cli/src/commands/task_run.rs`

```bash
dtcode task-run --task-id <uuid>
```

- 加载 tasks/<uuid>.json
- 根据 type 执行对应操作
- 支持 subagent cross_process 模式（递归 spawn）
- 完成后写 inbox 事件文件
- 进程退出

### 8.6 Agent Config 扩展

**文件**：`crates/core/src/agent/types.rs`

新增字段：
```rust
pub task_runner_mode: bool,      // task-run 模式
pub parent_task_id: String,     // 父任务 ID（task-run 模式使用）
```

## 9. 接口设计

### 9.1 subagent 工具调用

```json
{
    "tool": "subagent",
    "args": {
        "task": "安装 DTCloud",
        "mode": "cross_process",
        "bg": false,
        "role": "general"
    }
}
```

### 9.2 CLI task-run

```bash
dtcode task-run --task-id uuid-xxx
```

## 10. 并发安全

- SQLite 使用 WAL 模式，支持并发读和串行写
- tasks/ 目录新文件写入与 inotify 事件之间有顺序保证（inotify 在文件创建后触发）
- 单个任务同一时间只有一个进程执行：Dispatcher 通过 registry 状态检查避免重复 fork
- inbox 事件文件写入使用原子操作（先写临时文件再 rename）

## 11. 依赖

- Rust crates：`inotify`（或 `fs-notify`），`rusqlite`（已存在）
- 系统：Linux inotify（macOS 需 fallback 到 polling）
