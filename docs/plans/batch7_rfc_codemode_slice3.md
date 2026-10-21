# RFC：Code Mode 完备化（切片 3+）— Batch 7.1

> 建立日期：2026-10-21　状态：待评审
> 前置：[coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md) Batch 7.1
> 对标证据：[../reports/oss-bench-2026-10/popular-cli-agents.md](../../reports/oss-bench-2026-10/popular-cli-agents.md)（Pi codemode / DSH PTC Mode）、同目录 codex-opencode.md（OpenCode 2 默认开启、Codex 0.162/0.163 ranked search）——四家独立收敛，详见 §8。
> 代码锚点均经实读核验（2026-10-21，master `da7a0be` 后）。

## 1. 背景与目标

切片 1-2 已落地（`[codemode]` 默认关、只读四件套白名单、`include_mcp` 桥 + 预算目录 + searchTools 兜底）。本 RFC 完成「完备化」：写工具准入、嵌套调用防线补齐、searchTools 排序、灰度打点与默认开启评估、`/mode` 热切回灌修复。价值：工具规模扩展性与 token 成本（4 家对标方 10 月共同押注方向）。

## 2. 现状盘点（file:line）

| 位置 | 现状 |
|---|---|
| `crates/cli/src/commands/provider_setup.rs:179-199` | 唯一装配点：`CodeModeTool::build(&registry, …)` + `registry.register`，置于 MCP 块**之前**（late-attach spawn 需捕获句柄回灌） |
| `provider_setup.rs:215-234` | on_demand 迟到挂载：spawn 内 `handle.attach_mcp(attached)` |
| `provider_setup.rs:259-265` | include_mcp 立即挂载（on_demand 目录） |
| `provider_setup.rs:267-283` | **P0（已修，见 §3-1）**：重复 `build+register`，HashMap 顶掉已挂 MCP 的实例 |
| `crates/tool-codemode/src/lib.rs:159-189` | build：只读硬过滤（read_only() 才可入白名单） |
| `lib.rs:198-252` | 嵌套调用执行：**缺 file/network sandbox 与 approval_lock**（对比 `agent/dispatch.rs:654-674` 的完整前置检查） |
| `lib.rs:254-262` | read_only 动态聚合（include_mcp 含非只读 MCP 工具时翻 false） |
| `crates/core/src/tool.rs:98-103` | `register` = HashMap 按名顶替（双装配静默失效的根因） |
| `tui/runtime.rs:453-464`、`commands/repl.rs:241-276`、`builders.rs:254` | `/mode` 热切重建的 gate 暂不回灌 codemode（builders.rs 注释自认） |
| `crates/config/src/types/runtime.rs` | `CodemodeConfig { enabled, tools, include_mcp }` |

## 3. 问题清单（按严重度）

1. **P0｜include_mcp 静默失效**（双装配 HashMap 顶替）——**已修**，随本 RFC 同 PR 提交（`fix-codemode-double-assembly.ps1` 删除第二装配块，保留被 late-attach 与立即挂载共用的实例）。
2. **P1｜嵌套调用绕过 file/network sandbox**：`lib.rs:198-252` 只走 gate，未做 `dispatch.rs:665-674` 的 check_read/check_write/check_network——脚本内 `read_file` 可读穿 forbid_read 路径。
3. **P1｜嵌套调用未接 approval_lock**：并行化后（§4.4）会并发弹审批。
4. **P2｜/mode 热切 gate 不回灌**：热切后 codemode 手里的 gate 与主 gate 脱钩。
5. **P2｜searchTools 无排序**：线性遍历，工具规模上去后可用性差。

## 4. 设计

### 4.1 写工具准入＝白名单即授权

`CodemodeConfig.tools` 允许显式配置写工具；`build` 去掉 read_only 硬过滤（lib.rs:159-189）。语义变化：**白名单即授权**——脚本内每个嵌套调用逐个过 permission gate（allow/ask/deny + 会话授权记忆，复用 `SessionGrants`）。白名单含写工具 → codemode 工具整体 read_only 动态聚合翻 false（lib.rs:254-262 既有逻辑），顶层调用先按 edit 轴裁决一次。默认四件套（read_file/ls/glob/grep）与默认行为完全不变。

### 4.2 NestedCallContext：嵌套调用走完整前置管线

把 `dispatch.rs:654-674` 的前置检查（stale registry、check_read/check_write、check_network、approval_lock 串行化）提取为 core 共享 helper，codemode 嵌套调用经新结构 `NestedCallContext` 注入同一管线——修 P1-2/P1-3。QuickJS 沙箱逃逸面不变：嵌套调用与顶层工具调用走同层 gate。

### 4.3 searchTools 打分排序

打分序：精确同名 > 前缀 > 分段子串 > 描述词 BM25-lite > server 命中；最近成功调用 usage 提权。`describeTool` 返回完整 schema。预算（默认 12000 字符）与 limit（默认 20）进 `CodemodeConfig`。对标 Pi searchTools(BM25) 与 Codex ranked tool search。

### 4.4 并发准入与 deadline

嵌套调用 `Semaphore` 默认 2（对标 Pi worker admission 限 2），单调用 deadline 默认 30s，均 config 化。不引入常驻 pool；真并行桥（脚本内并发 join）3c 前先 2h spike 再定。

### 4.5 灰度打点与默认开启评估

打点**唯一定位**在 `Agent::tools_snapshot()`（`agent/types.rs:573-582`）：schema 字节数/工具数/启用面，jsonl 落盘仿 quota_log。before/after 用 ≥20 MCP 工具评测集 × 3 轮，验收 ≥50% 降幅。**默认开启不随本 RFC 翻**——凭灰度数据另评审（红线）。

## 5. 分期与工时

| 期 | 内容 | 工时 |
|---|---|---|
| 3a | P0 修复（随本 PR）+ NestedCallContext + approval_lock 接线 + sandbox 嵌套补齐 + 回归测试 | 14h |
| 3b | 写工具准入 + read_only 动态聚合 + permission 集成测试（wiremock MCP server 走 gate 三态） | 12h |
| 3c | searchTools 排序 + describeTool + 预算 config 化 + Semaphore/deadline + /mode 回灌修复 + 灰度打点 | 14h |

合计 40h。`/mode` 回灌修复放 3c（依赖 3a 的 NestedCallContext 结构）。

## 6. 测试与验收

- 单测：白名单含写工具的准入三态（allow/ask/deny）、read_only 聚合翻转、searchTools 排序序、Semaphore 上限、deadline 触发
- 集成：include_mcp attach 后脚本内调用 MCP 工具走 gate（wiremock 模拟 MCP server）；嵌套调用无法读穿 forbid_read
- 验收：≥20 MCP 工具场景 schema token 占用下降 ≥50%；`/mode` 热切后 codemode gate 与主 gate 一致；安全审查清单确认无嵌套绕过路径

## 7. 风险与红线

- QuickJS 沙箱逃逸面不因本 RFC 扩大（嵌套调用同层 gate）
- **默认开启永不自动翻**（红线）：凭灰度数据 + 评审
- approval_lock 串行化与并行桥存在张力：3c 前先 spike

## 8. 引用

- 代码锚点见 §2（实读核验 2026-10-21）
- 对标：popular-cli-agents.md §二（Pi codemode）/ §DeepSeek Harness PTC Mode；codex-opencode.md §Code Mode
- 流程：docs/plans/coding_agent_product_optimization_2026-10.md Batch 7.1
