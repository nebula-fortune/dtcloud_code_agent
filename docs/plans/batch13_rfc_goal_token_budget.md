# Batch 13 RFC：Goal token 预算封顶 + 停止前 handoff note（对标 Qwen Code）

> 状态：**已实现（!226，2026-11-28）**；拍板点全按「推荐」列落地，与原稿的
> 出入见文末「实现记录」。来源：优化候选盘点（2026-11-27）——自家计划
> [coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md)
> 已列「goal token 预算封顶 + 停止前 handoff note | Qwen 2026-08-27/09-17 | 8h」，
>
> 本仓现状锚点经实读核验（2026-11-28，master `d06f42df`）。

## 1. 问题

Goal Mode（`--goal` / `--resume`）跑长任务时**没有费用上限**：agent 一直跑到
judge 满意或 `max_steps` 步数耗尽，token 累计无界。对标 Qwen Code 的解法：
给长任务设 token 预算；预算耗尽时**不是硬杀**，而是让 agent 收尾——生成一份
handoff note（做了什么 / 剩什么 / 下一步怎么接），目标转 Paused，下次 resume
从 note 无缝续跑。

## 2. 现状盘点（实读证据）

| 事实 | 位置 |
| --- | --- |
| 已有 QuotaEnforcer 先例：每轮 stream drain 后查 usage.jsonl，超配额发警告消息并 `Err(QuotaExceeded)` | `crates/core/src/agent/turn.rs:295-320` |
| 累计计数器：`agent.token_usage() -> (total_prompt, total_completion)` | `crates/core/src/agent/mod.rs:95` |
| goal 每次 `--resume` 执行**一个** goal turn（planner+executor+judge），连续推进靠用户反复 resume | `crates/core/src/coordinator.rs:218`；`crates/cli/src/commands/mod.rs:490` |
| goal 状态 Active / Paused / Done；resume 渲染 goal_context（目标 + checkpoints） | `crates/core/src/goal.rs:16-24, 258-278` |
| judge 已有「独立 provider 调用 + 超时 + 宽松解析」全套模式可镜像 | `crates/core/src/goal_judge.rs:66-87` |
| 配额是窗口检查（usage.jsonl 事实源），**不是任务预算**——两者正交 | `turn.rs:308-312`（flush 后检查） |
| runaway / loop_guard 是重复检测（每轮），与累计体量无关 | `crates/core/src/runaway.rs` |
| compaction 由 `last_prompt_tokens` 触发（上下文窗口驱动），非费用驱动 | `crates/core/src/agent/mod.rs:364-370`（batch12 RFC 盘点） |

## 3. 设计决策（含推荐）

- **D1 预算口径：per-goal 累计**（prompt + completion，跨该 goal 的全部
  turn/resume 累计），存 `goals.db` 新列 `spent_tokens`——不随会话上下文
  compaction 失忆，跨重启可续算。config：`[goal].budget_tokens: u64`
  （0 = 不限，默认；Qwen 同款默认关）。
- **D2 执行点（两层）**：
  1. **turn 边界**：每次 `run_goal` 落定后累计 `spent_tokens`，超限 → 目标转
     `Paused`（原因「预算耗尽」）+ 生成 handoff note——下一轮 resume 被拦，
     提示先看 note。
  2. **turn 内部（QuotaEnforcer 镜像）**：goal turn 的每个工具轮次边界查
     `spent + 本轮累计 >= budget`，超限发系统消息「预算将尽，请收尾」并
     注入收尾指令（「总结当前进度并停止」）——对齐 QuotaEnforcer 的
     「警告 + 终止」结构，但**软着陆**：给模型一轮收尾机会再断。
- **D3 handoff note**：镜像 goal_judge 模式（独立 provider 调用、60s 超时、
  `max_tokens` 封顶），输入 = goal 目标 + checkpoints + 本轮摘要；输出 =
  结构化 note（已完成 / 未完成 / 下一步 / 风险）。持久化两处：
  ① 写入 goal（新 checkpoint，`summary = "handoff: …"`）；② `goals.db` 加
  `handoff_note` 列（resume 时经 `render_goal_context` 注入——续跑即接上）。
- **D4 目标状态：`Paused` 而非 `Done`**（预算耗尽 ≠ 任务完成；judge 才有权
  判 Done）。`--goal list` 显示 `spent/budget` 与 Paused 原因。
- **D5 超限后 resume 的行为**：默认拦下并展示 note（防手滑继续烧）；显式
  `--resume --budget-reset`（或 `goal budget reset`）清零重算才放行。

## 4. 与既有机制的关系（非目标 / 区分）

- **quota**：窗口配额检查（远端额度），预算是**任务费用上限**——并存不替。
- **compaction**：上下文窗口驱动，与费用驱动正交；预算耗尽的 goal 照常可
  compaction。
- **runaway / loop_guard**：单轮内重复行为检测；预算是跨轮累计体量。
- **batch12（learn/goal）**：同样计划 `goals.db` v2 迁移（criteria 表）——
  **本 RFC 的迁移应与 batch12 协调**（同一次 v2 迁移带上 `spent_tokens` /
  `handoff_note` 列，或明确先后），避免双写迁移冲突。

## 5. 切片（拍板后开工；实现建议独立会话）

| 片 | 内容 | 门禁 |
| --- | --- | --- |
| S1 | 预算记账：goals.db 迁移（协调 batch12）+ `spent_tokens` 每轮累计 + `[goal].budget_tokens` 配置 | **full**（迁移） |
| S2 | turn 内软收尾：QuotaEnforcer 镜像（轮次边界检查 + 收尾指令注入）；turn 边界累计与 Paused 转换 | quick |
| S3 | handoff note：goal_judge 镜像生成 + 持久化（checkpoint + 列）+ resume 注入与拦截 | quick |
| S4 | CLI 面：`--goal list` 显示 spent/budget；`--budget-reset`；超限提示文案 | quick |

## 6. 非目标

- 非 goal 场景的预算（/loop、普通 chat）——首期只做 Goal Mode（Qwen 语义
  即长任务）；通用预算可在机制落地后作为 `[agent].budget` 追加。
- token 精确计费换算（金额）——token 体量口径；金额展示归 `/usage` quota。
- TUI / Desktop 的预算面板——CLI 先行。

## 7. 拍板点

| # | 决策 | 推荐 |
| --- | --- | --- |
| D1 | 预算口径 | **per-goal 累计**（跨 resume 持久） |
| D2 | 超限后状态 | **Paused**（Done 只归 judge） |
| D3 | note 生成 | **goal_judge 镜像模型调用**（备选：checkpoint 机械拼接，零成本但质量差） |
| D4 | turn 内行为 | **软收尾**（警告 + 一轮收尾机会），非硬杀 |
| D5 | 与 batch12 迁移 | **协调一次 goals.db v2**（先后由排期定，迁移文件不双写） |

## 8. 实现记录（2026-11-28，!226）

拍板点 D1–D5 均按推荐实现。以下是落地时相对本稿的细化与出入，以及促成
它们的实测依据（脚本 provider 驱动真实 Agent turn 的端到端用例：
`agent/tests.rs` 的 `budget_*`、`coordinator.rs` 的 `budget_*`）。

- **越界后的工具调用不执行**（D4 细化）：§3 D2.2 只写了「注入收尾指令」。
  实现把越界轮次的工具一律跳过，并为每个调用补一条**合成 Tool 结果**
  （内容说明「未执行：预算耗尽」），再注入 `Message::user` 收尾 nudge。
  原因有二：再跑工具只会多花 token；更关键的是带 tool_calls 的 assistant
  消息后面必须紧跟对应的 Tool 消息，否则下一次 provider 调用会被拒收
  （Anthropic / OpenAI 都强制这一顺序），而仓里没有悬空 tool_calls 的
  修复机制。nudge 沿用 turn 循环既有惯例：user 角色、只进内存会话、不落库。
- **收尾轮直接结束 turn**：警告之后的第一轮回复若不含工具调用 = 软收尾
  成功，立即结束，不再进入截断续写 / verify / auto-eval 的系统追加轮——
  那些轮会继续花 token，且一旦再要工具就被闸门判越界，把成功收尾变成失败。
- **闸门按「本轮用量」判，不按生命周期累计**：`Agent::token_usage` 是进程
  生命周期累计（`run()` 不重置）。闸门以挂闸时的读数为基线做差；已花基数 =
  goals.db 累计 + 本轮到挂闸时为止 planner 已花的部分。当前 CLI 每个进程
  只跑一个 goal turn，所以这在现状下不显形，但 `run_goal` 的 API 本身必须
  正确。闸门在三处 `executor.run` 之前统一挂上（planner 失败 / 无输出的
  回退路径 ×2 + 主路径）。
- **记账覆盖所有返回路径**：`run_goal` 拆为包装层（基线快照 + 边界记账 +
  暂停）与内层执行（`run_goal_turn`）。用户取消、planner 回退、预算终止
  都会落记账——早退漏记会让「反复在 planner 阶段取消」绕开预算。
- **note 生成不依赖 judge 开关**（D3 细化）：生成句柄优先独立 judge，未配
  judge 时退回 executor 自己的 provider；否则只设 `budget_tokens`、没开
  `judge_enabled` 的用户永远只有机械拼接。用户已取消（Ctrl-C）时不再等
  模型调用（至多 60 秒超时），直接机械兜底。**note 生成自身的 token 不计入
  goal 预算**（输出封顶 600 token、有超时）。
- **`--budget-reset` 不复活 Done 的目标**：只清累计与 note；Paused（预算
  暂停）回到 Active，其它状态原样保留。
- **D5**：batch12 当时尚未落迁移，goals.db v2 由本片独立完成
  （`PRAGMA user_version` 版本化、可重复执行，v1 旧库升级有回归测试）。
