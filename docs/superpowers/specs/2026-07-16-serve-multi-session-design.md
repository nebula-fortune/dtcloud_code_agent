# serve 多 session 接线设计（P2）

> 对应技术债 `docs/REMAINING_TECH_DEBT.md` 第 1-b 项 P2。依赖 P1
> （`core::session_manager::SessionManager`，已落地）。本 spec 覆盖 **serve 运行时
> 接线 + 最小前端**；P3（feishu）、P4（chat REPL）各自后续独立 spec。

## 1. 背景与目标

serve 当前在启动时建**一个**全局 `Arc<Mutex<Agent>>` 放进 `AppState`，所有 HTTP
请求共享。锁横跨整轮 `run().await`（含流式 LLM + 工具），导致：多标签页/多客户端
请求互相串行；`/api/chat/history`、`/api/mode` 在 turn 进行时也被阻塞；cancel 是全局
单 turn（`webui::CURRENT_TURN`）。

P1 已交付 `SessionManager`（`HashMap<SessionId, Arc<Mutex<Agent>>>`，每 session 一把锁）。
P2 把 serve 切到它：**不同 session 的 turn 真并发，同 session 内仍串行**；cancel 与 mode
都按 session 隔离。

**目标**
- serve 后端按 `session_id` 路由到独立 agent（跨会话并发）。
- 替换全局 `CURRENT_TURN` 为每 session turn 注册表（独立 cancel）。
- 最小前端：SPA 线程化 `session_id`（localStorage 持久化 + 「新建会话」按钮），不做
  会话列表/切换/恢复 UI。
- `X-Session-Id` 请求头作为 session 寻址协议。

**非目标**
- 会话列表/切换/恢复 UI（后续）。
- P3/P4 运行时接线。
- 改 `Agent`/`Agent::run`、改 P1 的 `SessionManager` API。

## 2. 寻址协议

- **传输**：所有会话级端点要求 `X-Session-Id` 请求头（缺失 → `400`）。
- **生命周期**：`POST /api/session/new` → `{ "session_id" }`（`SessionManager::create_new`）。
- SPA 把当前 `session_id` 存 localStorage；加载时若有则复用（服务端 `get_or_create`
  从 session_store 复活历史，跨重启不丢），否则 `/api/session/new` 建。「新建会话」
  清 localStorage + 建新。
- 契约显式：session_id 必填，无隐式创建、无泄漏；pool 上限（32）兜底。

## 3. 架构

### 3.1 AppState

```rust
#[derive(Clone)]
pub struct AppState {
    pub manager: Arc<dtcloud_code_core::session_manager::SessionManager>, // 替换 Arc<Mutex<Agent>>
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
}
```

### 3.2 ServeAgentFactory（实现 P1 `AgentFactory`，放 `serve.rs`）

捕获 `provider`/`registry`/`config`/`system_prompt`（含 vision notice）/`yolo`。
`build(session_id)` 复刻今天 `serve()` 的装配：`Agent::new(provider, registry, agent_config{session_id,…})`
+ `with_permission_gate_arc` + `with_sandbox` + `with_network_sandbox` + `with_subagent_capability`。
`serve()` 启动改为构 factory → `SessionManager::with_max_sessions(factory, 32)` → AppState。

### 3.3 每 session turn 注册表（替换 `webui::CURRENT_TURN`）

```rust
// webui.rs
static TURNS: Mutex<HashMap<String, tokio::task::JoinHandle<()>>> = Mutex::new(HashMap::new());
fn set_turn(session_id: &str, handle)   // abort 该 session 上一轮（不影响别的 session）
fn clear_turn(session_id: &str)
fn abort_turn(session_id: &str)         // /api/chat/cancel 只打该 session
```

不同 session 的 SSE run task 各锁各的 agent → 真并发；同 session 新 turn abort 旧 turn
（保持今天语义）。流式天然隔离：每个 agent 自带 `chunk_tx`，session X 的 SSE 只换 X 的。

## 4. API 变更

| 端点 | 变更 |
|---|---|
| `POST /api/session/new` | **新增**，无头，`{session_id}` |
| `POST /api/chat/stream` | 要 `X-Session-Id`；`get_or_create` → 锁该 agent → 换 chunk_tx → run → 注册 turn |
| `POST /api/chat` | 要 `X-Session-Id`；非流式，回 `{reply, session_id, usage}` |
| `POST /api/chat/cancel` | 要 `X-Session-Id`；只 abort 该 session（幂等） |
| `GET /api/chat/history` | 要 `X-Session-Id`；读该 session agent 消息 |
| `POST /api/mode` | 要 `X-Session-Id`；设**该 session** agent 的 gate/sandbox（mode 变 per-session） |
| `/api/health` `/api/tools` `/api/modes` `GET /api/mode` | 不变（无会话语义；`GET /api/mode` 仍返回固定 "build"——装饰性，SPA 在本地 JS 跟踪 currentMode。准确的 per-session mode 名回读留后续） |

缺 `X-Session-Id`（会话级端点）→ `400 {"error":"missing X-Session-Id"}`。
`get_or_create` 失败 → `500`。`cancel` 不存在的 turn → `200 {status:ok}`。

## 5. 前端（最小）

- `webui/src/lib/api.ts`：每个请求带 `X-Session-Id`（从 localStorage 取）；新增
  `newSession()` → `POST /api/session/new`。`fetchHistory`/`streamChat`/`cancelChat`
  接收/读取 session_id。
- `webui/src/App.tsx`：session_id 状态 + localStorage 持久化；加载时复用或新建；
  「新建会话」按钮（清 localStorage + 建新 + 清消息视图）。
- 内联 `INDEX_HTML`（fallback）：同样改 localStorage + 头，保持可用。

## 6. 错误处理

- 缺头 → 400；factory.build 失败 → 500；cancel 幂等 200；SSE run 内部错误记 stderr。
- `get_or_create` 内部复活失败已降级（P1），不向 serve 上抛。

## 7. 测试

- `stream_event_to_sse` 纯函数测试（已有，不动）。
- 新增后端单测（`crates/cli`）：`X-Session-Id` 头提取 helper（缺/在）；per-session
  turn 注册表（两 session handle 共存；同 session 替换 abort 旧 task —— 用真
  `tokio::spawn(sleep)` 验 `is_finished()`）；`ServeAgentFactory::build` 按 id 产出独立 agent。
- SPA：`npm run build` 通过；现有 vitest 不回归。
- 端到端多 session 真并发需人工验证（两标签页独立会话/并发 turn/独立 cancel）。

## 8. 迁移与向后兼容

- 线协议变更（`X-Session-Id` 必填）。两个客户端（SPA、内联 HTML）P2 内一并更新。本地工具无外部客户端。
- `serve()` 启动装配重构（factory 代替单 agent）。
- desktop（Tauri）走自己的 Rust commands，不经 `/api/chat*` HTTP → 不受影响（实现时核对）。

## 9. P2 完成定义

`cargo check --workspace` + `cargo test -p dtcloud-code-cli` 全绿；SPA `npm run build` 通过；
手验：两标签页各自独立会话、并发 turn、独立 cancel。
