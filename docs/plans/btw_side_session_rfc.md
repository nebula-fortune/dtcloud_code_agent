# RFC：/btw 侧会话——临时旁路对话（对标 MiniMax Code）

> 状态：**提案（待拍板）**。来源：优化候选盘点（2026-11-27，对标
> [MiniMax-AI/minimax-code](https://github.com/MiniMax-AI/minimax-code)
> `docs/tui-capabilities.md`「Side conversations」节）。只做设计，不改生产代码。
> 本仓现状锚点经实读核验（2026-11-28，master `d06f42df`）。

## 1. 问题

长任务推进到一半（如「重构 + 跑测试」进行中），用户常冒出一个**临时性**
问题：「刚才那个函数在第几行？」「这个错误一般是什么原因？」——在主会话
里问，答案会永久占据上下文（compaction 后仍在摘要里），稀释主线任务的
上下文预算；不问，就得自己翻文件。

MiniMax Code 的解法：**侧会话（side conversation）**——一个临时的、
与主会话隔离的对话视图，问了即走，主线上下文零污染。

## 2. 上游语义（minimax-code 文档实引）

- `/btw <prompt>` 或 `/side` 打开临时侧会话；`Ctrl+/` 在主/侧视图间切换。
- `Ctrl+C` 在侧视图空输入时**丢弃**侧会话；`/retry` 在侧视图重发最后一条。
- 排除面：Plan 模式、Goal turn、子代理会话不开启侧会话。

## 3. 本仓现状（实读证据）

| 事实 | 位置 |
| --- | --- |
| TUI 主循环单 `App.entries` 转录，无第二视图 | `crates/cli/src/tui/state.rs`（`App.entries`） |
| `Agent` 持久化绑定 session_store（每条消息实时落 `sessions.db`） | `crates/core/src/agent/turn.rs:135-146`（pending 标记） |
| `/bg` 是一次性后台任务（结果进底部面板），非交互对话 | `crates/cli/src/tui/app/commands.rs`（cmd 区域） |
| 权限门 / Guardian / quota log 挂在 Agent 构建上 | `tui/app_config.rs`（build_background_agent 先例） |
| 前台 turn 期间按键排队、Esc 取消 | `tui/app/runtime.rs:531-549` |

## 4. 设计决策（含推荐）

- **D1 交互面：仅 TUI 首期**。REPL（cooked 终端）无双视图能力；serve/WebUI
  需要会话级隔离改造，均后续切片。
- **D2 会话模型（关键拍板点）**：侧会话用**独立的临时 Agent**（独立
  session id，前缀 `side-`），但**不落 sessions.db**——构建时断开
  session_store 持久化（Agent 构造已有 `disabled()` 先例可循，见
  `git_workflow::disabled`），退出即丢。理由：「临时性」是语义本体；落库
  会让会话列表被旁路问答刷屏。
- **D3 视图**：`Ctrl+/` 切换主/侧转录；侧视图激活时输入框照常工作，
  提交进侧 agent。转录渲染复用现有 chat 渲染（换数据源即可），不新建组件。
- **D4 生命周期**：`/btw <prompt>` 开启（首个 prompt 即首条侧 turn）；
  `/btw discard` 丢弃（`/undo` 不可用——没有自动提交可回滚，侧会话的
  权限 preset 继承主会话但**默认 ReadOnly**，防旁路改文件）；TUI 退出即丢。
  `Ctrl+C` 空输入丢弃对齐上游。侧会话期间主会话的 turn **不可并发**
  （v1 串行：切回主视图才能提交主线 turn）。
- **D5 与 /bg / solo 的分工**：/bg = 一次性后台任务（不交互）；solo =
  两阶段确认流；/btw = **交互式旁路问答**。三者正交。
- **D6 配额与遥测**：共享主会话 quota log（usage.jsonl 照记）；模型路由 /
  能力卡照常生效——旁路问答按普通 turn 走全链路，只是不持久、不进主线。

## 5. 切片（拍板后开工）

| 片 | 内容 | 门禁 |
| --- | --- | --- |
| S1 | App 双转录状态（`side_entries` / `view: Main\|Side`）+ Ctrl+/ 切换 + `/btw <prompt>` / `/btw discard` + 临时 Agent 构建（断持久化、ReadOnly preset） | quick |
| S2 | 侧会话 turn 执行与流式渲染（复用 run_agent_turn）；主/侧 turn 的互斥与提示 | quick |
| S3（可选） | `/retry`；侧会话导出为主会话消息（「把这条结论带回主线」按钮） | 另议 |

## 6. 非目标

- 跨重启恢复侧会话（临时性是本体）；REPL / serve / WebUI 侧会话；侧会话
  并发主线 turn（v1 串行）。

## 7. 拍板点

| # | 决策 | 推荐 |
| --- | --- | --- |
| D2 | 侧会话是否落库 | **不落**（临时性本体；断 session_store 持久化） |
| D4 | 侧会话默认权限 | **继承 preset 但首期强制 ReadOnly**（旁路问答不写作；要改文件回主线） |
| D4b | 侧会话与主线 turn 并发 | v1 **串行**（并发引入双 agent 锁与转录交错，复杂度跳跃） |
