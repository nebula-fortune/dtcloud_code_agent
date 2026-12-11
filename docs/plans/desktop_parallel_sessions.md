# 桌面端多会话并行（PR3）规划

> 状态：**规划**，未开始实施。
> 前置：PR #259（对话优先三栏布局）、PR #260（会话线程切换）已合入 master `8090fd63`。

## 1. 为什么现在做

布局（#259）与会话切换（#260）已落地，但**同一时刻只能有一个 turn 在跑**：

- `chat_send` 用 `AppState.session_id` 这个单一 id
- 只有一个 `chat_cancel_token`，取消会串台
- 事件走单一通道，载荷不含会话 id，前端无法分辨「这条 delta 属于哪个会话」
- 没有运行态注册表 —— #260 因此**明确不做**「运行中/待审批」徽标（见 `SessionMenu.tsx` 注释）

并行 = 让用户同时开两个会话跑两件事，互不干扰。缺的上面的四件事都要补。

## 2. 目标与不做

**做**
1. 多个会话可同时运行 turn，各自独立取消
2. 事件按会话路由，前端按会话分流渲染
3. 每会话独立 git worktree，避免两个 agent 改同一份文件
4. 会话列表显示真实运行态：运行中 / 等待审批 / 完成 / 失败

**不做（本轮明确排除）**
- 跨项目并行（先限定同一项目内多会话）
- 自动合并多个会话的产出（由人决定）
- 分布式/守护进程级并行（shared daemon 模式仍在桌面端拒绝，见 `session_threads.rs`）

## 3. 分三阶段，每阶段可独立合入

### 3a. 运行态注册表 + 事件按会话路由（基础层，无 UX 变化）

**落点**
- 新增 `desktop/src-tauri/src/commands/runtime_registry.rs`：
  ```rust
  struct SessionRuntime {
      cancel: CancellationToken,
      status: SessionStatus,   // Idle | Running | AwaitingApproval | Done | Failed
      started_at: Option<Instant>,
  }
  Registry: Mutex<HashMap<String, SessionRuntime>>
  ```
- `chat_send` 从注册表取**该会话**的 cancel token（不再用 `state.chat_cancel_token`）
- 事件载荷加 `session_id` 字段（`stream_event_payload` 与 `attach_event_payload` 两处）
- 新增命令 `session_runtime_list()` → `[{id, status, started_at}]`

**协议影响（AGENTS.md 要求三端同查）**
- Rust：`crates/core/src/agent/types.rs` 不需要改（`StreamEvent` 是内容，不是信封）
- Rust 桌面：`stream_event_payload` 信封加字段
- Desktop 前端：`onChatEvent` 适配器按 `session_id` 丢弃非当前会话的事件（本阶段先给「当前会话」用）
- WebUI：SSE 已是按会话的连接，**不需要改**，但要补一条断言确认忽略多余字段

**验收**
- 单会话行为与现在**逐字一致**（回归用现有 231 个测试 + e2e）
- 新增 Rust 测试：注册表并发插入/取出、取消只影响目标会话
- 前端测试：非当前会话事件被丢弃

### 3b. 每会话 agent 实例 + 并发上限

**落点**
- `AppState.session_id` 从「当前会话」降级为「默认会话」（新会话创建时用）
- `chat_send` 增加 `session_id` 参数（前端显式传当前会话）
- 并发上限（建议 2）与排队：超出上限的 turn 进入队列，状态 `Queued`
- 每会话独立的 pending-turn 标记（`session_store` 已按 session id 存，天然隔离）

**风险**
- 内存/账单：并行 agent 各自持有上下文，token 消耗成倍（实测单轮 GUI 已 40 万 tokens，见桌面演示）
- 必须在 UI 上显式提示并发数与消耗

**验收**
- 两个会话同时跑，事件不串台；取消 A 不影响 B
- 超出上限时排队而不是失败
- 新增测试：并发 send → 各自 done；取消隔离

### 3c. worktree 隔离 + UI 落地

**落点**
- 复用 CLI 能力：`crates/cli/src/main.rs` 的 `--worktree` / `--worktree-discard` 逻辑抽到 `crates/core`（现在在 CLI 层）
- 新会话创建时可选「在独立 worktree 中运行」→ 记录 `worktree_path` + `branch` 到注册表与 session 元数据
- 退出时清理策略与 CLI 对齐：默认保留（自动提交不丢），可显式丢弃
- UI：`SessionMenu` 补状态徽标（数据来自 3a 的 `session_runtime_list`）+ worktree 分支名

**风险**
- 孤儿 worktree：进程崩溃后 worktree 残留，需要可列举可清理的入口
- 磁盘占用：每个 worktree 是完整工作区副本

**验收**
- 两个会话各在独立 worktree 改同一文件，互不覆盖
- 进程异常退出后能在 UI 里看到并清理孤儿 worktree
- 桌面冒烟脚本覆盖「新建会话 + 并行两个 turn」

## 4. 建议的落地顺序与规模

| 阶段 | 预估规模 | 可独立合入 |
|---|---|---|
| 3a 注册表 + 事件路由 | 中（后端为主，协议小改） | ✅ |
| 3b 每会话 agent + 并发上限 | 大（并发正确性 + 队列） | ✅ |
| 3c worktree + UI 徽标 | 中（复用 CLI 逻辑 + UI） | ✅ |

**先做 3a**：它不改任何用户可见行为，却把「并行」的地基（会话级取消与事件路由）打通；3b/3c 都建立在它上面。

## 5. 已有可复用资产

- `session_store` 已按 session id 存消息与 pending 标记 → 天然支持多会话
- `load_session_with_seq` 提供 `seq`（将来做分支边界）
- CLI 侧 worktree 逻辑已存在，只是没抽到 core
- 桌面冒烟脚本（`scripts/desktop-smoke.mjs`）已能驱动真实窗口，可作为 3b/3c 的验收工具
