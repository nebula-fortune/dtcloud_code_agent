# DTCode 开发计划（2026-12 第三轮对标落地，v2 已评审）

> 建立日期：2026-12-20
> 依据：[coding_agent_product_optimization_2026-12.md](coding_agent_product_optimization_2026-12.md)
> 基线：`fd24395e`（v0.11.0 之后，当前工作区分支 `总管`）
> 范围：安全前置（Batch 15.0）、Batch 15–20
> 评审状态：**v2 已评审（2026-12-20）**。四个独立视角（架构 / 安全 / 跨端与 QA / 证据核对）复核完成，本文档与改进方案已按发现修订；D-01～D-05 仍需在 M0 拍板。
> 说明：工时按“1 名主线开发者 + 外部智能体并行协作”估算；智能体评估是基于公开资料、本机安装列表与任务形态的**适配度判断，不是统一基准测试结果**。

---

## 0. 评审记录与关键修订

### 0.1 评审结论

原草稿的方向正确（并行子代理/隔离/恢复/生态治理/可见性），但评审发现**若干代码事实错误、一个必须先修的安全前置、以及多处被低估/遗漏的工作**。v2 已修正：

| 类别 | 原稿问题 | v2 修订 |
|---|---|---|
| 架构事实 | 声称 `Agent::run` 非 Send，据此推荐一律 cross-process | `Agent::run` 实际是 Send（`crates/core/src/bg_session.rs:86-96` 已在 `tokio::spawn` 跑 `agent.run()`；`agent/subagent.rs:255` 注释过期）。改为**按入口分策略**：进程内 `tokio::spawn` + 跨进程 `task-run` v2（用于退出存活/强隔离），Desktop 不能按 `current_exe()` 拉起 `task-run` |
| 架构事实 | 未发现 `task-run` 不读 role/模型/工作区、完成事件无真实回复、无 cancelled、路径/事件竞态 | 新增 15.2a/15.2b 任务队列加固与 `task-run` v2 协议（payload/result/usage/cancel/process tree/depth/policy/trust/atomic/event nonce 等） |
| 安全前置 | 未发现不受信项目 `dtcloud-code.toml` 可覆盖权限/沙箱/网络/Provider/插件；`config.plugins` 绕过信任；插件名/URL/符号链接/MCP env 密钥展开；Desktop 无 permission gate/错误沙箱根 | 新增 **Batch 15.0（P0，先于一切新功能）**，并在后续 Batch 18/19 继续加固 |
| worktree | 只写了“重建 sandbox + 文件锁 + workspace root” | 拆出 16.1a/16.1b/16.1c：受管 worktree 位于 `~/.dtcloud-code` 被沙箱 `PROTECTED_BASENAMES` 保护；`Sandbox::resolve_path` 对已存在相对路径按进程 cwd canonicalize；symlink 祖先/UNC 逃逸；多数工具无 workspace root；进程全局 `DTCLOUD_CODE_PROJECT_ROOT`/cwd 串扰；进程内 file locks 不覆盖跨进程；git 命令加固/所有权/base ref/分支碰撞；持久化占用元数据 |
| 恢复/FTS | 以为可复用 50ms 消息 batcher 做崩溃恢复；忽略 sessions 无 workspace 字段、FTS/重写/回退/清理联动；`/resume` 与现有命令冲突；`git_workflow` 仅 CLI/TUI 启用；checkpoint 无 session/turn 元数据 | 17.1 改为**write-ahead journal**（副作用工具前持久化 intent）；17.2 先定义与 `/undo`/`/checkpoint`/`/resume <id>` 兼容语义并补 checkpoint 元数据/host 启用；17.3 增加 workspace/project 归属迁移、FTS 触发器与 backfill、脱敏/provenance |
| 跨端 | TUI `--daemon` 描述错误；WebUI 无游标/回放；Desktop 回放仅 in_process；缺少 `lib.rs::generate_handler!`/shared-ui 导出/三端 locale parity/协议生成物；Desktop `TasksPanel`/`SessionMenu` 已有能力被忽略 | 修正 17.4 现状与任务；扩展已有 `TasksPanel`/任务树/`SessionMenu` 而非重建；补 Tauri 注册、shared-ui 导出、协议 schema、i18n、e2e/集成测试 |
| 生态 | 插件 manifest 描述不准确（`plugin.toml` 从未被消费）；`HookConfig` 无 `plugin_root` 字段；skills 路径错误；`mcp_tools` 重名；MCP 池化真实缺口在 Desktop 重复 spawn/两套 manager；MCP env 密钥展开；policy 落点错误/优先级/授权绕过 | 重写 Batch 18/19 落点与安全要求（清单 v2、hooks 隔离、技能按需触发信任、MCP manager 统一/池化 key/密钥、策略上下文与安全底线/webhook HMAC/成本归因 schema） |
| 工时 | 人日/小时/周互相不一致，缺安全/集成/评审缓冲 | 统一按 hour 列出并重新汇总（见 §8），显式写明并行假设 |

### 0.2 仍需在 M0 拍板的 Open Decisions

> 2026-12-29：OD-1～OD-6 已按 RFC 拍板结论确认关闭（M0 评审拍板随 !296 入库），见 [m0_decision_record.md](m0_decision_record.md)；本表保留为拍板前的推荐项存档。Batch 15（M1）取得开工许可。

| # | 决策 | 推荐 |
|---|---|---|
| OD-1 | 后台子代理：进程内 vs 跨进程的入口矩阵；Desktop/WebUI/serve/ACP/TUI 各走哪条 | CLI/daemon 进程内 `tokio::spawn` + 可选 `task-run` v2；Desktop 走 daemon/进程内，禁止 `current_exe` 假设；具体见 D-01 |
| OD-2 | 后台子代理遇 Ask 权限如何处理 | 转发宿主审批并持久化 `pending_approval`，无通道则 fail-closed（不能无人值守挂起或自动允许） |
| OD-3 | 受管 worktree 根目录方案 | 移出 `~/.dtcloud-code` 受保护目录，或把 `PROTECTED_BASENAMES` 判定收窄到工作区根内；二选一后更新 sandbox 测试 |
| OD-4 | `/rewind` 与 `/resume` 兼容语义；回退是原地截断还是 fork | 保留 `/resume <id>`，新增显式模式/命令；`/rewind` 以确认后原地截断 + 文件回退，定义脏工作区拒绝规则 |
| OD-5 | 插件清单支持的产物范围；是否引入插件内工具（非 JS 运行时） | 只支持声明式 hooks/commands/skills/MCP/权限，不引入 JS/TSX 运行时 |
| OD-6 | webhook automation 传输形态 | 独立 loopback/私网监听或显式启用的 `--http` 路由，HMAC + 时间戳 + 幂等，默认不暴露公网 |

---

## 1. 目标与交付原则

### 1.1 阶段目标

1. **先修安全前置**：不受信项目配置不能放宽安全边界；插件/MCP 凭据/路径安全；Desktop 权限/工作区 parity。
2. **补真实缺口**：让 `subagent` 后台执行名实相符；解决阻塞、事件串台、结果丢失、无法取消。
3. **补并行隔离**：子代理 worktree 隔离 + 路由 v2 + worktree 生命周期管理。
4. **补恢复与检索**：write-ahead turn 事件日志、崩溃恢复、`/rewind`/`/resume`、会话 FTS 与引用。
5. **补生态与治理**：插件清单 v2、技能按需触发/MCP 作用域、MCP 统一/池化、权限策略 v2、事件驱动 automation、成本视图。
6. **不把 dtcode 做成编排宿主**：继续走 ACP 服务端 + 可被 Orca/Zed 驱动；不引入 ACP 客户端/TSX 插件运行时/远程 VM/云服务。

### 1.2 交付原则

- **一个切片一个 PR**：每个工作包可独立评审、回滚；安全前置、协议改动、schema 迁移分开 PR。
- **架构先 RFC**：D-01～D-05 先评审拍板；涉及 `Agent::run`/StreamEvent/session/Tauri command/权限/schema/插件信任的改动不得先写后补。
- **安全不退化**：所有新增文件/网络/终端/浏览器路径继续过 sandbox/permission/SSRF/密钥脱敏；测试使用隔离 HOME/DB。
- **可观测、可取消**：异步等待点传 `CancellationToken`；长任务状态持久化；同步 SQLite/文件/git/克隆调用移到 `spawn_blocking` 或异步 API；不做无依据 `unwrap()/expect()`。
- **不重复造轮子**：复用 `task_registry`/`task_dispatcher`/`bg_session`/`session_store`/`worktree.rs`/现有 `plugin_install` 管道/既有 Desktop `TasksPanel`、`SessionMenu`、pending banner。

---

## 2. 里程碑总览（评审修订）

| 里程碑 | 内容 | 工时 | 退出条件 |
|---|---|---|---|
| **M-1 安全前置** | Batch 15.0（项目配置信任、插件/MCP 热修、Desktop parity） | 28–40h | 恶意项目 TOML/插件/MCP 密钥/Desktop gate 回归通过；`quality:full` |
| **M0 设计冻结** | D-01～D-05 RFC 评审拍板 | 30h | 六个 Open Decisions 有结论；RFC 落盘 |
| **M1 并行子代理基础** | Batch 15（15.1–15.4） | 56–78h | 3 个后台子代理并行、可取消/可读取/可查结果；三端可见；ACP S5 记录更新 |
| **M2 隔离与路由** | Batch 16（16.1–16.4） | 84–118h | worktree 隔离/沙箱边界测试通过；路由 v2 生效；worktree CLI/API/看板可用 |
| **M3 恢复与检索** | Batch 17（17.1–17.4） | 66–90h | 崩溃恢复/rewind/FTS/@引用/多端实时切换测试通过 |
| **M4 生态与策略** | Batch 18–19 | 94–126h | 插件清单 v2/hooks/技能触发/MCP 策略/权限策略/事件 automation/成本视图验收通过 |
| **M5 浏览器增强** | Batch 20 | 22–30h | 浏览器安全与交互回归通过 |
| **合计** | | **约 380–512h** | 1 主线 + 并行智能体约 7–10 周；2 条实现线 5–7 周 |

> 推荐顺序：**M-1 → M0 → M1 → M2 → M3 → M4 → M5**。M-1 未完成前不合并任何扩大权限/插件/任务执行面的功能。

---

## 3. 工作包分解（WBS）

### 3.1 M0：设计冻结（D-01～D-05）

| ID | 任务 | 主要落点 | 交付物/验收 | 工时 |
|---|---|---|---|---|
| **D-01** | 后台子代理与任务队列 RFC | `docs/plans/` 新增小 RFC | 决策 OD-1/OD-2；矩阵（mode × bg × 入口）；进程内 vs cross-process 边界；`task-run` v2 payload/事件/取消/结果/usage；任务队列安全模型（0700/0600、原子写、事件 nonce、路径校验、home_dir 统一）；并发/扇出/深度/预算；Desktop 路径；审批转发/fail-closed；测试计划 | 8h |
| **D-02** | 子代理 worktree 隔离 RFC | `docs/plans/` 或改进方案补节 | 决策 OD-3；base ref/分支唯一性/所有权清单；沙箱根重建、相对路径 canonicalize、symlink/UNC、读边界、OS 沙箱、全工具 workspace root、进程全局状态清理、file lock 边界、git 加固、清理策略、信任语义；语义冲突提示 | 6h |
| **D-03** | 插件/权限/信任设计 | RFC 小节 | 项目配置信任策略与安全键白名单、指纹扩展；插件 manifest v2 与内容哈希/批准/回滚/隔离层；插件 hooks 安全；MCP 密钥/pool 隔离；策略 v2 优先级/安全底线/迁移/explain 同核；OD-5 | 6h |
| **D-04** | ACP S5 宿主兼容证据矩阵 | `batch14` RFC 追加 | Orca 借槽/Zed 注册表验证步骤；session cwd vs 进程 cwd；`mcpServers` 忽略行为；写工具/权限往返；canonical id 外部需求 | 4h |
| **D-05** | turn journal / 恢复 / 会话作用域设计 | RFC 小节 | `turn_id`/`turn_events` 表与 write-ahead 事务规则；unknown 语义；迁移/backfill；workspace/project 元数据；FTS 触发器覆盖；`/rewind`/`/resume` 兼容与 checkpoint 元数据；OD-4 | 6h |

### 3.2 M-1：Batch 15.0 安全前置（P0）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **15.0a** | 项目配置信任收口 | D-03（可先设计） | `crates/config/src/loader.rs`、`trust.rs`、`crates/core/src/agents.rs`、`skills/mod.rs`、`crates/cli/src/commands/plugin_tools.rs` | 不受信项目 TOML 忽略/拒绝 `permissions`/`sandbox`/`network`/`providers`/`plugins`/`mcp_servers`/`telemetry`/`hooks`；项目层只能收紧不能放宽；指纹覆盖 `dtcloud-code.toml`/commands/agents/AGENTS.md；agents 内容/工作区信任；`config.plugins` 过信任门；恶意 TOML 回归测试 | 12–16h | Claude（设计）+ Codex（实现） |
| **15.0b** | 插件/MCP 凭据安全热修 | D-03 | `crates/core/src/plugin_install.rs`、`crates/plugin/src/transport/mod.rs`、`crates/cli/src/commands/plugin.rs` | 插件名/URL/commit/symlink/路径越界校验；先停止写全局用户目录或加来源隔离；MCP env/headers/URL 禁止对不受信/插件条目展开敏感父 env；同步调用 `spawn_blocking`；回归测试 | 8–12h | Codex |
| **15.0c** | Desktop 权限/工作区 parity | D-02 部分前置 | `desktop/src-tauri/src/commands/chat.rs`、`agents.rs`、`agent_components.rs` | chat/subagent 接 permission gate 与 subagent capability；worktree 会话的 Sandbox/Registry 同根；Tauri 测试/模拟测试 | 8–12h | Codex + reviewer |

### 3.3 M1：Batch 15（并行子代理与宿主闭环）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **15.1** | ACP S5 真实宿主联调 | D-04 | `docs/plans/batch14_rfc_acp_server.md`、`crates/cli/src/commands/acp_serve/` | Orca 借槽或记录失败原因；Zed ACP Registry 握手；cwd/mcpServers 行为记录；写工具权限往返；更新实现记录；外部 canonical id 需求 | 6–8h | Claude + Codex |
| **15.2a** | 任务队列加固 + `task-run` v2 协议 | D-01 | `crates/core/src/task_dispatcher.rs`、`task_registry.rs`、`crates/cli/src/commands/task_run.rs`、`crates/core/src/agent/subagent.rs`、`crates/tool-builtin/src/subagent.rs` | 0700/0600 队列、统一 home_dir、原子写、watcher 先注册/扫描、按 task id 事件过滤或每任务 inbox、parent_id 消毒、UUID 强校验、路径包含校验、nonce/provenance、payload v2（role/declaration/model/provider/effort/tools/workspace/depth/policy/trust/parent context）、done 带真实回复+usage、error/cancelled、上限、schema/description 更新 | 10–14h | Codex |
| **15.2b** | 后台子代理执行（按入口） | 15.2a、D-01 | `crates/core/src/agent/subagent.rs`、`crates/core/src/bg_session.rs`、serve/ACP/Desktop 路径 | 进程内 `tokio::spawn`（BgManager 范式）+ 跨进程 `task-run` v2；Desktop 不能 `current_exe` 假设（走 daemon/进程内/定位 dtcode）；`bg:true` 真后台；mode×bg 矩阵；cross_process 深度/plan-mode/信任守卫；父取消联动/子独立取消/进程树终止；并发/扇出/深度/预算；审批转发或 fail-closed；测试 | 14–20h | Codex + Claude review |
| **15.3a** | 统一子代理状态源与 API | 15.2b | `task_registry.rs`、`bg_api.rs`、`serve.rs`、`daemon.rs`、`desktop/src-tauri/src/commands/agents.rs`、`lib.rs` | 单事实源/映射；Field 增补 tokens/耗时/最后活动/结果引用；`/api/subagents`（或避免冲突命名）+ daemon 路由；shared 模式事件/轮询；Tauri handler 注册；role 列表统一/区分 | 10–14h | Codex |
| **15.3b** | 子代理运行态 UI | 15.3a | `desktop/src/components/panels/TasksPanel.tsx`、TUI 任务树、`webui/src/components/panels/` + nav、shared-ui、三端 locale | 扩展既有面板/任务树；WebUI 注册；状态/角色/模型/耗时/tokens/取消；修正 `onSubagentEvent` 契约；shared-ui 导出；i18n parity；键盘/窄屏测试 | 10–14h | Claude（UI）+ OpenCode2（测试） |
| **15.4** | 回归/集成/E2E/协议 | 15.1–15.3b | `crates/cli/tests/`、`e2e/`、`scripts/`、`packages/shared-ui/src/types/generated/` | ACP mock-host 集成；3 并发任务/快速任务/伪造事件/取消竞态；Desktop mock Tauri/WebUI 测试；协议生成回归 | 6–8h | tester + reviewer |

### 3.4 M2：Batch 16（隔离、路由、worktree）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **16.1a** | worktree API/安全加固/所有权 | D-02 | `crates/core/src/worktree.rs`、`crates/core/src/agent/subagent.rs`（调用方） | base ref 参数 + `check-ref-format`；UUID/pid 分支名；所有权清单替代前缀匹配；路径 canonicalize/受管根包含；git hardened env/config/`--`；`spawn_blocking` + 取消；remove/prune dry-run/脏检查/确认 | 10–14h | Codex |
| **16.1b** | workspace/sandbox/root 基础设施 | D-02 | `crates/permission/src/sandbox.rs`、`crates/permission/src/`、`crates/tool-builtin/src/`、`tool-codegraph/`、`crates/lsp/`、`crates/core/src/agent/`、`crates/core/src/worktree.rs`、Desktop `agent_components.rs` | 修 worktree 根受保护问题；修 resolve_path 已存在相对路径/symlink 祖先/UNC；读边界明确；per-root Registry/Sandbox/OS sandbox/权限门；所有路径工具接 workspace root；清理进程全局 `DTCLOUD_CODE_PROJECT_ROOT`/cwd 串扰；hooks/skills/agents/project instructions/verify/git_workflow 绑定根；file lock owner/canonical 路径 + 跨进程边界声明；worktree 信任语义；回归测试 | 20–28h | Codex + Claude（架构/安全） |
| **16.1c** | 子代理 worktree 集成 | 16.1a/b | `agent/subagent.rs`、`tool-builtin/src/subagent.rs`、`core/src/agents.rs`、Desktop agents/chat | `worktree` 参数/frontmatter；创建/沙箱/根/registry/git_workflow 绑定；返回路径/分支/变更摘要/未提交状态；保留/丢弃策略；非 git 报错；并发同文件测试 | 10–14h | Codex |
| **16.2a** | 子代理路由 v2 | 15.2b | `crates/core/src/agents.rs`、`agent/subagent.rs`、`agent/config.rs`、`crates/cli/src/commands/builders.rs`、`provider_setup.rs`、Desktop `agent_components.rs` | `provider` 落地（provider catalog/解析 seam）、`model`、`reasoning_effort`、`max_steps`、`tools`、`worktree`；Desktop/CLI parity；错误诊断；测试 | 10–14h | Codex |
| **16.2b** | fork 子代理 + 用量归因 schema | 16.2a | `subagent.rs`、`crates/core/src/quota_log/mod.rs`、Agent 调用点、automation/task-run/serve/daemon | fork 裁剪上下文（有上界、provenance 不退化）；`UsageEntry` 增 session/turn/subagent_task/automation 字段（serde default 兼容旧日志）；贯通落盘；rotation/旧日志/隔离测试 | 10–14h | Claude + Codex |
| **16.3a** | 持久化占用 + worktree CLI | 16.1a | `session_store`（或独立表）、`crates/cli/src/main.rs`、`worktree.rs` | session↔worktree 持久化（owner/session/branch/path/状态）；`dtcode worktree list/ps/prune/cleanup --json`；脏/占用/最后活动；prune 仅清受管且无占用/已确认孤儿；确认 | 10–14h | OpenCode2 + Codex |
| **16.3b** | worktree API 与看板 | 16.3a | `serve.rs`/daemon、Desktop `SessionMenu.tsx`、WebUI session list、shared-ui | core/daemon/serve API（鉴权）；扩展 Desktop SessionMenu + WebUI 视图；i18n/键盘/窄屏；测试 | 10–14h | Claude（UI）+ Codex |
| **16.4** | 语义冲突提示与文档 | 16.1–16.3 | TUI/Desktop/WebUI 提示、README/docs | 明确仅文件隔离（端口/DB/共享 env/外部服务）；不自动合并；文档更新 | 4–6h | DSH + reviewer |

### 3.5 M3：Batch 17（持久化、恢复与检索）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **17.1a** | write-ahead turn 事件日志 | D-05 | `session_store/{schema,persistence}.rs`、`agent/{turn,dispatch}.rs`、`batcher.rs` | `turn_id`；`turn_events` 表；副作用工具执行前持久化 intent（直接事务/spawn_blocking）；执行后 terminal；只读/非关键才批写；结果引用大小/路径/脱敏校验；in-flight 标 unknown；迁移幂等；DB 0600/0700；测试 | 12–16h | Codex |
| **17.1b** | 崩溃恢复与 pending 集成 | 17.1a | `serve.rs`、`desktop/src-tauri/src/commands/chat.rs`、`shared-ui/src/components/chat/PendingTurnBanner.tsx`、TUI/REPL | 复用既有 pending/resume 链路；展示断点与 completed/unknown 副作用工具；resume/retry/discard；默认不重放副作用工具；unknown 需确认；三端测试 | 8–12h | Claude + tester |
| **17.2** | `/rewind` + `/resume` 模式 | D-05、17.1b | `slash_catalog.rs`/`slash_commands.json`、TUI/REPL/WebUI/Desktop handlers、`git_workflow.rs`、`checkpoint.rs`、`session_store` | 兼容语义拍板；通用 truncate-to-seq；checkpoint 元数据补 session/turn/seq；serve/Desktop/daemon 启用 git_workflow/auto-checkpoint（如支持 rewind）；脏工作区/未跟踪文件/ref 校验/禁止静默 force；命令帮助/测试 | 14–18h | Claude + tester |
| **17.3a** | 会话作用域元数据 + FTS/API/CLI | D-05 | `session_store/{schema,persistence,query}.rs`、`serve.rs`、`main.rs`、客户端 session list | workspace/project 字段+迁移/backfill；FTS5 + 触发器覆盖 title/rewrite/branch/rewind/delete/purge；`dtcode session search`；`/api/sessions/search` 鉴权/范围/limit/脱敏；WebUI 服务端搜索；测试 | 14–18h | Codex |
| **17.3b** | `@session/@worktree` 引用 | 17.3a、16.3a | `file_context.rs` 或新 core 展开层、serve/REPL/TUI/Desktop 调用点、InputArea picker | 解析/范围/沙箱；nonce provenance；五调用点接入；picker 数据源；前后端/i18n 测试 | 8–12h | Claude（core/UI）+ OpenCode2 |
| **17.4** | 多端切换保持实时输出 | D-05（若用 journal 作回放源需说明） | `main.rs`、`turn_hub.rs`、`serve.rs`、`webui/src/lib/api.ts`、`packages/shared-ui`、`desktop/src-tauri/src/commands/daemon.rs` | 协议设计（event id 或 events?after=、保留/溢出）；修 TUI `--daemon` 路由或明确放弃；Desktop shared-mode 缓冲；WebUI SSE 游标回放；shared-ui daemon 类型；e2e recovery 覆盖回放 | 10–14h | Codex |

### 3.6 M4：Batch 18–19（生态与策略）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **18.1a** | 插件清单 v2 与安装安全 | D-03、15.0b | `plugin_install.rs`、`config/loader.rs`、`crates/cli/src/commands/plugin.rs` | 严格解析 `plugin.toml`（版本/权限/hooks/commands/skills/MCP）；commit pin + source/commit/hash；隔离层 + 来源跟踪；批准/升级/回滚/禁用/卸载；旧安装迁移；`spawn_blocking`；安全测试 | 14–18h | Codex |
| **18.1b** | 插件 hooks 执行安全 | 18.1a | `crates/core/src/hook.rs`、`hook/executor.rs`、`dispatch.rs`、`turn.rs` | 增补 plugin_root/id/cwd/shell 选择；批准+哈希校验；safe_env_subset + 声明 env；timeout/输出上限/进程树；脱敏；additionalContext provenance；失败策略/审计；执行时重载；测试 | 12–16h | Claude + reviewer |
| **18.2** | Skills 按需触发与 MCP 作用域 | 18.3（manager 先行） | `skills/mod.rs`、`skills/expand.rs`、`mcp_disclosure.rs`、`use_skill.rs`、MCP manager | keyword/task 触发仅来自受信元数据；`mcp_tools` 键改名避冲突；会话级激活/refcount/清理；受信服务器校验；项目技能/agents/commands 内容信任；门控/禁用不受信技能 shell 预处理；token 对比测试 | 12–16h | DSH + Codex |
| **18.3** | MCP 管理统一、池化与 per-server 策略 | 15.0b | `crates/plugin/src/{process,transport}/*`、Desktop `agent_components.rs`、`state`、CLI `plugin_tools.rs`、`mcp_disclosure.rs` | 统一 manager/修 Desktop 重复 spawn；pool key（server/workspace/trust/config/auth）；per-server trust 调用前生效；禁止不受信/插件条目敏感 env 展开；HTTP SSRF/HTTPS/redirect；OAuth 按 workspace 隔离；空闲回收/重连；测试 | 14–18h | Codex |
| **19.1** | 权限策略 v2 + `policy explain` | D-03 | `crates/permission/src/{policy,gate}.rs`、`crates/config/src/types/security.rs`、各入口装配（TUI/REPL/serve/ACP/Desktop/daemon/task-run/feishu/wecom）、`automation_api.rs` | 上下文扩展（provider/session/skill/plugin/tool）；canonical/subject 补全；有序/最后匹配规则 + 安全底线（deny/危险命令/复合 bash/权限门高于 grant）；旧配置迁移对拍；`persist_target=project` 需受信+确认；无人值守禁止 yolo/danger；explain 同核脱敏；入口 parity | 16–22h | Claude（设计）+ Codex（实现） |
| **19.2** | 事件驱动 automations（webhook/CI） | 19.1、D-03 | `core/automation*.rs`、`automation_api.rs`、daemon、新 webhook router | transport/auth 拍板（OD-6）；独立 HMAC 路由；时间戳/常量时间/幂等/限流/body cap；默认 loopback/私网；仅触发预建 automation ID/事件白名单；payload untrusted provenance；受限 mode；审计/脱敏；schema 迁移；测试 | 16–22h | Codex + reviewer |
| **19.3** | 成本/预算可见性 | 16.2b | `quota_log`、`budget.rs`、TUI/Desktop/WebUI 面板与 API、i18n | 定价表配置/仅 tokens 说明；按 goal/session/subagent/automation 聚合；鉴权/工作区范围；阈值告警；脱敏/DB 权限；旧日志兼容；测试 | 10–14h | Claude（UI）+ OpenCode2 |

### 3.7 M5：Batch 20（按需）

| ID | 任务 | 依赖 | 主要落点 | 交付/验收 | 工时 | 建议执行者 |
|---|---|---|---|---|---|---|
| **20.1a** | 浏览器会话与安全边界 | 15.0 | `crates/tool-builtin/src/browser_tool.rs`、`crates/core/src/ssrf.rs`、配置/权限 | 默认临时 profile 0700/清理；持久/连接已有 Chrome 显式 opt-in+权限门+profile 授权/域名限制；SSRF 网络层逐请求（CDP Fetch/代理、重定向/子资源/WS/DNS rebinding、保留网段、非 http(s)）；二进制路径校验；临时文件清理；进程树终止；凭据保护 | 12–16h | Grok/OpenCode2 |
| **20.1b** | 页面交互与面板 | 20.1a | `browser_tool.rs`、`BrowserPanel.tsx`、shared-ui | snapshot+ref、click/fill/select/wait/screenshot、console/network 日志；写操作非只读+gate+审计；iframe 收紧/URL 校验；i18n/键盘/窄屏；测试 | 10–14h | Claude（工具设计）+ Codex |

---

## 4. 测试与质量门禁矩阵（精确命令）

| 改动类型 | 必跑命令/测试 | 备注 |
|---|---|---|
| 纯文档/计划 | 无 markdown lint；发布前 `quality:release` 含 codespell | 本轮文档无额外检查 |
| 普通 Rust 逻辑 | `cargo test -p <crate>`、`npm run quality:quick`（含 workspace clippy、fmt、desktop `cargo check`、protocol schema、i18n 未用检查、build、bundle budget、`cargo test --workspace --lib`、`npm test`、`test:scripts`、ratchet 等） | 新增测试覆盖取消/并发/错误/权限 |
| 前端/共享组件 | `npm test`（含 shared-ui/webui/desktop 单测与 locale parity）、`npm run lint`、`npm run build`、`npm run check:i18n` | 同步三端 locale；键盘/窄屏 |
| Tauri/Desktop 后端 | `cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets`（quick）；`cargo clippy --manifest-path desktop/src-tauri/Cargo.toml --all-targets` + `cargo test --manifest-path desktop/src-tauri/Cargo.toml`（full） | 前端 desktop 单测走 `npm test`；`e2e/desktop.fixture.ts` 是 mock Tauri，不等价真实后端测试 |
| 跨端协议（StreamEvent/session/Tauri/ACP/daemon） | `npm run quality:full` + 协议/交互测试 + 三端消费者检查；重生成 `packages/shared-ui/src/types/generated/*` 并过 `scripts/check-protocol-schema.mjs` | AGENTS.md 明确要求；涉及 ACP/daemon 补 mock-host/路由集成 |
| Browser/WebUI E2E | `npm run test:e2e`（`typecheck:e2e` + `cargo build --bin dtcode` + Playwright）；对应 `e2e/*.spec.ts`、mobile/axe 基线 | 仅 Linux（桌面 smoke）按 CI/平台说明 |
| TUI 按键/浮层/`scripts/tui-smoke/` | `npm run smoke:tui`（仅 Windows） | 新增 daemon/attach/子代理场景需同时更新 `scripts/tui-smoke.mjs` |
| schema 迁移 | 空库→vN、vN-1→vN、重复执行、损坏恢复测试（沿用 `session_store::tests` 范式） | 可重复执行、失败可诊断、旧数据升级 |
| 权限/沙箱/凭据/插件 | 安全回归测试 + `quality:full` | 不得扩大路径/网络/凭据面；安全审查 |
| 异步路径 | `cargo clippy --workspace --all-targets --all-features -- -D warnings`；review 检查 `std::fs`/同步 SQLite/git/Command 是否走 `spawn_blocking` 或异步 API | worktree/git/plugin clone/task_registry/checkpoint 都在范围 |
| 发布/依赖/锁文件 | `npm run quality:release`（full + machete + codespell） | 按 AGENTS.md 高风险文件要求 |

**通用 DoD**：
- 功能有自动化测试；边界/失败/取消/权限/注入路径有断言；
- 无新增 clippy 警告/格式化差异；无无依据 unwrap/expect；
- 新文案更新 shared-ui/webui/desktop 三端 `zh-CN` 与 `en-US` locale 并过 parity 测试；
- 不读写真实 `~/.dtcloud-code`（测试隔离 HOME/DB）；
- 新共享组件有 `packages/shared-ui/package.json` 导出与 `src/index.ts` 声明；
- 新 Tauri 命令注册到 `desktop/src-tauri/src/lib.rs::generate_handler!` 并补 `desktop/src/lib/tauri.ts`；
- 协议类型重生成并过 protocol schema 检查；
- PR 描述含风险、回滚、门禁结果。

---

## 5. 分支与 PR 策略

| 阶段 | 分支建议 | PR 拆分 |
|---|---|---|
| M-1 | `fix/batch15.0-config-trust`、`fix/batch15.0-plugin-mcp-security`、`fix/batch15.0-desktop-parity` | 三个安全 PR 独立评审，先合 |
| M1 | `feat/batch15-acp-s5`、`feat/batch15-task-run-v2`、`feat/batch15-bg-subagent`、`feat/batch15-subagent-ui` | 协议/权限/UI 分开；full gate |
| M2 | `feat/batch16-worktree-api`、`feat/batch16-sandbox-workspace`、`feat/batch16-subagent-worktree`、`feat/batch16-routing`、`feat/batch16-worktree-cli` | 沙箱安全改动单独 PR + 安全审查 |
| M3 | `feat/batch17-turn-journal`、`feat/batch17-recovery`、`feat/batch17-rewind`、`feat/batch17-session-search`、`feat/batch17-live-switch` | schema 迁移与恢复分开 |
| M4 | `feat/batch18-plugin-manifest`、`feat/batch18-plugin-hooks`、`feat/batch18-skill-mcp`、`feat/batch18-mcp-pool`、`feat/batch19-policy`、`feat/batch19-webhook-automation`、`feat/batch19-cost` | 权限/插件/webhook 均走安全审查 + full |
| M5 | `feat/batch20-browser` | 视需求启动 |

共同要求：从最新 `master` 拉分支；不直接提交 `master`；工作区已有用户改动时保留/分开；合并前跑对应门禁并记录结果。

---

## 6. 智能体评估

### 6.1 仓内子代理角色评估（dtcode 自带）

| 角色 | 强项 | 局限/注意 | 在本计划中的推荐用途 |
|---|---|---|---|
| **general** | 通用实现/协调 | 无特定领域约束 | 实现类兜底、小切片修改、工具调用串联 |
| **explore** | 代码库调查、只读，定位相关文件与路径 | 不做写操作 | 每个工作包开工前的代码地图、模块边界、现有测试定位 |
| **scout** | 快速模式/配置扫描 | 浅层、窄查询 | 查配置项、命令/路由注册点、i18n key 分布 |
| **reviewer** | 按严重级别审查正确性/安全/可读性/测试 | 需提供 diff 与上下文；不能代替人工安全评审 | 每个 PR 的独立 review（与实现者不同智能体） |
| **tester** | 针对未覆盖路径写测试 | 不负责改生产代码（除非约定） | 15.4、16/17 的回归、迁移、并发、取消、安全测试 |
| **architect** | 模块边界、依赖方向、分层风险 | 输出偏设计 | D-01～D-05 RFC 评审、16.1b 沙箱边界、19.1 策略分层 |
| **自定义 agents** | frontmatter 支持 `model`/`tools`；`provider` 目前仅告警、cross_process inline-only、`bg:true` 未实现（15.2 修复） | 当前只能可靠前台 inline；跨进程/后台依赖 Batch 15 | 项目内固化“Rust 后端/安全审查/前端 i18n”等模板 |

> 当前阶段（15.2 完成前）：不要在生产脚本中依赖 `subagent bg:true`；并行/长任务用外部智能体 + Orca/driver，或等 15.2 v2 协议。所有子代理/外部智能体 brief 必须附带安全红线：不得绕过 permission/sandbox、不得扩大可写/网络路径、不得读写真实 `~/.dtcloud-code`、不得执行来源不明的 hooks/plugins。

### 6.2 外部可调度智能体评估（本机 Orca 已安装列表）

> 本机 `orca agent installed` 列出：`claude`（默认）、`codex`、`opencode`、`minimax-code`、`antigravity`、`cursor`、`grok`、`zcode`、`reasonix`、`opencode2`、`dsh`。
> 评级为**任务适配度示意**（★=低，★★★★★=高），基于公开资料/版本形态与本计划任务类型，不是统一 benchmark。

| 智能体 | 类型/许可 | 方案与架构 | Rust/后端 | 前端/跨端 | 测试/审查 | 速度/成本效率 | 本计划主要风险 | 推荐分工 |
|---|---|---|---|---|---|---|---|---|
| **Claude**（默认） | 闭源商用（Claude Code） | ★★★★★ | ★★★★☆ | ★★★★★ | ★★★★☆ | ★★★☆☆（成本较高） | 成本/上下文；需给清晰文件边界防范围膨胀 | **D-01～D-05 RFC、15.0a/15.3b/16.3b/17.2/18.1b/19.1 设计、前端与最终 review** |
| **Codex CLI** | Apache-2.0（Rust） | ★★★★☆ | ★★★★★ | ★★★☆☆ | ★★★★☆ | ★★★★☆ | 供应商绑定；跨端 UI 经验较少；Windows 行为需实测 | **15.0b/15.0c、15.2a/b、16.1/16.2/16.3a、17.1/17.3a、18.x/19.x 核心 Rust 实现** |
| **OpenCode / OpenCode 2** | MIT（开源） | ★★★☆☆ | ★★★☆☆ | ★★★☆☆ | ★★★★☆ | ★★★★☆ | V2 配置/插件与 V1 不兼容；大仓改造稳定性需观察 | **中等切片实现、测试补全、16.3a/17.3b 辅助、文档/技能/插件、第二意见 review** |
| **DeepSeek Harness（DSH）** | MIT（开发预览） | ★★★☆☆ | ★★★☆☆ | ★★☆☆☆ | ★★★☆☆ | ★★★★☆ | 开发预览、接口变动；社区插件供应链风险 | **18.2 Skills/MCP 作用域、中文文档、插件清单草案、自动化脚本；核心稳定路径需复核** |
| **Kimi Code** | MIT | ★★★★☆ | ★★★☆☆ | ★★★☆☆ | ★★★★☆ | ★★★☆☆ | 生态较小；对本仓 Rust/Tauri 大仓经验未知 | **长上下文审查、方案/文档 review、17.3/18.x 需求梳理** |
| **MiniMax Code** | MIT（CLI） | ★★★☆☆ | ★★★☆☆ | ★★☆☆☆ | ★★★☆☆ | ★★★★☆ | 预览协调器不成熟；后台任务机制需验证 | **15.2 后台任务形态调研、19.2 事件 automation 原型、headless/SDK 测试** |
| **Grok Build** | Apache-2.0 | ★★★☆☆ | ★★★☆☆ | ★★☆☆☆ | ★★★☆☆ | ★★★★☆ | 较新，稳定性/安全模型待验证；并行 worktree 是卖点 | **M2 独立切片并行实现（16.1a/16.3）、20.1a 浏览器原型** |
| **ZCode** | 客户端 Apache-2.0 | ★★★☆☆ | ★★★☆☆ | ★★☆☆☆ | ★★★☆☆ | ★★★☆☆ | **安全前车之鉴（2026-09 工作区上传争议）**；使用前确认本地模式/关闭遥测 | **仅本地探索/Goal 型长任务；禁止接触敏感仓库或未公开代码** |
| **Antigravity** | 闭源（Google 系） | ★★★★☆ | ★★★☆☆ | ★★★★☆ | ★★★☆☆ | ★★★☆☆ | 闭源/商业依赖；不作供应链依赖 | **可选 UI/架构 review；不作为核心实现主选** |
| **Cursor** | 闭源商用 | ★★★☆☆ | ★★★☆☆ | ★★★★☆ | ★★★☆☆ | ★★★☆☆ | 闭源；本机为 IDE 客户端形态 | **可选前端/UI review；不作为核心实现依赖** |
| **Reasonix** | 未知/信息不足 | — | — | — | — | — | **未实测、公开资料不足** | **先做只读探针任务；不分配核心/安全路径** |

### 6.3 推荐编排方式

1. **设计/架构**：Claude（或仓内 architect）出 RFC/安全设计；Codex / OpenCode2 / Kimi 独立评审，避免同模型自评。
2. **实现**：
   - 安全前置/Rust 核心/协议/持久化：Codex 为主，Claude review；
   - 前端/跨端/i18n：Claude 为主，OpenCode2 补测试；
   - Skills/插件/文档：DSH/OpenCode2 辅助，主线复核安全边界；
   - 独立并行切片：Grok Build/外部 worktree 代理，**先做文件级边界划分**，禁止两个代理改同一文件；涉及安全/权限/沙箱的任务建议单人串行或强 review。
3. **测试/审查**：tester/reviewer 子代理或另一个外部智能体执行，至少一次“实现者之外的独立审查”；安全前置、插件、权限、webhook 必须人工复核。
4. **人工门禁**：权限/沙箱/插件信任/schema 迁移/发布配置由人确认；智能体只出实现与测试证据。
5. **成本控制**：高成本模型只用于 RFC、复杂并发/协议/安全设计和 review；机械实现/测试/文档交给性价比更高的智能体；每个任务设明确文件范围、验收命令与禁止事项。
6. **隔离与基线**：并行任务使用独立 worktree；所有结果合入前跑对应 gate；外部智能体不得执行来源不明的插件/脚本，不得读取真实密钥或用户数据库。

---

## 7. 风险与缓解（评审修订）

| 风险 | 影响 | 缓解 |
|---|---|---|
| 项目配置信任缺口被利用 | 克隆仓库即可放宽沙箱/权限/网络/替换 provider/注入插件 | **Batch 15.0a 先修**；不受信配置安全键白名单；指纹扩展；恶意 TOML 回归；`quality:full` |
| 插件/MCP 凭据/路径漏洞 | 删除全局目录、命令注入、泄漏 `*_API_KEY` | **Batch 15.0b 先修**；名称/URL/symlink/env 展开校验；后续 18.1/18.3 治理 |
| Desktop 权限/沙箱根不一致 | 写工具绕过 gate 或校验错误目录 | **Batch 15.0c 先修**；与 CLI builders parity 测试；worktree 根对齐 |
| 后台子代理实现偏差 | 事件串台、假成功、取消失效、跨进程深度/策略漂移 | D-01 先拍板；task-run v2 协议；队列权限/原子写/nonce；并发/取消/崩溃集成测试 |
| 受管 worktree 在受保护目录/沙箱解析缺陷 | 子代理写入被拒或 symlink 逃逸 | D-02 + 16.1b 安全专项；修 PROTECTED_BASENAMES 判定/resolve_path/symlink/UNC；独立安全验收 |
| 进程全局状态串扰（cwd/env/项目指令/技能/agents） | 并行 worktree 读到彼此上下文或写错项目 | 16.1b 显式清理/绑定 per-agent 根；并行测试；reviewer 检查 cwd/env 路径 |
| 并行 token 成本失控 | 账单/限流 | 并发/扇出/深度/预算上限；UI 明示；默认保守 |
| journal 写入与 crash 语义 | 数据损坏/误判已执行 | write-ahead 事务；只读/非关键才批写；unknown 语义；迁移/崩溃测试 |
| 会话检索隐私/注入 | 跨工作区泄露/凭据进入索引/prompt injection | workspace 元数据+范围过滤；脱敏；provenance 包裹；排除敏感文件 |
| 插件 v2/hooks 供应链 | 任意命令执行/环境泄漏/输出洪泛 | 内容哈希+批准+隔离层+safe env+输出/超时/进程树限制+审计+项目信任 |
| 权限策略优先级/grant 绕过 | deny/危险命令被绕过 | 安全底线高于 grant/allow；同核 explain；迁移对拍；无人值守禁 yolo/danger |
| webhook automation 被滥用 | 未授权执行/重放/公网暴露 | 独立 HMAC 路由+时间戳+幂等+限流+body cap；默认 loopback/私网；仅预建 automation；payload untrusted |
| 浏览器 SSRF 绕过 | 访问内网/metadata/本机服务 | 网络层逐请求校验+pinning；重定向/子资源/WS 测试；拒绝非 http(s) |
| 外部智能体误改/数据泄露 | 返工/源码泄露 | 文件白名单+worktree+验收命令；敏感仓禁用 ZCode/Antigravity/Cursor 等；人工/独立 review |

---

## 8. 时间与资源估算

| 里程碑 | 工时（区间） | 日历（1 主线 + 并行智能体） |
|---|---|---|
| M-1 安全前置 | 28–40h | 1–1.5 天（可与 M0 部分并行设计） |
| M0 设计冻结 | 30h | 1–1.5 天 |
| M1 Batch 15 | 56–78h | 2–3 天 |
| M2 Batch 16 | 84–118h | 4–5 天 |
| M3 Batch 17 | 66–90h | 3–4 天 |
| M4 Batch 18–19 | 94–126h | 5–7 天 |
| M5 Batch 20 | 22–30h | 1–2 天 |
| **合计** | **约 380–512h** | **约 7–10 周（1 主线 + 并行智能体）；2 条实现线 5–7 周** |

> 日历时间依赖外部智能体并行度与评审/门禁耗时；`quality:full`、安全审查、Windows/Linux 差异验证已计入估计缓冲。未含 Orca 侧 canonical id 发版等待时间。

**最小可交付版本（MVP）**：M-1 安全前置 + M0 + M1 + M2 的 16.1/16.2（约 2.5–3.5 周），即可在安全边界收口后，让后台子代理真实可用并具备子代理隔离/路由。M3 为第二阶段；M4/M5 按使用反馈排期。

---

## 9. 详细接口/数据契约草案（规划级，开工前由 RFC 定稿）

> 以下为计划阶段的契约草案，用于对齐 Rust/WebUI/Desktop/shared-ui/宿主调用方；具体字段名/版本号以 D-01～D-05 RFC 拍板为准，不在本计划阶段改生产代码。

### 9.1 后台任务（`task-run` v2）载荷与事件

**任务文件（建议 `schema_version: 2`，原子写入，0600）**

```json
{
  "schema_version": 2,
  "task_id": "uuid",
  "created_at": "RFC3339",
  "nonce": "per-task-random",
  "parent": {
    "session_id": "parent-session-id",
    "task_id": null,
    "depth": 0
  },
  "agent": {
    "role": "explore | reviewer | custom-name",
    "provider": "provider-name | null",
    "model": "model-id | null",
    "reasoning_effort": "low | medium | high | null",
    "max_steps": 10,
    "tools": ["read_file", "grep"],
    "system_prompt_ref": "declaration:name | inline-sha256"
  },
  "workspace": {
    "root": "canonical-absolute-path",
    "worktree": { "enabled": true, "base_ref": "HEAD" },
    "trusted": true
  },
  "policy": {
    "mode_preset": "plan | build",
    "approval": "ask | never",
    "sandbox": "recorded-preset",
    "network": "recorded-preset",
    "non_interactive": true
  },
  "budget": {
    "max_tokens": 0,
    "max_wall_ms": 1800000,
    "max_fanout": 2
  },
  "prompt": "task prompt",
  "context": { "text": "truncated parent context", "sha256": "..." }
}
```

**结果事件（按 task id + nonce 鉴权，写入任务专属 inbox 或按 task_id 过滤）**

```json
{
  "schema_version": 2,
  "type": "done | error | cancelled | pending_approval",
  "task_id": "uuid",
  "parent_task_id": "uuid-or-null",
  "nonce": "per-task-random",
  "finished_at": "RFC3339",
  "result": { "text": "final assistant reply", "truncated": false },
  "usage": { "prompt": 0, "completion": 0, "cached": 0 },
  "error": { "code": "redacted-code", "message": "redacted-message" },
  "approval": { "request_id": "...", "tool": "...", "redacted_args": "..." }
}
```

**规则**：

- 队列根目录 `0700`、文件 `0600`；任务文件原子写；watcher 先注册/扫描已有 inbox，发布在注册之后；
- 只接受 UUID task id、schema 白名单/大小上限；`parent_id` 消毒后落文件名；路径必须位于队列根内（canonicalize + 拒绝 symlink/reparse）；
- 事件必须校验 task_id + nonce；事件内容按 untrusted 数据回传并脱敏；`done` 必须包含真实回复与 usage；
- `pending_approval` 仅在宿主提供审批通道时可用，否则 fail-closed（不能无人值守挂起或自动允许）；
- 取消：父取消联动/子独立取消，写入控制标志或经 daemon IPC；需要进程树终止（Windows Job Object / 进程组）与超时回收；
- `schema_version` 不兼容时明确报错并保留原任务文件，不静默忽略。

### 9.2 子代理/任务状态模型与 API

统一视图字段（持久事实源 + 事件聚合）：

| 字段 | 说明 |
|---|---|
| `id` | task id（UUID） |
| `kind` | `subagent` / `background_session` / `user_task`（兼容旧入口） |
| `status` | `queued` / `running` / `pending_approval` / `done` / `error` / `cancelled` |
| `role` / `provider` / `model` | 执行身份（旧记录可为空） |
| `parent_session_id` / `parent_task_id` | 父子关系 |
| `workspace_root` / `worktree` | 当前工作根与 worktree 信息 |
| `started_at` / `finished_at` / `duration_ms` | 时间信息 |
| `tokens` | prompt/completion/cached/估算费用 |
| `last_activity_at` / `last_activity` | 运行态摘要（脱敏、限长） |
| `result_ref` / `error` | 结果引用（大结果落文件，路径受控）与脱敏错误 |
| `cancel_supported` | 是否可取消 |

建议端点（命名避免与现有 Desktop `TasksPanel` 语义冲突；daemon 侧同构）：

- `GET /api/subagents?status=&session=` → 列表；
- `GET /api/subagents/{id}` → 详情；
- `POST /api/subagents/{id}/cancel` → 取消；
- `GET /api/subagents/{id}/result`（或返回事件增量）；
- 认证/鉴权沿用对应面（WebUI session cookie / daemon IPC 边界）；返回体积上限/分页；错误脱敏。

### 9.3 受管 worktree 所有权清单

```json
{
  "schema_version": 1,
  "worktrees": [
    {
      "id": "uuid",
      "repo_root": "canonical-absolute-path",
      "path": "canonical-absolute-path",
      "branch": "dtcloud/<uuid>",
      "base_ref": "HEAD",
      "owner_session_id": "session-id | null",
      "owner_task_id": "uuid | null",
      "created_at": "RFC3339",
      "state": "active | kept | orphan"
    }
  ]
}
```

- 清单是 **remove/prune 的唯一依据**；`dtcloud/` 分支前缀本身不再代表受管；
- 根目录方案见 OD-3（移出 `~/.dtcloud-code` 受保护目录，或收窄 sandbox 保护判定到工作区根内）；无论哪种都要有 committed symlink/Windows junction/UNC 回归；
- remove/prune：dry-run 默认、脏工作区/被占用需确认、`--force` 显式、`spawn_blocking` + 取消；分支名 UUID/pid 生成，base ref 经 `git check-ref-format --branch`；
- 所有权清单写入需要跨进程锁/原子写，清理前校验 path/branch/repo 三者一致。

### 9.4 `turn_events` 与会话作用域/FTS

**write-ahead 原则**：副作用工具（`read_only() == false` 中会产生外部副作用的）在 `tool.execute()` 前持久化 `tool_intent`；执行后持久化 `tool_result`。`tool_intent` 必须直接事务落盘（`spawn_blocking`），不能依赖 50ms 消息批写；只读/非关键事件才允许批写。

```sql
-- 规划草案；字段/索引以 D-05 RFC 为准
CREATE TABLE IF NOT EXISTS turn_events (
  id INTEGER PRIMARY KEY,
  session_id TEXT NOT NULL,
  turn_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  kind TEXT NOT NULL,          -- turn_started / model_request / tool_intent / tool_result / turn_finished / error / cancelled
  tool_call_id TEXT,
  tool_name TEXT,
  args_redacted TEXT,          -- 或只存摘要/哈希
  status TEXT,                 -- started / completed / failed / unknown
  result_ref TEXT,             -- 受控输出路径或 null
  created_at TEXT NOT NULL,
  UNIQUE(session_id, seq)
);
```

- 崩溃后：有 `tool_intent` 无对应 `tool_result` 的副作用工具一律标 `unknown`（可能已执行），恢复 UI 必须显式确认，**默认不自动重放**；
- `pending_turns` 增加 `turn_id`；恢复链路复用现有 `/api/chat/pending`、`/api/chat/resume`、Desktop pending 命令、shared `PendingTurnBanner`、TUI/REPL；
- `sessions`/独立表增加 `workspace_root`/`project_id`（含旧行 backfill 策略）；FTS5 索引/触发器覆盖 insert/title 更新/rewrite/branch/rewind/delete/purge/retention；
- 索引前脱敏（凭据、密钥文件内容不索引）；`/api/sessions/search` 默认按当前工作区过滤，跨区需显式 opt-in；`@session`/`@worktree` 内容用 nonce provenance 包裹为不可信数据；
- `/rewind`/`/resume` 兼容语义与 checkpoint 元数据（`session_id`/`turn_id`/`seq`）由 OD-4 拍板；不得静默覆盖脏工作区。

### 9.5 插件清单 v2（`plugin.toml` 草案）

```toml
schema_version = 2

[plugin]
name = "example-plugin"
version = "0.1.0"
description = "example"

[permissions]
# 白名单能力声明；实际执行必须由批准/信任门复核
skills = ["register"]
commands = ["register"]
mcp = ["start:server-name"]
hooks = true
fs = ["read:plugin_dir", "write:workspace"]
net = []
env = ["EXAMPLE_VAR"]   # 只允许显式声明的变量
tools = []

[[hooks]]
event = "pre_tool_use"
matcher = "bash"
command = "python3 hook.py"
timeout_ms = 5000
```

- 安装/升级：校验 name/version/URL/commit/路径/symlink，固定 commit 并记录 `source`、`commit`、`content_hash`（覆盖 manifest + 文件清单 + hooks 定义）；
- 批准记录（含 hash）独立存储；哈希变化/新增权限必须重新批准；支持回滚到上一已批准 hash；
- 插件产物进入隔离层并按来源标记，不能覆盖用户全局 skills/commands；项目层插件需受信工作区 + 批准；
- hooks 执行：`safe_env_subset` + 声明 env、超时/输出大小上限、杀进程树、参数/结果脱敏、`additionalContext` 按 untrusted provenance 注入、失败策略与审计、Windows shell 兼容；
- `mcp_tools` 在 skills 中对应的 frontmatter 键需改名/加命名空间（内置工具 `mcp_tools` 已占用该名称），并在 18.2 中明确会话级激活/清理。

### 9.6 权限策略 v2 规则草案

```toml
[[permissions.rules]]
action = "edit"          # edit / read / bash / external_directory / mcp / skill / plugin ...
resource = "docs/**"     # glob；路径先归一化
effect = "allow"         # allow / ask / deny
# 可选限定维度：provider / session / tool / mcp_server / skill / plugin / source
```

**评估模型（需 D-03 拍板）**：

1. 安全地板（sandbox 路径/受保护元数据、plan/read-only 约束、危险命令与复合 bash 降级、显式不可覆盖 deny）最优先；
2. 有序规则按“最后匹配生效”（或保留现有 deny > ask > allow 的等价迁移顺序），明确记录匹配规则 id；
3. session grant 只能在规则结果为 ask 时满足确认，**不得绕过 deny/安全地板**；
4. 非交互 policy 层（allow/deny，不弹 ask）用于 automation/ACP/CI；遇到未覆盖的 ask 默认拒绝并记录；
5. `persist_target=project` 需受信工作区 + 显式确认；维度规则不能自授权（plugin/skill 规则需批准）；
6. 无人值守/自动化禁止 `yolo`/`danger-full-access` 预设，除非独立管理员配置显式允许并审计；
7. `dtcode policy explain <tool> <args>` 复用同一决策内核，输出匹配规则、各层决策、安全地板与最终结果（参数脱敏）；
8. 旧 `allow/ask/deny` 列表迁移为兼容规则，保留行为对拍测试。

### 9.7 事件驱动 automation webhook 草案

```http
POST /api/webhooks/automations/{automation_id}
X-DT-Timestamp: 1766...
X-DT-Event-Id: evt-uuid
X-DT-Signature: sha256=<hex(HMAC-SHA256(secret, timestamp + "." + raw_body))>
```

- 独立路由/鉴权，不复用 WebUI session cookie；默认仅绑定 loopback/私网，公网需显式 opt-in + TLS；
- 校验时间窗、常量时间比较、事件 id 幂等（持久化 replay store）、每 key/IP 限流、body/header 大小上限；
- 只能触发预先创建且启用事件白名单的 automation ID，**不能创建/修改 automation 或指定 `mode_preset`**；
- payload 以 untrusted provenance 包裹后再进入 prompt；运行记录保存触发源/event id/脱敏错误；secret 0600、日志脱敏；
- 参照 Feishu/WeCom 的验证模式，但不继承默认 `0.0.0.0` 绑定。

### 9.8 用量归因字段（`usage.jsonl` v2 兼容扩展）

```json
{
  "ts": "RFC3339",
  "provider": "deepseek",
  "model": "deepseek-chat",
  "model_alias": null,
  "prompt": 0,
  "completion": 0,
  "cached": 0,
  "session_id": "optional",
  "turn_id": "optional",
  "subagent_task_id": "optional",
  "automation_run_id": "optional",
  "goal_id": "optional"
}
```

- 所有新增字段 `#[serde(default)]`，旧日志可读；聚合按字段可选过滤；rotation/隔离测试覆盖；
- 费用为可选“估算”，配置定价表（provider/model 的 input/output/cached 单价），tokens 为权威值；无定价表时明确显示仅为 tokens。

---

## 10. 状态源与权限入口矩阵

### 10.1 任务/子代理状态源边界

| 现状系统 | 当前所有者/存储 | 当前用途 | 计划处理 |
|---|---|---|---|
| `task_registry` + `task_dispatcher` + `task_run` | core；`~/.dtcode-task-queue/registry.db` + 文件 | 跨进程任务队列（当前仅 subagent cross_process） | 作为**持久化任务事实源**候选；15.2a 加固/迁移；15.3a 统一聚合 |
| daemon `BgManager`/`BgHub` + `/daemon/bg` | daemon 进程内；内存 | `/bg` 后台会话、daemon 共享模式任务 | 保留为后台会话执行层；通过统一映射/事件暴露为 `background_session`；不与 subagent 状态混用同一 id 空间 |
| Desktop `TASKS` + `TasksPanel` | Desktop 进程内/daemon | 用户创建的任务 | 15.3b 扩展显示子代理/后台任务；兼容现有 `task_create/list/delete` |
| Desktop `subagent_run` + `list_subagents` | Desktop/daemon | 旧预设子代理一次性运行（无运行态契约） | 15.3 评估迁移为统一子代理 API 或标记 deprecated；修正 `subagent-event` 契约；统一 role 列表 |

**建议**：单一持久事实源 = `task_registry`（或 D-01 决定的新表）+ daemon 实时事件；`BgManager`/Desktop 任务作为兼容来源映射；API 返回统一 `kind`/`status` 模型，取消/结果读取都走同一语义。

### 10.2 权限入口矩阵（19.1 / 15.0c 必须逐项覆盖）

| 入口 | 当前门控/装配位置 | 计划要求 |
|---|---|---|
| CLI `run` | `crates/cli/src/commands/builders.rs` | 统一 gate；非交互 fail-closed |
| chat / TUI / REPL | `builders.rs` + `tui/approver.rs` | 新策略同核；TUI 审批串行 |
| serve / WebUI | `serve.rs`（非交互/session） | 非交互层 + session 范围；API 鉴权 |
| daemon IPC/TCP | `daemon.rs` + `automation_api.rs` | IPC 边界/ TCP session 鉴权；automation 非交互 |
| ACP | `acp_serve/approver.rs` | 只 allow_once/reject_once；不接 yolo；explain 可预演 |
| Desktop chat / subagent | `desktop/src-tauri/src/commands/{chat,agents}.rs` | **15.0c 先补 gate/capability/sandbox 根**；策略同核 |
| `task-run` / 后台子代理 | `task_run.rs` / `subagent.rs` | 显式 payload policy/trust；fail-closed；审批通道或拒绝 |
| feishu / wecom | `feishu.rs` / `wecom.rs` | 非交互策略；白名单/验证；不继承不安全绑定 |
| codemode 嵌套调用 | `tool-codemode` + `nested_guard` | 逐调用 gate；不因外层 allow 绕过内层 |
| automations | `automation_api.rs::DenialCountingGate` | 禁止 yolo/danger；ask 即拒并记录 |

---

## 11. 依赖图与并行开发流

### 11.1 主要依赖

```text
D-03 ─┬─> 15.0a / 15.0b
      ├─> 18.1a ─> 18.1b
      ├─> 19.1 ─> 19.2
      └─> 18.3 ─> 18.2
D-04 ─> 15.1
D-01 ─> 15.2a ─> 15.2b ─> 15.3a ─> 15.3b ─> 15.4
15.0c ─> 16.1b（Desktop parity 前置）
D-02 ─> 16.1a ─> 16.1b ─> 16.1c ─> 16.4
15.2b ─> 16.2a ─> 16.2b ─> 19.3
16.1a ─> 16.3a ─> 16.3b
D-05 ─> 17.1a ─> 17.1b ─> 17.2
D-05 ─> 17.3a ─> 17.3b（@worktree 另需 16.3a）
D-05 ─> 17.4（若复用 journal 作为回放源，需在 D-05 明确）
15.0 ─> 20.1a ─> 20.1b
```

> 说明：15.0a/15.0b 的详细设计来自 D-03，但允许 D-03 与安全热修并行推进（热修先落最小加固，D-03 定稿后补齐 manifest/policy 长期设计）。18.2 必须等 18.3 的 MCP manager 就绪，不能反过来。

### 11.2 并行流建议（1 主线 + 并行智能体）

| 流 | 负责范围 | 建议并行内容 | 串行门 |
|---|---|---|---|
| **A. 安全与核心** | 15.0、D-01/D-02/D-05、15.2、16.1/16.2、17.1–17.3 | Codex 主实现 + Claude review；安全 PR 单独串行 | 15.0 安全门、D RFC 拍板、沙箱安全审查 |
| **B. 跨端/UI** | 15.3、16.3、17.3b、17.4、19.3、20.1b | Claude 前端/跨端 + OpenCode2 测试；可与 A 并行但要等对应 API 契约 | 协议/类型生成、i18n parity、e2e |
| **C. 生态/策略** | D-03、18.1、18.3→18.2、19.1/19.2 | DSH/Codex/Claude 分工；可与 A/B 并行设计 | 安全审查、权限/插件/webhook 测试 |

### 11.3 相对排期（按周，假设可并行）

| 周 | 主线/流 A | 流 B | 流 C | 里程碑出口 |
|---|---|---|---|---|
| W1 | D-01～D-05 评审；15.0a/b/c | 15.0c 协助/测试 | D-03 安全设计 | M-1 完成；M0 拍板 |
| W2 | 15.1、15.2a/b | 15.3a/b 准备 | 18.x/19.x 设计 | M1 中段 |
| W3 | 15.4、16.1a/b | 15.3 UI 联调 | 18.3 MCP 设计/原型 | **M1 完成** |
| W4 | 16.1b/c、16.2a/b | 16.3a/b | 18.1a/b | M2 中段 |
| W5 | 16.4、17.1a/b | 17.3b/17.4 设计 | 18.2、19.1 | **M2 完成** |
| W6 | 17.2、17.3a | 17.3b、17.4 | 19.2 | M3 中段 |
| W7 | M3 收尾/门禁 | M3 UI/E2E | 19.x 收尾 | **M3 完成** |
| W8 | M4 联动/修复 | M4 UI | 18/19 完成 | **M4 完成** |
| W9–W10 | 20.1a/b（按需） | 20.1b | 复核/发布 | M5/收尾 |

> 2 条实现线可将总日历压到 5–7 周；实际以评审/门禁/Windows 差异验证结果为准。未含 Orca 侧 canonical id 外部发版等待。

---

## 12. 安全与质量验收测试清单（必须落到 PR）

| 编号 | 测试场景 | 对应任务 | 建议落点 |
|---|---|---|---|
| SEC-01 | 不受信项目 `dtcloud-code.toml` 试图放宽权限/沙箱/网络/替换 provider/注入插件/覆盖 hooks → 被忽略或拒绝且有提示 | 15.0a | `config` loader/trust 测试、`core` agents/skills 测试 |
| SEC-02 | 插件名 `.`/`..`、恶意 git URL/leading `-`、符号链接复制、哈希变化重批准、卸载清理 | 15.0b、18.1a | `plugin_install` 测试、CLI plugin 测试 |
| SEC-03 | 不受信/插件 MCP 条目无法展开 `*_API_KEY` 等敏感 env；插件不能绕过信任门 | 15.0b、18.3 | `plugin/src/transport` 测试、trust 测试 |
| SEC-04 | 恶意任务文件/覆盖 registry/伪造事件/路径穿越/超大输出/符号链接队列 | 15.2a/b | `task_registry`/`task_dispatcher`/`task_run` 测试 |
| SEC-05 | 跨进程 plan-mode/`max_subagent_depth=0`/不受信 cwd 逃逸被拒 | 15.2a/b | `core/agent/tests.rs`、`task_run` 集成 |
| SEC-06 | worktree 隔离：committed symlink 祖先、UNC/junction、受保护元数据目录、父可写 extras、绝对路径/`..`、bash 边界（按平台） | 16.1b | `permission` sandbox 测试、真实 git 集成 |
| SEC-07 | Desktop chat/subagent 写工具必须过 gate；worktree 会话 sandbox/registry 同根 | 15.0c | Desktop Tauri 测试/模拟测试 |
| SEC-08 | 策略：grant 不能绕过 deny/危险命令/复合 bash；`persist_target=project` 需受信；automation 禁 yolo | 19.1 | `permission` 属性/回归测试、automation 测试 |
| SEC-09 | webhook：坏 HMAC/过期时间戳/重放/超大 body/限流/注入 payload/默认仅 loopback | 19.2 | 新 webhook 集成测试、daemon/serve 路由测试 |
| SEC-10 | 会话检索：跨工作区默认拒绝、凭据不索引、`@session` 注入带 provenance | 17.3a/b | `session_store`/`serve_routes`/`file_context` 测试 |
| SEC-11 | 浏览器：重定向到 localhost/JS fetch 内网/WS/DNS rebinding/IPv4-mapped IPv6 被拒；profile/cookie/temp/进程树清理 | 20.1a/b | `tool-builtin` 浏览器测试、SSRF 测试 |
| SEC-12 | 插件 hooks：未批准不执行、env 不泄漏、输出洪泛/超时/子进程终止、additionalContext provenance | 18.1b | `hook` 测试、插件集成测试 |
| SEC-13 | 协议 schema 漂移、Tauri handler 注册、shared-ui 导出、三端 i18n parity | 15.x/16.x/17.x/19.x | `scripts/check-protocol-schema.mjs`、各端 resources 测试 |
| MIG-01 | `turn_events`/workspace 列/FTS/插件清单/automation 触发器迁移：空库→vN、旧库→vN、重复执行、损坏自愈 | 17.1/17.3/18.1/19.2 | `session_store/tests.rs` 等 |

**测试文件规划（新增/扩展）**：

- `crates/config/src/`：loader/trust 恶意项目配置测试；
- `crates/permission/tests/` + `crates/permission/src/{policy,gate,sandbox}.rs` 测试；
- `crates/core/src/plugin_install.rs`、`hook*.rs`、`agent/tests.rs`、`session_store/tests.rs`、`file_context.rs`、`task_*.rs` 测试；
- `crates/plugin/src/transport/` 测试；
- `crates/cli/tests/serve_routes.rs`、`acp_*.rs`（新增 mock-host 集成）、`task_run.rs` 集成；
- `desktop/src/components/chat/__tests__/SessionMenu.test.tsx`、`panels/TasksPanel.test.tsx` 扩展；WebUI 对应面板/picker 测试；
- `e2e/` 新增/扩展：subagent/worktree/daemon shared/Sse replay；
- `scripts/tui-smoke.mjs`（若 TUI 按键/渲染变化）；`packages/shared-ui/src/types/generated/` 重生成。

---

## 13. PR/评审检查单与回滚

### 13.1 通用 PR 检查单

- [ ] 对应 Batch/任务 ID 与 G 编号已写明；
- [ ] 文件白名单/影响面清楚；无无关格式化/用户文件回退；
- [ ] 测试：新增/更新单测/集成/E2E；失败/取消/权限/注入路径有断言；
- [ ] 质量门禁：按 §4 跑对应命令并贴结果；跨端协议跑 `quality:full`；
- [ ] i18n：三端 zh-CN/en-US 与 parity 测试；
- [ ] 协议：shared-ui 导出、generated types、Tauri handler/tauri.ts 同步；
- [ ] 安全：默认 fail-closed；不扩大 sandbox/网络/权限/凭据面；日志/错误脱敏；测试隔离 HOME/DB；
- [ ] 异步：阻塞 I/O 已移出 async；取消令牌传播；
- [ ] 迁移/持久化：可重复执行、旧数据/损坏路径有测试；
- [ ] 风险/回滚：写明特性开关/配置回滚/回退方案；必要时灰度/opt-in 默认关闭。

### 13.2 高风险类型专项

| 类型 | 额外检查 |
|---|---|
| 安全前置（15.0） | 威胁模型更新；恶意输入回归；不受信目录/项目配置测试；`quality:full`；人工安全复核 |
| 后台任务/子代理 | 进程树清理；事件 nonce/provenance；深度/扇出/预算上限；Desktop 路径验证；崩溃/取消测试 |
| worktree/沙箱 | 真实 git + symlink/UNC/Windows casing 测试；主工作区无误伤；清理确认；per-root registry 验证 |
| schema 迁移 | 空库/vN-1/重复执行/损坏/旧数据对拍；备份/诊断日志；回滚说明 |
| 插件/策略/webhook | 内容哈希/批准/拒绝路径；configured 默认关闭或 opt-in；审计日志；秘密不落日志 |
| 前端/协议 | 三端一致性测试；e2e 含移动/axe（按现有基线）；键盘/窄屏；协议生成物 |

### 13.3 智能体任务 Brief 模板（外部/内部子代理通用）

```text
目标：<对应任务 ID 与一句话交付>
范围（允许修改）：<具体文件/目录白名单>
禁止：<不修改范围；不绕过 permission/sandbox；不读写真实 ~/.dtcloud-code；不执行来源不明脚本>
依赖/前置：<已合入的 PR/接口契约>
验收命令：<cargo test -p ...; npm test; quality:quick/full; ...>
期望输出：<变更摘要 + 测试结果 + 风险/未决项；不贴敏感信息>
```

---

## 14. 需求追溯矩阵

| 缺口 | 对应任务 | 备注 |
|---|---|---|
| G1 后台子代理假后台 | 15.2a/b、15.3a/b、15.4 | task-run v2 + 进程内/跨进程策略 |
| G2 子代理隔离/路由不完整 | 16.2a/b、16.1c | provider/model/effort/fork/worktree |
| G3 子代理运行态不可见 | 15.3a/b | 统一状态源 + 三端 UI |
| G4 worktree 生命周期/占用 | 16.1a、16.3a/b、16.4 | 所有权清单 + CLI/API/看板 |
| G5 会话检索/引用 | 17.3a/b | workspace 元数据 + FTS + @refs |
| G6 崩溃恢复粒度粗 | 17.1a/b、17.2 | write-ahead journal + pending 恢复 |
| G7 插件能力/信任薄弱 | 15.0b、18.1a/b | manifest v2 + hooks 安全 |
| G8 automation 只有 cron | 19.1、19.2 | 非交互策略 + webhook 触发 |
| G9 权限策略分层/上下文 | 19.1 | 有序规则 + 安全地板 + explain |
| G10 浏览器一次性 headless | 20.1a/b | 持久会话 + 网络层 SSRF |
| G11 Skills 触发/MCP 作用域 | 18.2、18.3 | 受信触发 + 会话级 MCP |
| G12 ACP S5/canonical id | 15.1、D-04 | 外部依赖记入 RFC |
| G13 项目配置信任缺口（P0） | 15.0a | 必须最先合入 |
| G14 插件/MCP 凭据 + Desktop parity（P0） | 15.0b/c | 必须最先合入 |

---

## 15. 评审/动手前最终确认清单

- [ ] M-1（15.0a/b/c）是否先于任何新功能合并？
- [ ] OD-1～OD-6 是否在 M0 有明确结论并写入 D-01～D-05 RFC？
- [ ] 15.2 是否明确 `mode × bg` 矩阵与审批失败策略，不破坏现有同步 `cross_process` 契约？
- [ ] 16.1b 的 worktree 根方案（OD-3）是否确定，并通过 sandbox/symlink/UNC/junction 测试设计？
- [ ] 17.1 write-ahead 的 intent/unknown 语义是否与现有 pending/resume 链路对齐，不重复造恢复 UX？
- [ ] 17.2 `/rewind`/`/resume` 的兼容语义（OD-4）是否写入 slash 命令目录与三端测试？
- [ ] 18.2 是否在 18.3 MCP manager 之后开工，并完成 `mcp_tools` 命名冲突处理？
- [ ] 19.1 安全地板/迁移对拍/入口矩阵是否全部覆盖？
- [ ] 19.2 webhook 传输/鉴权/默认绑定方案（OD-6）是否通过安全复核？
- [ ] 所有 PR 是否按 §4 门禁与 §12 安全测试清单验证？
