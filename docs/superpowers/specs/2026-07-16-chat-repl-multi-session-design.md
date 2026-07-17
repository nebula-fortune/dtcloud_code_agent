# chat REPL 多 session 接线设计（P4）

> 对应技术债 `docs/REMAINING_TECH_DEBT.md` 第 1-b 项 P4。依赖 P1（`SessionManager`，已落地）。
> 这是 P1-P4 的最后一个运行时接线。

## 1. 背景与目标

chat REPL 启动建一个全局 `Arc<Mutex<Agent>>`（`chat/mod.rs:116`），主循环、`/bg`、
auto-distill、所有 `/mode`/`/model`/… setter 共享它。锁横跨整轮 `run().await`，导致：

- **`/bg` 后台任务与前台 REPL 共享同一把锁 → 一个慢 `/bg` 冻结整个 REPL**（真痛点）。
- `/bg` 跑在主会话 session 上 → **污染主会话**（后台任务的交互混入主对话）。

P1 已交付 `SessionManager`。P4 把 REPL 切到它，**核心收益 = `/bg` 解耦**：后台任务跑独立
fresh session → 不阻塞前台、不污染主会话。`/clear`/`/resume` 也走 manager（一致）。

**目标**
- REPL 持 `Arc<SessionManager>` + 一个「当前前台 session_id」。
- `/bg`（含 auto-distill）跑在 fresh session（独立 agent）→ 与前台并发、不污染主会话。
- `/clear` 建新 session；`/resume <id>` 切到该 id（get_or_create 复活历史）。
- 主循环与所有 setter 作用在前台 agent（`get_or_create(current_sid)`）。

**非目标**
- `/new`/`/resume` 的「同时并发交互多会话」（REPL 单用户，一次只跟一个会话交互；P4 只让
  `/bg` 真并发，前台仍是单当前会话切换模型）。
- 改 `Agent`/`Agent::run`/`SessionManager` API；`/compact`（已三阶段）。

## 2. 架构

### 2.1 REPL 状态

替换全局 `agent: Arc<Mutex<Agent>>` 为：

```rust
struct ReplState {
    manager: Arc<SessionManager>,
    /// 当前前台会话 id（/clear、/resume 会改它）。
    current_sid: Arc<tokio::sync::Mutex<String>>,
}
impl ReplState {
    /// 取前台 agent（按 current_sid 路由；首次访问时 manager 建+复活）。
    async fn fg_agent(&self) -> dtcloud_code_core::error::Result<Arc<Mutex<Agent>>> {
        let sid = self.current_sid.lock().await.clone();
        self.manager.get_or_create(&sid).await
    }
}
```
所有 `agent.lock().await.X` 改为 `state.fg_agent().await?.lock().await.X`。

### 2.2 ChatAgentFactory（impl `AgentFactory`，放 chat 模块）

捕获 `provider`/`registry`/`config`/`system_prompt`（含 vision notice + DTCloud context）/
`yolo`/`max_steps` 等。`build(session_id)` 复刻今天 `chat()` 的装配：`Agent::new` +
`build_permission_gate`（与 serve/feishu 同签名；REPL 的交互审批语义由 gate 对象自身保留）+
`with_sandbox` + `with_network_sandbox` + `with_subagent_capability` **+ `with_git_workflow`**
（chat 独有）。设 `config.session_id`。

**复活等价性**：manager 的 `get_or_create` → `load_session_from(id)`；今天 chat 用
`restore_session()`。二者实现一致（`load_session` → clear → push system → push 非 system 消息），
故复活行为不变。

### 2.3 chat() 启动

构 factory → `SessionManager::new(factory)`（REPL 单用户，**不设上限**——`max_sessions=None`，
与 P1 chat-REPL 决策一致）。初始 `current_sid` = resume id 或 `new_session_id()`。

## 3. 行为映射

| 现有 | P4 后 |
|---|---|
| 主 run 循环 `agent.lock().run(input)` | `state.fg_agent().await?.lock().run(input)` |
| `/clear` | `let (id,_)=manager.create_new().await?; *current_sid.lock()=id;` 清前台视图 |
| `/resume <id>` | `*current_sid.lock()=id;`（fg_agent 首次访问时复活历史） |
| `/bg <prompt>` | `let (_id,agent)=manager.create_new().await?; bg_manager.spawn(prompt, agent, bg_tx)` ← **fresh session，解耦** |
| auto-distill `/bg` | 同上（fresh session） |
| `/mode`/`/model`/`/effort`/`/add-dir`/`/plan`/`/skill` | `state.fg_agent()` 上操作（前台 agent） |
| `/compact` | 不变（已三阶段，对 fg_agent） |
| Ctrl-C | 见 §3.1 |

`BgManager::spawn` 签名不变（仍收 `Arc<Mutex<Agent>>`）——只是传进去的是 fresh session 的 agent。

### 3.1 Ctrl-C 跨 session 切换

今天 `ctrlc::set_handler` 在启动时捕获**单一** agent 的 cancel token；`/clear` 换前台 agent 后，
该 token 即失效（Ctrl-C 打不断新 turn）。P4 用一个**共享可变 token 槽**解决：

```rust
current_cancel: Arc<std::sync::Mutex<tokio_util::sync::CancellationToken>>,
```

- 主循环每轮 run 前：把 `fg_agent().cancel_token()` 写进槽（或写入新 token；见下）。
- ctrlc handler：cancel 槽内 token + REPL 本地 `cancel`。
- `/clear`/`/resume`：下一轮主循环自然刷新槽为新 fg_agent 的 token。

实现细节（每轮写槽 vs 维护独立子 token）留计划阶段；关键不变量：**Ctrl-C 能打断当前前台 turn，
即使刚切换过 session**。

## 4. 错误处理

- `fg_agent()`/`get_or_create` 失败（factory.build，实际不可失败）→ 打印错误、跳过该轮。
- `/clear`/`/bg` 的 `create_new` 失败 → 打印错误。
- 其余沿用现有 REPL 错误打印。

## 5. 测试

- `ChatAgentFactory::build` 按 id 产出独立 agent（设了 session_id + git_workflow）——单测。
- `/bg` 解耦、前台/后台并发为人工验证（REPL 交互，难单测）。
- 现有 chat 相关测试（若有）不回归。

## 6. 迁移与兼容

- REPL 内部重构：`agent` → `ReplState { manager, current_sid }`。涉及 `chat/mod.rs` 主循环 +
  所有 setter、`handlers.rs` 所有 slash 命令的签名（从 `agent: &Arc<Mutex<Agent>>` 改为
  `state: &ReplState`）。**这是 P1-P4 中改动面最广的一个**（交互式、多调用点），需仔细。
- `/bg` 改 fresh session 是**语义变更**：后台任务不再看到主会话历史（它们带新 prompt，且能用
  工具读 git/文件回顾工作，fresh 更合理）——这是解耦的代价。
- `restore_session` 由 manager 的 `load_session_from` 接管（等价）。

## 7. P4 完成定义

`cargo check --workspace` + `cargo test -p dtcloud-code-cli` 全绿；手验：`/bg <长任务>` 不冻结
前台 REPL（可继续输入/运行）；`/bg` 结果不混入主会话；`/clear`/`/resume` 正常切换；Ctrl-C 仍能
打断当前 turn。
