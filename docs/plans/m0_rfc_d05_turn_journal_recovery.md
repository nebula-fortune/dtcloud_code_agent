# M0 RFC D-05：turn journal / 恢复 / 会话作用域

状态：**已拍板**（2026-12-20，M0 评审；对应 OD-4，按推荐采纳）。
实现工作包：17.1（write-ahead journal）、17.2（/rewind //resume 兼容）、17.3（workspace/project 归属迁移、FTS、脱敏/provenance）、17.4（跨端实时）。
关联：`crates/core/src/session_store/schema.rs`（`sessions` 表 :304，现状无 workspace 字段）、`checkpoint.rs`（文件/git 快照，`create/list/restore` 按 cwd，无 session/turn 元数据）、`compaction.rs`（50ms 消息 batcher）。

## 1. 拍板结论：OD-4 回退语义

**确认后原地截断 + 文件回退**，不做 fork：

- `/rewind` 列出可回退的 turn 检查点（带时间/摘要/改动文件统计）→ 用户选定 → **显式确认** → 会话历史原地截断到该 turn 之前 + 工作区文件回退到该 turn 的 checkpoint。
- **脏工作区拒绝规则**：待回退区间内有过文件改动、且当前工作区在那些路径上有**未提交改动**（与回退目标冲突）→ 默认拒绝并提示先 commit/stash，`--force` 才继续（改动会丢）。
- 与既有命令共存：`/resume <id>` 保留（跨会话恢复）；`/undo`（单步文件撤销）与 `/checkpoint`（手动快照）不变——`/rewind` 是会话级、带文件回退的粗粒度操作，语义不重叠但底层共用 checkpoint 存储。
- 不引入新的隐式模式：rewind 是显式命令 + 显式确认，没有「回退模式」状态。

否决 fork 式的理由：会话数量膨胀、跨端恢复（17.4）语义复杂化、历史引用（@turn）指向分裂。

## 2. write-ahead turn journal（17.1）

- **表**：`turns(session_id, turn_id, seq, started_at, ended_at, status)` 与 `turn_events(turn_id, seq, kind, payload, created_at)`；`turn_id` 全局唯一（uuid），`seq` 会话内单调。
- **write-ahead 规则**：副作用工具（write/edit/bash 等写类）执行**前**先落 `intent` 事件（含工具名、参数摘要、目标路径），执行后落 `result`——崩溃后恢复器可以精确知道「哪些副作用可能已发生」，checkpoint 与 journal 对齐后才能安全回退。
- **unknown 语义**：intent 落了、result 没落（崩溃窗口）→ 该 turn 标记 `unknown`，恢复时**不自动重放也不自动回滚**，`/rewind` 对 unknown turn 默认拒绝（提示人工检查），并在 UI 标黄。
- **事务**：turn 状态变更与事件追加同事务；SQLite 全部经 `spawn_blocking`，不阻塞异步路径。

## 3. 会话作用域（workspace / project 元数据）

- `sessions` 表加 `workspace`（canonical cwd）与 `project`（git remote 首选，无 git 则空）列：**可重复执行的迁移**（`ALTER TABLE ... IF NOT` 形态按 schema.rs 现行模式）+ **backfill**（启动时对存量会话按其 cwd 快照补写，读不到的留空）。
- 17.3 的 FTS 触发器覆盖：消息表写入触发 FTS 索引更新（含 backfill 全量重建），索引含 workspace 过滤列——`@引用` 与搜索按当前 workspace 先过滤。
- 脱敏/provenance：journal 落盘前过 `redact_secrets`；事件带来源（user/assistant/tool）。

## 4. checkpoint 元数据

`CheckpointEntry`（现为 cwd 键控的文件快照）增加 `session_id` / `turn_id` / `seq` 字段：`/rewind` 需要把「会话截断点」和「文件快照」一一对齐，没有这组元数据就无法安全联动。存量 checkpoint（无 turn 元数据）**不参与** `/rewind`，只在 `/checkpoint` 旧语义里继续可用——迁移不做伪造关联。

## 5. 跨端实时（17.4，简述）

同一 journal 驱动三端：TUI 直接内存、serve/WebUI 轮询 journal 增量、Desktop 回放从 journal 读（现状 Desktop 回放仅 in_process）。`/rewind` 后各端以 journal 截断事件对齐。

## 6. 测试计划

- 崩溃恢复矩阵：intent 后崩溃 / result 后崩溃 / 截断中崩溃；unknown turn 的拒绝行为。
- 脏工作区拒绝规则（冲突 / 无冲突 / --force）。
- 迁移可重复执行 + backfill 幂等；FTS 触发器与全量重建。
- `/rewind` × `/undo` × `/checkpoint` × `/resume <id>` 组合行为对拍。
- 脱敏：journal 不含密钥明文（回归扫描）。
