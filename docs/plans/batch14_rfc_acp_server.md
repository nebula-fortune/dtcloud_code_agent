# Batch 14 RFC：ACP 服务端出口——让 dtcode 被 Orca / Zed / JetBrains / Neovim、Emacs 驱动

> 状态：**提案（待拍板）**。来源：自家计划
> [coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md) Batch 8 首条
> 「ACP 适配器——一次接入 Zed/JetBrains/Neovim/Emacs，不自研 fork 先行 | 24h」；
> 触发点是 2026-12-11 的 Orca 接入调研（Orca 只认内置 agent 目录，dtcode 既不在
> 目录里、也没有 ACP 会话面，只能当终端跑）。
>
> 本仓现状锚点经实读核验（2026-12-11，master `6d26e197`）。协议面证据来自
> Orca 1.4.304 安装包内的 ACP 客户端实现（`app.asar` 实检），**不是**官方 spec
> 原文——本机网络受限拉不到 agentclientprotocol.com，S1 必须以官方 spec 复核
> （见 §7 待证项 P1）。

## 1. 问题

dtcode 目前只能被自家的三个前端驱动：TUI（`dtcode chat`）、WebUI（`dtcode serve`）、
Desktop（Tauri 调 core）。任何外部宿主——Orca 这类编排器、Zed/JetBrains/Neovim/Emacs
这类编辑器——都没法把 dtcode 当成一个**智能体**来用：

- Orca 侧实测（2026-12-11）：`orca agent installed` 只列 `opencode` / `minimax-code`
  / `zcode` / `dsh`；内置目录约 35 个 canonical id（claude、codex、dsh、zcode、
  opencode、omp、pi、cline…），chat 面按各自适配器解析，其中一批是 `kind: "acp"`。
- `agentCmdOverrides` 只能覆盖**已知 id**的启动命令；未知命令命中
  `agent_unconfigured`（"Agent command X is configured for multiple launchers.
  Use a canonical agent ID."），不能新增 agent。
- dtcode 侧没有 ACP：`Cargo.toml` 与源码内无 `agent-client-protocol`；现有 JSON-RPC
  只出现在 LSP **客户端**（`crates/lsp/src/protocol.rs`）和 MCP 插件**客户端**
  （`crates/plugin/src/transport/stdio.rs`）。

结果是 dtcode 只能当"别人的工具"（`dtcode mcp serve` 出工具面）或"终端里的一个
TUI"（`orca terminal create --command "dtcode chat"`），拿不到结构化的 send/wait、
流式卡片、权限往返。反过来，接入 ACP 也顺带把"会话协议"这一层标准化了——
以后接任何宿主都只写一遍。

## 2. 上游语义（ACP，按 Orca 内置客户端实检）

ACP = JSON-RPC 2.0，宿主是 client、我们是 agent（**方向与 MCP 相反**：MCP 里我们
是 server 出工具，ACP 里我们是 server 出会话）。Orca 包里出现的方法名：

| 类别 | 方法 | 说明 |
| --- | --- | --- |
| 必需 | `initialize` | 版本协商 + `agentCapabilities`（loadSession / promptCapabilities / mcpCapabilities） |
| 必需 | `session/new` | 建会话，返回 `sessionId`（较新版本还带 `models` / `modes`） |
| 必需 | `session/prompt` | 一次 turn；响应带 `stopReason`（end_turn / max_tokens / refusal / cancelled，取值待 P4 复核） |
| 必需 | `session/update` | **通知**（无 id），agent→client 的流式事件 |
| 必需 | `session/request_permission` | 权限请求，client 回选中的 `optionId` |
| 必需 | `session/cancel` | 取消当前 turn |
| 扩展 | `session/load`、`session/resume`、`session/list`、`session/delete`、`session/close` | 会话持久化面 |
| 扩展 | `session/set_model`、`session/set_mode`、`session/set_config_option` | 运行中改模型/模式 |
| 扩展 | `session/fork`、`session/steering`、`session/prompt_complete`、`session/child_update` | Orca 侧自有扩展（子代理/插话），首期不实现 |

`session/update` 的 `sessionUpdate` 判别值（Orca 实检出现）：
`agent_message_chunk`、`agent_thought_chunk`、`tool_call`、`tool_call_update`、
`plan`、`available_commands_update`、`current_mode_update`、`session_info_update`。

`session/request_permission` 的选项 kind 按 spec 是 `allow_once` / `allow_always` /
`reject_once` / `reject_always` 四种（本地只验到方法名，kind 取值待 P4 复核）；
与本仓 `Approval` 的四个变体结构上四对四，但 `AllowSession` / `AllowAlways`
通常都落到 `allow_always`，或拆成两个 optionId 由宿主展示——映射在 S3 定稿。

## 3. 本仓现状（实读证据）

| 事实 | 位置 |
| --- | --- |
| 流式事件枚举：`TextDelta` / `ReasoningDelta` / `ToolCall` / `ToolResult` / `TurnSummary` / `Done` / `Error` / `Failover` / `Routed` / `Phase`；ts-rs 导出到 shared-ui | `crates/core/src/agent/types.rs:118`（导出说明 `:112-117`） |
| 一次 turn 的入口：`Agent::run(&mut self, input: &str)`；Agent 自带 `cancel_token()` | `crates/core/src/agent/mod.rs:328`、`:64` |
| 权限抽象：`Approver::prompt(tool, subject, read_only) -> Approval`；`Approval = {AllowOnce, AllowSession, AllowAlways, Deny}` | `crates/permission/src/approver.rs:35`、`:18` |
| 已有两种 Approver 实现（TTY / TUI 模态），Gate 对实现无感 | `crates/permission/src/approver.rs:46`、`crates/cli/src/tui/approver.rs:79` |
| **stdio JSON-RPC server 先例**：`dtcode mcp serve`——逐行 JSON-RPC、stdout 只走协议、日志走 stderr、最小装配（只建 registry）、单调用 50s 超时、结果超 12KB 落盘 | `crates/cli/src/commands/mcp_serve.rs:1-50` |
| CLI 子命令表与分发（新增 `Acp` 变体的落点） | `crates/cli/src/main.rs:306`（`Mcp` 变体）、`:822`（dispatch） |
| 会话持久化：`load_session(id)` / `list_sessions()` / `append_message(s)` / `delete_session(id)` | `crates/core/src/session_store/query.rs:58,85`、`persistence.rs:29,145,450` |
| 每会话一个 Agent 的装配先例（serve 侧 `fn build(&self, session_id)`） | `crates/cli/src/commands/serve.rs:41` |
| 消息落库批处理（32 条或 50ms 触发，进程级单写者） | `crates/core/src/agent/batcher.rs:1-19` |

结论：**协议编解码是唯一真正缺的部件**。事件流、权限抽象、取消令牌、会话持久化、
子命令骨架、stdio server 纪律，本仓都已经有不重复的落点。

## 4. 设计决策（含推荐）

- **D1 入口形态：独立 `dtcode acp` 子命令**（推荐），不塞进 `serve`/`daemon`。
  宿主拉起我们是冷启动独立进程，最小装配（照 `mcp serve` 的纪律：不连 provider
  之外的东西、不依赖 daemon、不隐式拉起）。与 `serve` 复用 HTTP/SSE 面反而会把
  两套协议绑死。
- **D2 传输：stdio + 一行一条 JSON-RPC（NDJSON）**，stdout 只走协议、所有日志
  `stderr`。⚠️ 分帧方式待 S1 用官方 spec + 一次真实宿主握手复核（§7 P1）。
- **D3 进程/会话模型：一进程一连接，多 session 串行**。`session/new` 可建多个
  会话，但同一时刻只跑一个 `session/prompt`（ACP 的 prompt 本身是串行语义）；
  并发请求进队列而不是并行执行——dtcode 的 `Agent` 不是为并发 turn 设计的。
  每个 ACP session 对应一个 dtcode session id + 一个 `Agent` 实例（照
  `serve.rs:41` 的 per-session 装配）。
- **D4 事件映射（核心工作量，纯函数化便于测试）**：

  | `StreamEvent` | `session/update` |
  | --- | --- |
  | `TextDelta` | `agent_message_chunk`（文本 content block） |
  | `ReasoningDelta` | `agent_thought_chunk` |
  | `ToolCall{name,id,args}` | `tool_call`（status=pending，附 rawInput） |
  | `ToolResult{name,id,result,success}` | `tool_call_update`（status=completed/failed，附 content） |
  | `TurnSummary` | 并入 prompt 响应的 `_meta`（不单独发通知，宿主不消费） |
  | `Done` | `session/prompt` 响应 `stopReason=end_turn` |
  | `Error` | `stopReason=refusal` + 一条 assistant 文本（不抛 JSON-RPC error，避免宿主当连接层故障） |
  | `Failover` / `Routed` / `Phase` | `session_info_update` 或 `_meta` 提示（可选） |

  文本 chunk 需**按帧合并**（沿用 `batcher.rs` 的阈值思路：≥N 字节或 ≥16ms 发一次），
  否则一个长回答会打爆宿主的渲染队列。
- **D5 权限映射：实现 `AcpApprover: Approver`**。`prompt()` → 发
  `session/request_permission`，四个 kind 与 `Approval` 四对四（`AllowSession` /
  `AllowAlways` 是否合并成 `allow_always` 由 S3 决定，合并则信息有损、拆开则
  宿主多一个按钮）；宿主的 `optionId` 回到 `Approval`。
  **无响应/超时/连接断 → `Deny`（fail-closed）**。
  ACP 模式**不接受 `--yolo`**：宿主是我们的用户界面，绕过权限门等于把 sandbox
  交给第三方进程决定（与"所有文件操作必须经 permission gate"的纪律冲突）。
- **D6 取消：`session/cancel` → `Agent::cancel_token().cancel()`**，turn 收敛后
  回 `stopReason=cancelled`。取消的响应必须**先于**后续 update 发出，避免宿主
  把迟到的 chunk 记到下一轮。
- **D7 能力面按需开**：`loadSession=true`（复用 `load_session`/`list_sessions`，
  宿主可以列/恢复历史会话）；`set_model` 走现有 provider/model 配置；
  `set_mode` 映射到既有 permission preset（只读/编辑两档即可，S4 再定）。
- **D8 明确不做宿主侧 `fs/*`、`terminal/*` 客户端方法**。ACP 允许 agent 反过来
  要求宿主读写文件、跑命令；若采用，文件操作就绕过了 dtcode 的 sandbox 与权限门，
  而权限门正是本仓的安全边界。dtcode 用自己的工具层做这些事。
- **D9 不做 ACP 的 `authenticate` 流程**（首期）：宿主在本地拉起本进程，凭据问题
  交给现有 provider 配置；远端/多用户场景另案。

## 5. 切片（拍板后开工，总计 ≈24h，对齐计划文档口径）

| 片 | 内容 | 工时 | 门禁 |
| --- | --- | --- | --- |
| S1 | 协议骨架：`dtcode acp` 子命令 + NDJSON 分帧 + `initialize`/`session/new`/`session/prompt` 往返 + 能力声明；写一个 ~200 行的**内存 mock host** 做端到端单测 | 8h | quick |
| S2 | 事件流：`StreamEvent → session/update` 纯函数映射 + 文本合并 + `tool_call/tool_call_update` 状态机；映射表逐行单测 | 4h | quick |
| S3 | 权限：`AcpApprover` + `session/request_permission` 往返 + 四选项映射 + 超时/断连 fail-closed 回归 | 4h | quick |
| S4 | 生命周期：`session/cancel`、`stopReason` 收敛、异常退出清理、`loadSession`/`set_model`/`set_mode` | 4h | quick |
| S5 | 真实宿主联调：① Orca（先试 `agentCmdOverrides` 借 dsh 槽位，见 §6）；② Zed 走 ACP Registry；把两边握手/渲染/权限的实际行为写回本 RFC「实现记录」 | 4h | **full**（跨端协议） |

## 6. 接入路径（S5 要试的三条，按可行性排序）

1. **Orca 借槽**：`agentCmdOverrides` 把某个 ACP 型 id（如 `dsh`）的启动命令改成
   `dtcode acp`。Orca 的 ACP 客户端按 `initialize` 返回的能力工作，理论上不需要
   Orca 改代码；代价是 UI 里名字/模型列表仍显示 dsh。**待验**：Orca 是否给 dsh
  附加专属参数、是否校验身份（§7 P3）。
2. **Zed**：ACP Registry 是官方生态入口，只要 `initialize` 合规即可接入，不依赖
   任何一家的白名单。
3. **Orca 内置**：把 dtcode 加进 Orca 的 canonical id 目录——需要 Orca 侧发版，
   作为长期目标，不在本工作包范围。

## 7. 待证项（S1/S5 必须先回答）

| # | 问题 | 影响 | 怎么验 |
| --- | --- | --- | --- |
| P1 | ACP 的 stdio 分帧是 NDJSON 还是 LSP 式 `Content-Length`？ | 决定 S1 的读写循环 | 拉官方 spec（或 ACP SDK 源码）；本环境网络受限，需换机器/代理 |
| P2 | `protocolVersion` 当前取值与向后兼容策略 | `initialize` 协商 | 同上；同时抓一次真实宿主握手报文 |
| P3 | Orca 的 `agentCmdOverrides` 是否允许任意命令；`agent_unconfigured` 的判定条件；`dsh` 是否为 ACP 型适配器 | 决定 S5 路径 1 是否成立 | 在 Orca 里改设置后 `orca agent launch --agent dsh` 看回执 |
| P4 | `session/update` 的 content block 结构（文本/图片/资源链接）、`tool_call` 的 status 枚举、`request_permission` 的 option kind、`stopReason` 取值 | S2/S3 映射细节 | 官方 spec + Orca 渲染行为 |
| P5 | 宿主是否强制要求 `session/request_permission` 而非直接执行 | S3 交互设计 | 真实宿主跑一个写工具 |

## 8. 非目标

- 不做 ACP **客户端**（我们不当宿主去驱动别的 agent）——那是 Orca 的地盘。
- 不做多 session 并发 turn（v1 串行；并发要动 `Agent` 的共享状态与 batcher 写路径）。
- 不做 ACP 的 `fs/*`、`terminal/*` 与 `authenticate`（见 D8/D9）。
- 不做 `session/fork`、`session/steering`、`child_update` 等 Orca 私有扩展。
- 不替换 `dtcode mcp serve`：MCP 出**工具面**，ACP 出**会话面**，两者互补
  （batch11 RFC 的"最小装配 + stdout 只协议 + 日志走 stderr"纪律直接复用）。

## 9. 风险

| 风险 | 说明 | 缓解 |
| --- | --- | --- |
| 协议漂移 | ACP 仍在演进，方法/字段改名会打破兼容 | 固定 `protocolVersion`，能力位按协商开关；映射层与传输层分离 |
| 宿主白名单 | Orca 可能根本不允许非内置 agent | 先用 Zed（开放 registry）+ 自研 mock host 保证协议正确性，Orca 只作为加分项 |
| 权限绕过 | 宿主可能替用户点"允许" | fail-closed 默认拒绝；不提供 `--yolo`；权限事件写审计日志 |
| 流式性能 | 每个 token 一条 JSON-RPC 会打满管道 | 按字节/时间合并（`batcher.rs` 阈值思路），S2 做基准 |
| 会话双写 | ACP 会话与 TUI/WebUI 共用 sessions.db | 复用 `append_messages_batch` 单写者；session id 加前缀区分来源 |

## 10. 拍板点

| # | 决策 | 推荐 |
| --- | --- | --- |
| D1 | 入口形态 | **独立 `dtcode acp` 子命令**（不塞 serve/daemon） |
| D2 | 会话并发 | **v1 串行**（一连接一 prompt） |
| D3 | 权限超时 | **fail-closed `Deny`** |
| D4 | 宿主侧 fs/terminal | **不做**（安全边界） |
| D5 | `--yolo` 在 ACP 下 | **不提供** |
| D6 | 首个联调宿主 | **Zed（开放 registry）为主，Orca 借槽为辅** |
| D7 | 工时 | **24h**（S1 8 / S2 4 / S3 4 / S4 4 / S5 4） |
