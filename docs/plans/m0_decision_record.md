# M0 决议记录：OD-1～OD-6 确认关闭 + 调研增量采纳

状态：**M0 关闭**（2026-12-29 用户确认，全部按推荐项采纳）。
依据：D-01～D-05 RFC 已于 2026-12-20 M0 评审写入拍板结论并随 !296 入库（本记录为对既有拍板结论的正式确认，不改变任何技术内容）；[development_plan_2026-12.md](development_plan_2026-12.md) §0.2 的「仍需拍板」状态就此关闭。
效果：**Batch 15（M1 并行子代理基础）取得开工许可**，各工作包从最新 master 拉分支。

## 1. OD-1～OD-6 逐项确认

| # | 决策 | 结论（均按推荐项） | 冻结位置 |
|---|---|---|---|
| OD-1 | 后台子代理进程模型 | 按入口分策略：CLI/daemon/serve/ACP 进程内 `tokio::spawn`；需要退出存活/强隔离时显式选用 `task-run` v2；Desktop/WebUI 走 daemon/进程内，**禁止 `current_exe()` 假设**；不新增第三条通道 | [m0_rfc_d01](m0_rfc_d01_background_subagents.md) §1 |
| OD-2 | 后台遇 Ask 权限 | 有审批通道→转发宿主；无通道→工具立即失败并记录 `permission_denied`，绝不挂起、绝不自动允许；`pending_approval` 入事件流供查看，**不提供事后补批** | m0_rfc_d01 §1 |
| OD-3 | 受管 worktree 根目录 | **移出数据目录**，落平台状态目录（Windows `%LOCALAPPDATA%\dtcloud-code\worktrees\<id>`；Unix `$XDG_STATE_HOME/dtcloud-code/worktrees`）；`PROTECTED_BASENAMES` 判定不改、不开特例 | [m0_rfc_d02](m0_rfc_d02_worktree_isolation.md) §1 |
| OD-4 | `/rewind` 回退语义 | 显式确认后**原地截断 + 文件回退**，不做 fork；脏工作区冲突默认拒绝（`--force` 才继续）；`/resume <id>`、`/undo`、`/checkpoint` 语义不变 | [m0_rfc_d05](m0_rfc_d05_turn_journal_recovery.md) §1 |
| OD-5 | 插件产物范围 | 只支持**声明式**产物（hooks/commands/skills/MCP/权限声明，`plugin.toml` v2）；不引入插件内 JS/TSX 运行时，插件新工具一律走 MCP | [m0_rfc_d03](m0_rfc_d03_plugin_permission_trust.md) §2 |
| OD-6 | webhook automation 传输 | 独立 HMAC 路由 + 时间戳 + 常量时间比较 + 幂等 + 限流 + body cap；默认 loopback/私网监听，`--http` 显式启用才公网暴露；仅可触发预建 automation ID（事件白名单）；payload 按 untrusted provenance 包装 | 细节在 19.2 开工 RFC 冻结（d03 §前言已指向）；开发计划 §0.2 推荐项为工作默认 |

## 2. 调研增量小项采纳（2026-12-29 四路 OSS 调研，逐项已核实现状）

| # | 项 | 来源 | 核查结论 | 落点 |
|---|---|---|---|---|
| 1 | 超大工具结果分页读回 | Cline v4.1.27/29 | **已实现，销项**——`truncate_output_with_artifact` 截断落盘 + `read_file` 的 `artifact://` 白名单读回（offset/limit 翻页 + 12 KiB 预算），随 omp 收编批次落地（`crates/core/src/truncate.rs:68`、`crates/tool-builtin/src/read_file.rs:100-254`） | — |
| 2 | MCP 工具描述 Unicode tag 清洗（防提示注入） | goose v1.64.0 | 采纳，当前无实现（`crates/plugin` 无清洗逻辑） | 并入 18.3（约 2h） |
| 3 | policy 引擎线性时间化（防 ReDoS） | gemini-cli v0.70 | **核查后不适用**——`permission` 的匹配器是 `glob::Pattern`（policy.rs:236），非 regex 回溯引擎，无经典 ReDoS 面；19.1 设计时保持 glob 语义即可 | 19.1 设计注记 |
| 4 | MCP OAuth issuer/origin 一致性审计 + 并发 refresh 持久化 | gemini-cli v0.73 / OpenCode 2.2.7 | 采纳为**审计先行**——well-known 发现已按 RFC 8414 走 origin 级（mcp_oauth.rs:548-560）；并发 refresh 无锁、token 端点与 issuer 一致性校验需审计后按缺口修复 | 并入 18.3（6h） |
| 5 | 跨端/导入会话剥离工具审批状态 | goose v1.61.1 | 采纳为 17.x 会话可移植的设计要求（不做导入前剥离则拒绝导入） | 17.3a 设计输入 |
| 6 | ACP token_usage / subagent sessions / session rewind 协议元素 | Zed ACP v1.26→v2 Preview | 采纳为跟进项：15.1（S5 宿主联调）完成后按 v2 Preview 评估引入顺序，rewind/fork 与 OD-4 语义对齐 | 15.1 后评估 |

## 3. 对标对象集更新（随 2026-12-29 调研）

- **深度对标新增**：MiniMax minimax-code（PTC 默认化、SQLite 状态账本协调器）、herdr（Rust daemon 断连续跑 + 多 agent 并行）、Qwen Code（daemon + ACP + worktree 子代理）、Pi/pi-mono（含 Rust 分支 Oh My Pi）。
- **功能参考**：Crush（后台 subagents、ACP、MCP Channels 事件推送）、Kilo（一套 CLI 内核驱动三端）、Claude Code v2.1.358（水位基准）。
- **观察池**：Amp（Oracle 只读评审子代理 / Orbs 远程 worker）、cmux（SSH agent/崩溃恢复）、Codewhale（Agent Board 看板）、Kander（worktree + 独立 reviewer）。
- **停更不再作新特性来源**：Cline（被收购后托管收缩）、Continue、Aider、Roo——仅存量设计参考。
- **不跟**：OpenCode GUI 插件（Psychoscript/TSX 运行时，与 OD-5 冲突）、Codex 云线程/云插件、TSX 插件运行时。
- **教训复认**：Codex daemon 默认自启 + 自更新强杀进行中 turn 引发社区反弹——本仓 daemon 红线（opt-in、quiesce 更新）保持不动。
