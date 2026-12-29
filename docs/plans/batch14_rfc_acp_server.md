# Batch 14 RFC：ACP 服务端出口——让 dtcode 被 Orca / Zed / JetBrains / Neovim、Emacs 驱动

> 状态：**S1–S4 已实现**（S1 !268；S2/S3 !285；S4 见 §11）。P1/P2/P4 已由 S1 取证关闭
> （见 §7），剩余 P3/P5 待宿主联调（S5）；Orca 侧还需新增 dtcode 的 canonical ACP
> agent 定义（当前 Orca 内置 ACP 目录硬编码，`agentCmdOverrides` 对 dsh 等槽位被忽略）。
> 来源：自家计划
> [coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md) Batch 8 首条
> 「ACP 适配器——一次接入 Zed/JetBrains/Neovim/Emacs，不自研 fork 先行 | 24h」；
> 触发点是 2026-12-11 的 Orca 接入调研（Orca 只认内置 agent 目录，dtcode 既不在
> 目录里、也没有 ACP 会话面，只能当终端跑）。
>
> 本仓现状锚点经实读核验（2026-12-11，master `6d26e197`）。协议面证据有两处
> 本机来源：Orca 1.4.304 安装包内的 ACP 客户端实现（`app.asar` 实检），以及
> dsh 安装包内的 `@deepseek-ai/dsh-acp`（MIT，含 TypeScript 源码）与官方
> `@agentclientprotocol/sdk` 的 zod schema；另用 dsh 的 `acp` profile 做了一次
> 真实握手。官方 spec 站点本机不可达，但 SDK 即规范的机器可读实现。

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

## 2. 上游语义（ACP，按 Orca / dsh 的本机实现实检）

ACP = JSON-RPC 2.0，宿主是 client、我们是 agent（**方向与 MCP 相反**：MCP 里我们
是 server 出工具，ACP 里我们是 server 出会话）。Orca 包里出现的方法名：

| 类别 | 方法 | 说明 |
| --- | --- | --- |
| 必需 | `initialize` | 版本协商 + `agentCapabilities`（loadSession / promptCapabilities / mcpCapabilities） |
| 必需 | `session/new` | 建会话，返回 `sessionId` + `configOptions`；`modes` 是 schema 里另一个可选字段（早期推断的「`models`/`modes`」已证伪） |
| 必需 | `session/prompt` | 一次 turn；响应带 `stopReason`（值域 end_turn / max_tokens / max_turn_requests / refusal / cancelled）与可选 `usage` |
| 必需 | `session/update` | **通知**（无 id），agent→client 的流式事件 |
| 必需 | `session/request_permission` | 权限请求，client 回选中的 `optionId` |
| 必需 | `session/cancel` | 取消当前 turn |
| 扩展 | `session/load`、`session/resume`、`session/list`、`session/delete`、`session/close` | 会话持久化面 |
| 扩展 | `session/set_model`、`session/set_mode`、`session/set_config_option` | 运行中改模型/模式 |
| 扩展 | `session/fork`、`session/steering`、`session/prompt_complete`、`session/child_update` | Orca 侧自有扩展（子代理/插话），首期不实现 |

`session/update` 的 `sessionUpdate` 判别值（Orca 实检出现）：
`agent_message_chunk`、`agent_thought_chunk`、`tool_call`、`tool_call_update`、
`plan`、`available_commands_update`、`current_mode_update`、`session_info_update`。

`session/request_permission` 的选项 kind 有四种（`allow_once` / `allow_always` /
`reject_once` / `reject_always`），响应是 `{outcome:"selected", optionId}` 或
`{outcome:"cancelled"}`。**dsh 只发 `allow_once` / `reject_once` 两种**，源码注释
写明「永不从未知客户端响应推断持续授权」——本仓 S3 采用同一策略（见 D5b），
`AllowSession` / `AllowAlways` 不在 ACP 面暴露。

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
  `stderr`。已由 SDK 的 `ndJsonStream` 与一次真实 dsh 握手确认（§7 P1 关闭）。
- **D3 进程/会话模型：一进程一连接，多 session 串行**。`session/new` 可建多个
  会话，但同一时刻只跑一个 `session/prompt`（ACP 的 prompt 本身是串行语义；
  dsh 对同会话第二个 prompt 直接回 `invalidParams('a prompt is already in
  flight')`，本仓 S4 照此显式拒绝，S1 靠单线程循环天然串行）；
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
  `session/request_permission`，**只给 `allow_once` / `reject_once` 两个选项**
  （D5b：照 dsh 的 one-shot 模型，不向未知客户端暴露「永久允许」，
  `AllowSession` / `AllowAlways` 在 ACP 面不可达）；宿主的 `optionId` 回到
  `Approval`，`{outcome:"cancelled"}` 视为 `Deny`。
  **无响应/超时/连接断 → `Deny`（fail-closed）**。发请求前先 flush 已排队的
  `session/update`，保证宿主先看到工具卡片再弹权限框（同 dsh 的 `drainUpdates`）。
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

## 7. 结论与剩余待证

| # | 问题 | 状态 / 结论 |
| --- | --- | --- |
| P1 | stdio 分帧是 NDJSON 还是 LSP 式 `Content-Length`？ | **已关闭（S1）**：NDJSON。SDK 提供 `ndJsonStream`；dsh 实测一行一条消息 |
| P2 | `protocolVersion` 取值与兼容策略 | **已关闭（S1）**：SDK 常量 `PROTOCOL_VERSION`，dsh 实测回 `1`；单版本实现按规范「同版本或最新支持版本」处理 |
| P3 | Orca 的 `agentCmdOverrides` 是否允许任意命令、`agent_unconfigured` 判定、`dsh` 是否 ACP 型 | **待 S5**：需要在 Orca 设置里改完跑一次 `orca agent launch --agent dsh` |
| P4 | `session/update` 的 content block、`tool_call` 形状、permission option kind、`stopReason` 值域 | **已关闭（S1）**：文本块 `{type:"text",text}`；`tool_call{toolCallId,title,kind,status,rawInput}`、`tool_call_update{toolCallId,status,content}`；permission 四种 kind / `{outcome:'selected',optionId}`；`stopReason` 见 §2 |
| P5 | 宿主是否强制要求 `session/request_permission` 而非直接执行 | **待 S5**：需真实宿主跑一个写工具观察 |

> 取证不经网络：dsh 安装包内含 `@deepseek-ai/dsh-acp` 的 TypeScript 源码与
> `@agentclientprotocol/sdk` 的 zod schema（`asar` 解包即读），再加一次真实
> `dsh acp` 握手。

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
| D5b | ACP 权限选项 | **只发 `allow_once` / `reject_once`**（照 dsh：不从未知客户端响应推断持续授权；`AllowSession`/`AllowAlways` 不外露） |

## 11. 实现记录（S1，!268，2026-12-11）

- **协议面全部落到本机证据**：dsh 真机握手（NDJSON / `protocolVersion: 1` /
  `session/new` 回 `configOptions` / `stopReason: end_turn`）+ dsh-acp 源码 +
  SDK schema。RFC 初稿里「`models`/`modes`」与「失败回 refusal」两处推断被证伪，
  已在上文改正。
- **S1 落地范围**：`dtcode acp` 子命令、`initialize` / `session/new` /
  `session/prompt`、文本与思考增量、`usage` 回填、能力位显式声明；主循环
  泛型化以便内存 duplex 驱动端到端测试。
- **安全**：拒绝 `--yolo` / `--sandbox danger-full-access` /
  `--ask-for-approval never`（clap 全局旗标不守卫会被静默接受）。S1 尚无
  `request_permission`，写工具因此 fail-closed 拒绝——S3 才出现「宿主批准」。
- **意外约束**：给子命令挂自有 `--model/--max-steps` 会让 clap 在 Windows
  debug 构建下渲染**任意**子命令 help 时栈溢出（命令树已接近 1MB 主线程栈），
  已改为复用全局旗标；后续新增带参数子命令会遇到同一个坑。

## 12. 实现记录（S2–S4，2026-12-18）

- **S2/S3（!285）**：`StreamEvent → session/update` 投影层（文本/思考合并、工具卡片
  状态机、`ToolKind` 映射）；`AcpApprover` + `session/request_permission` 一次性
  `allow_once`/`reject_once`、超时/断连 fail-closed。后续 !286/!289 修复取消路径、
  取消安全读帧（`read_until` + Server 级行缓冲）与 turn 期间 JSON-RPC 错误边界。
- **S4**：`initialize` 声明 `loadSession=true` 与 `sessionCapabilities.{list,delete,resume}`；
  `session/new` 返回 `modes`（plan=只读+Ask / build=工作区写入+当前 CLI 审批策略）与
  `configOptions`（当前 provider 的 model select，取自同一 endpoint 的
  `provider.model` / `provider.models`）；实现 `session/load` / `session/resume`（从 `sessions.db` 恢复
  历史消息，SQLite 读取走 `spawn_blocking`）、`session/list`、`session/delete`、
  `session/set_model`（并发 `config_option_update`）、`session/set_mode`（热重建 gate/文件/网络沙箱并发
  `current_mode_update`）、`session/set_config_option`（model/mode，按 ACP schema 返回更新后的
  `configOptions`）。只暴露 plan/build，不向宿主开放 yolo/never。
- **会话数据边界**：ACP 自建会话 id 带 `acp-` 前缀；`session/list` 只列 ACP 会话，
  `session/load|resume|delete` 拒绝非 ACP 会话，避免宿主触及其他入口共用
  `sessions.db` 的会话。
- **未做/边界**：`session/fork`、`session/close`、`additionalDirectories` 与宿主侧
  `fs/*`/`terminal/*` 不在范围；`session/new` 的 `cwd` 仍以进程启动目录为准（仅记录
  警告），Orca 实际以工作区为进程 cwd 拉起。真实宿主联调（S5）与 Orca canonical
  agent 定义待外部推进。

## D-04 ACP S5 宿主兼容证据矩阵（M0 追加，2026-12-20 拍板）

状态：已拍板（M0 评审）。S5 是**证据收集**而非新功能：在真实宿主里逐项跑通下表并留存证据（请求/响应帧 + 宿主截图 + dtcode 日志行），全部通过后把本节标记为「已验证」并更新 S5 记录。任一项不过先修 dtcode 侧，不改协议语义。

| # | 验证项 | Orca 借槽 | Zed 注册表 | 通过标准 / 证据形态 |
|---|---|---|---|---|
| 1 | **session cwd vs 进程 cwd** | Orca 以工作区为进程 cwd 拉起，两者应一致 | 注册表方式进程 cwd 可能落在 Zed 工作目录之外——`session/new` 的 `cwd` 参数与实际 cwd 可能不一致 | 两值一致，或「dtcode 采用宿主 cwd 参数」的决策被记录；帧 + 日志警告行 |
| 2 | **`mcpServers` 忽略行为** | 宿主会话请求携带 `mcpServers` 时 dtcode 忽略并告警 | 同左 | 宿主不因忽略而断连/报错；告警日志行 |
| 3 | **写工具/权限往返** | 触发一次写工具 → `session/request_permission` 弹宿主 UI | 同左 | `allow_once` / `reject_once` 各一轮；超时/断连 fail-closed（工具失败、会话存活）；帧 + 宿主截图 |
| 4 | **modes 往返** | plan ↔ build 切换 → `current_mode_update` 回推 | 同左 | 宿主模式选择器与 dtcode 生效模式一致（plan 只读生效）；帧 |
| 5 | **会话生命周期** | `session/load` / `session/list` / `session/resume` / `session/set_model` / `session/set_config_option` | 同左 | 恢复后历史完整、模型切换即时生效；帧 |
| 6 | **长会话稳定性** | 取消（Esc）、大 diff payload、多 turn | 同左 | 无帧错位、无孤儿进程、取消 < 2s；日志 |
| 7 | **canonical agent 外部需求** | Orca 侧注册 canonical agent 需要的字段清单（name / display / description / MCP 透传策略）由 Orca 侧给出，dtcode 按清单补 agent manifest（如需） | Zed 侧走注册表，无此需求 | Orca 侧需求清单文档化；dtcode 侧差距列表 |

**外部依赖**（不在 dtcode 仓内解决）：Orca 借槽入口与 canonical agent 定义、Zed 注册表配置。S5 排期挂在 2026-12 计划的 15.1/D-04 工作项下推进。
