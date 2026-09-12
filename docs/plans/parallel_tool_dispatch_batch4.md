# 工具能力升级排期（Batch 4）：并行工具执行

> 建立日期：2026-09-10
> 背景：进化功能分析第一梯队 #1（对标 Codex / Claude Code 的并行 tool
> calls）。现状 `handle_tool_calls` 对模型单次响应内的多个 tool call 逐个
> 串行执行（`dispatch.rs` 的 `for tc in tool_calls` 循环）——探索期模型常连发
> 5-10 个只读工具（read_file / grep / codegraph），耗时线性叠加，成为长任务
> 最直接可感知的延迟源。
> 原则：**写工具与交互工具保持串行语义完全不变**；只读工具并发执行；
> session 消息与流事件严格保持 tool_calls 原始顺序（三端消费者按 call id
> 原位更新，协议不变）。

## 排期总览

| 阶段 | 主题 | 预估 | 风险 | 门禁 |
|---|---|---|---|---|
| D1 | dispatch 三阶段改造 + 并行分类 | 2-3 天 | 中（并发正确性） | quality:quick |
| D2 | 并发/顺序/取消回归测试 | 1 天 | 低 | quality:quick |

## D1：执行模型改造

**为什么不能直接用 `read_only()` 做并行判据**：`ask_user`、`subagent`、
`use_skill`、`browser_tool`、`plan_exit` 等虽是 `read_only = true`，但分别是
交互式提问、子代理派生、ACL 状态变更、有状态浏览器会话、模式切换——并行会
破坏语义。因此并行性必须显式 opt-in，与 `read_only`（权限轴概念）解耦：

- Tool trait 新增 `fn parallel_safe(&self) -> bool { false }`（默认串行）。
- opt-in 白名单（本轮 21 个）：
  - tool-builtin：`read_file` `ls` `glob` `grep` `read_image` `check_quota`
    `recall` `code_review` `dtcloud_modules`
  - tool-codegraph：`list_symbols` `read_symbol` `find_references`
    `trace_callers` `trace_callees` `trace_chain` `file_deps` `blast_radius`
    `repo_map` `ast_search` `web_fetch` `web_search`
- 明确不并行（默认 false，无需改动）：bash、写工具家族、`subagent`、
  `ask_user`、`use_skill`、`browser_tool`、`plan_exit`、`open_file`、
  `auto_fix`、`dtcloud_server`、`dtcloud_validate`、MCP 适配器、
  `lsp_query`（LSP stdio 客户端并发安全未验证）。

**dispatch 三阶段拆分**（`execute_tool(&self)` 本就是不可变借用，可变性
集中在前后处理——这是本方案成立的结构前提）：

1. **pre_admit（顺序）**：render 头、loop guard、skill ACL、pre-hook
   （block/modify）。本阶段不做任何 session 写入。
2. **并发执行**：同批 admitted 调用 `join_all` 并发跑 `execute_tool`，
   外层 `select!` 监听 CancellationToken。批次只收集**连续**的
   parallel-safe 调用且 ≥2 个，遇到非并行调用即断批（保证
   use_skill → 后续工具的 ACL 语义、写后读的可见性语义与串行一致）。
3. **finalize（严格按原顺序）**：拒绝的走 `reject_tool`；成功的走输出
   投影、`files_edited` 追踪、ToolResult 事件、persist、session.push、
   loop_guard.record、post-hook、webhooks。消息顺序与串行执行逐条一致
   （OpenAI 协议按 tool_call_id 匹配，保持顺序是保守兼容）。

**审批串行化**：并行批次在 ask 模式下（如 Untrusted）可能同时触发多个
交互审批。Agent 新增 `approval_lock: tokio::Mutex<()>`，`check_permission`
期间持锁——审批提示逐个弹出不交错，其余并行收益保留。

## D2：验收

- [x] 并发证明：barrier 双工具测试（若串行执行，barrier 等待超时，可判定）
- [x] 非并行工具断批：parallel → seq → parallel 的事件顺序与串行一致
- [x] 混合批次 session 消息顺序 = tool_calls 原始顺序
- [x] 批次中途取消 → `Err(Cancelled)`，且不把取消渲染成工具错误
- [x] `read_only=true` 但未 opt-in 的工具形态不并行（交互式保护）
- [x] 审批锁：同一 agent 并发 gate.check 串行化
- [x] `cargo test --workspace` + clippy `-D warnings` + fmt + quality:quick

## 明确不做（本轮）

- **subagent 并行编排**：进化功能 #3（多代理）单独立项，本轮 subagent 保持
  串行（其结果回灌与深度控制语义不动）。
- **lsp_query 并发**：等 LSP stdio 客户端请求多路复用验证后再 opt-in。
- **MCP 工具并发**：transport 适配器的并发安全（stdio JSON-RPC slot 管理）
  待验证后另行 opt-in。
- **动态并发度调节**：固定全并发（单批上限即模型单次响应的工具数），
  信号量限流等真实瓶颈出现再加。
