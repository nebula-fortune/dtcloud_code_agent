# feishu 多 session 接线设计（P3）

> 对应技术债 `docs/REMAINING_TECH_DEBT.md` 第 1-b 项 P3。依赖 P1（`SessionManager`，已落地）。
> 本 spec 覆盖 **feishu 运行时按 chat_id 路由**；P4（chat REPL）后续独立 spec。

## 1. 背景与目标

feishu webhook 当前用一个全局 `Arc<Mutex<Agent>>`（`FeishuAppState.agent`）服务所有飞书
会话。`message_handler` 锁住它跨整轮 `run().await` + 回复 → 不同群/DM 的消息互相串行。

P1 已交付 `SessionManager`（每 session 一把锁）。P3 把 feishu 切到它：**按 `chat_id` 路由
到独立 agent → 跨会话并发，同会话串行**。群里多人共享同一 agent 上下文（典型群机器人模型）。

**目标**
- `chat_id` 作为 session 键；不同 chat_id 真并发 turn。
- `FeishuAgentFactory` 复刻 feishu 现有 agent 装配（含 webhooks）。
- 保留现有「内联 run + `response_url` 回复」行为，不改回复模型。

**非目标**
- webhook 内联超时/重试问题（现存，需切 tenant_token + messages API，另立项）。
- cancel / mode / 前端（飞书无对应）。
- 改 `Agent`/`Agent::run` 或 P1 `SessionManager` API。

## 2. session 寻址

- session_id = 飞书事件 `event.message.chat_id`（群聊或 DM 各一会话）。
- `chat_id` 缺失（畸形/解析失败）→ 回退 `"feishu-default"`（防无限建 session）。
- pool cap 64。

## 3. 架构

### 3.1 FeishuAppState

```rust
#[derive(Clone)]
pub struct FeishuAppState {
    pub manager: Arc<dtcloud_code_core::session_manager::SessionManager>, // 替换 Arc<Mutex<Agent>>
    #[allow(dead_code)]
    pub creds: FeishuCreds,
    pub client: reqwest::Client,
}
```

### 3.2 FeishuEvent 增加 chat_id

`FeishuEvent::parse` 从 `event.message.chat_id` 提取 `chat_id: String`；缺失回退
`"feishu-default"`。

### 3.3 FeishuAgentFactory（impl `AgentFactory`，放 feishu.rs）

捕获 `provider`/`registry`/`config`/`system_prompt`/`yolo`。`build(chat_id)` 复刻今天
`feishu()` 的装配：`Agent::new` + `with_permission_gate_arc` + `with_sandbox` +
`with_network_sandbox` + `with_subagent_capability` **+ `with_webhooks`**（feishu 独有）。
设 `config.session_id = chat_id`。`feishu()` 启动改为构 factory →
`SessionManager::with_max_sessions(factory, 64)` → AppState。

### 3.4 message_handler

```
sid = event.chat_id
agent = state.manager.get_or_create(&sid).await?
mut g = agent.lock().await
g.run(message).await → 读末条 assistant → reply_via_response_url(...)
```
不同 chat_id → 不同 `Arc<Mutex<Agent>>` → 跨会话并发；同 chat_id → 该会话锁串行。
回复（response_url）逻辑不变。

## 4. 错误处理

- `get_or_create` 失败（factory.build，实际不可失败）→ 回复错误文本、记日志。
- chat_id 缺失 → `"feishu-default"`（不报错）。
- 空消息 → 现有早退（不变）。
- `run` 的 Cancelled/MaxSteps/Err → 现有友好回复文本（不变）。

## 5. 测试

- `FeishuEvent::parse` 提取 `chat_id`：含 chat_id 的样例 payload → 正确提取；缺失 →
  `"feishu-default"`。（纯函数单测）
- factory 装配与按 chat_id 路由为集成/人工验证（与 P1/P2 同）。

## 6. 迁移与兼容

- `FeishuAppState.agent → manager`：仅 feishu.rs 自用，改动收敛于单文件。
- 线协议不变（飞书 webhook 入参不变，只是内部路由按 chat_id）。
- 无前端、无外部客户端。

## 7. P3 完成定义

`cargo check --workspace` + `cargo test -p dtcloud-code-cli` 全绿；新增 parse 单测通过；
手验：两个不同飞书群并发消息互不阻塞、同群串行。
