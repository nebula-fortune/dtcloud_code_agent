# 编程智能体产品优化计划

> 建立日期：2026-08-09
> 对标范围：Codex、OpenCode、MiMo-Code、Qwen-Code、Aider、Plandex，以及本仓既有路线图与三端实现。
> 原则：不再堆叠孤立入口，优先完善长任务的可控性、可观察性、可恢复性与跨端一致性。

## 已具备的竞争基础

- 安全：文件、命令、网络三轴权限，运行时模式切换，受保护元数据与 per-path ACL。
- 上下文：多层 `AGENTS.md`、Repo Map、LSP、Skills、Memory 与多 Provider 路由。
- 自主任务：Goal/Stop judge、子代理、后台任务、worktree 隔离与 Hook。
- 变更管理：git-centric 自动提交、`/undo`、Diff、Review 与逐文件裁决。
- 多端：TUI、WebUI、Desktop 共用核心 Agent 与设计令牌。

## 当前主要差距

| 优先级 | 方向 | 当前问题 | 借鉴重点 |
|---|---|---|---|
| P0 | 连续对话 | WebUI 支持运行中排队，Desktop 会锁死输入，三端行为不一致 | Codex/OpenCode 的运行中 steering 与 follow-up |
| P1 | 任务时间线 | 工具、推理、耗时、失败分散展示，缺少统一的 turn 状态模型 | Codex 的任务过程、OpenCode 的 session/tool parts |
| P1 | 变更审阅 | Diff、Review、Git、自动提交彼此独立，缺少“本轮改了什么”的聚合入口 | Aider 的 git-centric 工作流、Plandex 的 proposal/apply |
| P1 | 上下文发现 | Desktop 有 `/` 命令补全，文件引用入口不统一；WebUI 缺少命令发现 | Cursor/OpenCode 的 mention 与 command palette |
| P2 | 会话交接 | 缺少面向人的任务摘要、恢复点与分支会话入口 | Codex resume、Goal checkpoint、会话分支 |
| P2 | 跨端一致性 | Chat、Tool Timeline、Dialog、Toast 各端重复实现 | 共享状态模型优先于只共享视觉组件 |

## 分阶段实施

### Phase 1：连续对话与操作语义（本轮）

- [x] Desktop 运行中保持输入可用，新消息进入 FIFO 队列。
- [x] 运行中主操作明确显示“加入队列”，停止操作降为紧凑次级按钮。
- [x] 展示队列数量与内容，支持移除未执行消息。
- [x] 当前 turn 完成、失败或停止后自动续发下一条。
- [x] 补齐 Hook 与组件测试，完成构建和视觉验收。

### Phase 2：统一 Turn Timeline

- [x] 定义跨端 `TurnStatus`：queued/running/waiting/failed/cancelled/completed。
- [x] 工具调用按 call id 原位更新，统一耗时、错误摘要和重试入口。（失败时整轮重试，保留权限与上下文检查）
- [x] WebUI 在 turn 完成、失败或取消后保留工具时间线；未完成调用收束为失败并展示受限错误摘要，与 Desktop 的诊断体验一致。
- [x] 聚合本轮修改文件、执行命令、测试结果和 token 使用。
- [x] 将 WebUI/Desktop/TUI 映射到同一状态模型。

### Phase 3：变更审阅与恢复

- [x] 每轮完成后提供“查看更改”入口，聚合 Diff、Review 和自动提交。
- [x] 支持按文件接受、丢弃以及整轮撤销，并明确展示可恢复范围。
- [x] Plan 模式产物与 Build/Apply 建立可审阅交接，写入前检测上下文过期。（Desktop 已接入真实只读工具集、工作区内容指纹与原子 Apply 校验）

### Phase 4：上下文与会话效率

- [x] 统一 `/` 命令目录及各端能力标记，禁止展示当前端不支持的命令。（Desktop/WebUI/TUI/REPL 共用 JSON 能力目录）
- [x] 统一 `@/#` 文件引用，提供模糊搜索、最近文件和多文件上下文。（Core 统一安全注入，Desktop/WebUI/TUI/REPL 支持多文件、空格路径与最近引用）
- [x] 会话列表增加任务摘要、状态、模型、更新时间和恢复点。（持久元数据与实时运行态合并，WebUI/TUI 可识别恢复位置）
- [x] 支持从历史消息创建分支会话，避免破坏原任务上下文。（事务复制完整上下文，WebUI 支持消息级分支与自动切换）

## 验收指标

- 长任务运行时用户可以继续输入，不丢草稿，不误解“发送/排队/停止”。
- 任一 turn 可在一个视图内回答：正在做什么、做过什么、改了什么、为何失败、如何恢复。
- 同一操作在 TUI、WebUI、Desktop 的状态与术语一致。
- 新交互必须具备键盘操作、错误恢复、自动化测试与窄屏验收。
