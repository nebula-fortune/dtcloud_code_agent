# SessionManager 设计：每 session 一把锁，跨会话真并发

> 对应技术债 `docs/REMAINING_TECH_DEBT.md` 第 1-b 项（serve / `/bg` run-lock 解耦）。
> 本 spec 覆盖**子项目 P1（core 共享池）**；P2/P3/P4（serve / feishu / chat 接线）
> 各自后续独立 spec。

## 1. 背景与问题

`Agent` 以 `Arc<tokio::sync::Mutex<Agent>>` 在每个运行时（chat REPL、serve、feishu）
**全局共享一把锁**，且锁横跨整个 `agent.run().await`（一轮 turn 含多轮流式 LLM +
每次工具调用 + git commit + 嵌套子代理，feishu 甚至跨回发 POST）。

经核实的关键事实（见探索结论）：

- `run(&mut self)` **确实需要** `&mut self`：`Session` 用 `Arc::make_mut` COW（无内部
  锁），5 个 token 计数器、`loop_guard`、`runaway_detector`、一批 per-turn 状态全是
  普通可变字段。
- **每进程只有一个共享 session**（一个对话历史）。两轮 turn 往同一历史同时写 inherently
  racy——**同一 session 内 turn 本就不能真并发**。
- `Agent::persist_message` 已按 `config.session_id` 自动写 `session_store`，`load_session_from`
  可复活历史。
- `coordinator.rs` 已证明：单所有者时 `run(&mut self)` 无需 Mutex。

**核心矛盾**：全局一把锁把「不同 session 的请求」也串行化了——这才是真正的损害。
解法不是让 run 不持锁（不可能），而是**让不同 session 用不同的锁**。

## 2. 目标与非目标

**目标**

- 不同 session 的 turn **真并发**（各锁各的）。
- 同一 session 内 turn 仍**正确串行**（共享历史）。
- `run(&mut self)` **不改**——规避文档担心的「重构 agent 状态模型」。
- P1 纯新增、可独立合入，生产行为零变化（运行时接线留给 P2–P4）。

**非目标**

- 同一 session 内的「读不阻塞 turn」（residual；日后可用 RwLock 快照再优化）。
- 改 `run()` 内部状态模型、Actor 化（过度设计，session 内并发对一个对话无意义）。
- P2–P4 的运行时接线细节（各自独立 spec）。

## 3. 寻址与范围

- **寻址模型**：显式 `session_id` 路由。请求携带 id；pool 不认识则自动建。feishu 用
  飞书 `chat_id`/`open_id` 作 id；serve web UI 跟踪并回传 id；chat 用当前 session。
- **部署范围**：三个运行时都支持（P2 serve、P3 feishu、P4 chat）。本 spec 仅 P1。

## 4. 架构与公共 API

新增 `crates/core/src/session_manager.rs`，导出 `SessionManager` 与 `AgentFactory`。

核心思路：把「全局一把 `Arc<Mutex<Agent>>`」换成
`HashMap<SessionId, Arc<Mutex<Agent>>>`——每 session 一把锁。调用形态与今天一致，
只是锁粒度变细。

```rust
/// 每个运行时提供：按 session_id 构造一个配好 gate/webhook/git_workflow 的 agent
/// （共享的 provider/registry/tools 用 Arc clone 进来）。仅设 config.session_id = id，
/// 不负责复活历史（复活由 SessionManager 统一做）。
pub trait AgentFactory: Send + Sync {
    fn build(&self, session_id: &str) -> Result<Agent>;
}

pub struct SessionManager {
    factory: Arc<dyn AgentFactory>,
    agents: tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<Agent>>>>,
    last_access: tokio::sync::Mutex<HashMap<String, std::time::Instant>>,
    max_sessions: Option<usize>, // None=不限（chat REPL）；serve/feishu 设上限
}

impl SessionManager {
    pub fn new(factory: Arc<dyn AgentFactory>) -> Self;
    pub fn with_max_sessions(factory: Arc<dyn AgentFactory>, max: usize) -> Self;

    /// 取 session_id 对应的 agent；首次访问时 factory.build + 从 session_store
    /// 复活历史，再包 Arc<Mutex> 入池。返回的 Arc 让调用方像今天一样 .lock().run()。
    pub async fn get_or_create(&self, session_id: &str) -> Result<Arc<Mutex<Agent>>>;

    /// 新会话：session_store::new_session_id() 生成随机 id，建 agent，返回 (id, agent)。
    pub async fn create_new(&self) -> Result<(String, Arc<Mutex<Agent>>)>;

    /// 当前池内的 session id 列表（仅活 agent，不含已 evict 的历史）。
    pub async fn ids(&self) -> Vec<String>;

    /// 驱逐一个空闲 session（有 turn 在跑则跳过，返回 false）。
    pub async fn evict(&self, session_id: &str) -> bool;

    /// 显式删除：既 evict 出池，又 session_store::delete_session 出 store。
    pub async fn delete(&self, session_id: &str) -> bool;
}
```

**不变量**

- `run(&mut self)` 一行不改；运行时调用形态不变
  （`mgr.get_or_create(id).await?.lock().await.run(...)`）。
- 跨 session 真并发（不同 Mutex）；同 session 内 turn 串行（语义正确）。
- 持久化零改动（`persist_message` 已按 session_id 写）。

## 5. 数据流与并发

**`get_or_create` 的竞态——「双重检查」防历史分叉**：

1. 锁 map → 查 id → 命中？返回 Arc，释放 map 锁（热路径，µs 级）。
2. 未命中 → 释放 map 锁 → `factory.build(id)` + 从 store 复活历史（spawn_blocking，慢）。
3. 再锁 map → 再查（期间可能已被别人插入）→ 命中则丢弃自建的、返回已有的；
   仍无则插入自建的，返回。

**绝不持 map 锁跨慢速 build**；建会话稀有，串行化无所谓；turn 热路径只触 µs 级查表。

**双重锁顺序（关键）**：`get_or_create` 内部短暂锁 map 后**返回 Arc 并释放 map 锁**；
调用方拿到 Arc 后才 `.lock()` agent 跑 turn。**绝不持 map 锁 await run()**——否则退化回
全局串行。

**同 session 锁**：与今天一致，`Arc<Mutex<Agent>>` 每把锁只护一个 session。

**stream / cancel 天然隔离**：每个 agent 已自带 `cancel: CancellationToken` 和
`chunk_tx`。serve 的 SSE 给某 session 换 chunk_tx、cancel 打该 session 的 token——互不
干扰。P1 不改这套机制；「全局单 turn」语义改由运行时按 session 管理（P2）。

**eviction 用 Arc 语义安全驱逐**：

```
evict(id): 锁 map → 取 Arc → try_lock(agent)
           能锁上 ⇒ 空闲，从 map 移除（drop Arc），返回 true
           锁不上 ⇒ 有 turn 在跑，跳过，返回 false
```

即使移除时有 turn 持有 Arc 克隆，该 turn 在自己的 Arc 上跑完才释放——绝不会 drop 活
agent。evict 后新请求会重建 agent（从 store 重新复活历史）。

## 6. 生命周期：持久化、上限、驱逐

**创建即复活**：`get_or_create(id)` 建 agent 后，若 `session_store::load_session(id)`
非空，灌入历史（保留 system prompt、滤旧 System）；空则全新。

**持久化零改动**：全新 session 在首轮 turn 追加首条消息时自动落盘，无需显式 save。

**两层真相源（关键区分）**：

- `session_store`（SQLite）= 持久化真相源（落盘，跨重启）。
- `SessionManager` 池 = 内存活 agent 缓存。
- **evict ≠ delete**：`evict` 只移内存，store 历史保留；`delete` 既 evict 又 delete_session。

**上限 + 空闲 LRU**：

- chat REPL：`max_sessions = None`；serve/feishu 设上限（如 32）防 OOM。
- 每会话记 `last_access: Instant`，命中时刷新。
- 插入前 `ensure_capacity()`：超上限则扫**可 try_lock（空闲）**会话里最老的 evict；
  全忙则跳过（宁可临时超限，不打断活 turn）。
- 驱逐稀有且 O(n)，热路径不受影响。上限只数「池内活 agent」，与 store 历史条数无关。

## 7. 错误处理

延续「子系统故障绝不崩 agent」哲学：

- `factory.build` 失败 → 上抛 `Result`（稀有，配置错误，应让调用方知道）。
- **复活历史失败（store IO/SQL）→ 降级非失败**：warn + 空历史继续，`get_or_create`
  仍返回可用 agent（持久化本就 best-effort）。
- 驱逐 `try_lock` 失败 = 「忙」，非错误，跳过。
- 超上限且全忙 → 允许临时超限，下个空闲点 `ensure_capacity` 回收。

## 8. 测试策略（全部可在 core 单测，无需 LLM）

- 同一 id 两次 `get_or_create` 返回**同一 Arc**（身份）。
- **建会话竞态**：「计数 build」的 factory + 并发 N 个同 id 请求 → 恰好 build 1 次。
- **跨 session 真并发**：两 task 各锁自己 session 的 agent，并行推进（证无全局争用）。
- **同 session 串行**：两 task 锁同一 agent，后者等待。
- **驱逐**：空闲可 evict；持锁（活 turn）不可。
- **复活**：临时 store 预置历史 → `get_or_create` 灌入。
- **上限**：全忙时允许临时超限。
- 并发真实场景仍需人工验证（与 /compact 同），单测覆盖不变量。

## 9. 迁移与向后兼容

- P1 **纯新增** `core::session_manager`；`Agent` 一行不改。
- 三个运行时在 P2/P3/P4 各自**才**从旧 `Arc<Mutex<Agent>>` 切到 manager——**P1 合入时
  生产行为零变化**。
- 故 P1 可独立合入、独立验证；P2–P4 每个翻转一个运行时，各自独立 spec/PR。
- `coordinator.rs`（自持 2 个 plain agent）不受影响。

## 10. P1 完成定义

`SessionManager` / `AgentFactory` 落地 + 第 8 节全部单测通过 + `cargo check --workspace`
+ `cargo test -p dtcloud-code-core` 全绿。运行时接线留给 P2–P4。

## 11. 子项目路线图（P1 之后）

| 子项目 | 内容 | 依赖 |
|---|---|---|
| P2 serve | session_id 协议（HTTP 携带）+ web UI 跟踪 + 每 session turn/cancel 管理 | P1 |
| P3 feishu | chat_id/open_id → session_id 路由 | P1 |
| P4 chat REPL | `/new`/`/resume` 变真并发多 agent | P1 |
