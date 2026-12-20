# 编程智能体改进方案（2026-12 第三轮开源对标）

> 建立日期：2026-12-20
> 基线：`fd24395e`（v0.11.0 之后，当前分支 `总管`，与 `origin/master` 同步）
> 前序：[coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md)（Batch 6–8，后续 Batch 9–14 见各 `batchN_rfc_*.md`）
> 相邻评估：Orca 宿主功能评估（见 [batch14_rfc_acp_server.md](batch14_rfc_acp_server.md)）
> 落地排期：[development_plan_2026-12.md](development_plan_2026-12.md)（工作包 WBS、智能体分工评估、契约草案、依赖图、测试清单与追溯矩阵见 §9–§15）
> 评审状态：**已评审（v2，2026-12-20）**。由架构 / 安全 / 跨端与 QA / 证据核对四个独立视角复核，以下内容已按评审结果修订；D-01～D-05 仍为待拍板 RFC。
> 方法：本轮以 2026-12 公开资料做趋势与形态调研（部分为二手聚合页，标注为“方向参考”）；本仓现状全部经代码实读，不凭 README/聊天记录推断。
> 证据边界：外部星数、版本号与发布日期会漂移，只用于判断“多家独立收敛”的方向；具体 API/字段以立项时一手仓库核实为准。

---

## 0. 结论摘要

1. **2026 下半年开源编程智能体的共同收敛点**是：**子代理 + 独立 git worktree + 后台任务 + 可恢复会话 + 可声明策略/插件**，而不是继续堆更多单文件工具。dtcode 的工具面和权限/沙箱已经不弱，缺口集中在**并行执行与隔离、恢复、生态治理、可见性**。
2. **最紧急的能力缺口**是 `subagent` 的“后台”语义：当前 `bg:true` 在内联路径直接报错未实现；`cross_process` 路径忽略 `bg` 并阻塞等待最长 30 分钟。这与竞品（OpenCode 后台子代理、Kilo Agent Manager、Qwen live subagent、Grok Build 最多 8 个 worktree 子代理）形成明显代差。
3. **评审新增的最高优先级是安全前置（Batch 15.0）**：现有代码存在几处与后续方案直接相关的信任边界缺口——不受信项目 `dtcloud-code.toml` 可覆盖权限/沙箱/网络/Provider/插件等敏感段；`config.plugins` 绕过了 MCP 信任门；插件名/URL/符号链接处理不严；MCP env/URL 可展开父进程 `*_API_KEY`；Desktop chat/subagent 路径缺少 permission gate 且 worktree 沙箱根仍取进程 cwd。**这些必须先修，再在其上叠加后台/隔离功能。**
4. **评审纠正了原草稿的核心技术假设**：`Agent::run` 实际是 `Send`（`crates/core/src/bg_session.rs:86-96` 已在 `tokio::spawn` 中直接跑 `agent.run()`；`agent/subagent.rs:255` 的“非 Send”注释已过期）。后台子代理应区分**进程内后台**（`tokio::spawn`，已有 proven pattern）与**跨进程任务**（`dtcode task-run` v2，用于进程退出后存活/强隔离），按入口分别选择；Desktop 的 `current_exe()` 是桌面二进制，不能直接套用 CLI 的 task-run 拉起方式。
5. **不建议把 dtcode 做成第二个 Orca/OpenHands**：Orca 是编排宿主，dtcode 应继续做“可被宿主驱动、也能单体独立工作”的编程代理。Orca 侧最高价值仍是把 ACP S5 联调打通。
6. 建议按 **Batch 15.0 安全前置 → 15 → 16 → 17 → 18/19 → 20** 推进；工时经评审重新核算（见 §5 与 dev plan）。

---

## 1. 2026-12 开源编程工具调研

### 1.1 活跃对标源

| 项目 | 近期状态（2026-12 方向） | 值得吸收 | 不跟/注意 |
|---|---|---|---|
| **OpenCode 2**（MIT） | v2.x 架构服务化；ordered `permissions` + 独立 `policies`；Code Mode 默认化；插件 API/热重载；后台子代理；worktree；MCP 连接池；`opencode pair` | 有序权限规则/非交互 policy 分层、MCP 连接复用、插件清单治理、子代理与 worktree 体验 | 不照抄“服务化 + pair”全量形态，先看自身 daemon/ACP 路线；V2 插件 API 与 V1 不兼容，生态不稳定 |
| **Codex CLI**（Apache-2.0，Rust） | 0.177.x（12-11）：插件搜索、切换会话保留实时输出、Vim 数字计数、OTel 网关；近期版本：插件声明 hooks/`onFailure: block`、内容哈希信任、HostToolPolicy、MCP 连接共享 | **live 输出跨会话切换**、插件内 hooks + 内容哈希信任、宿主限制工具面（HostToolPolicy） | 不做云插件/云线程；OTel 本仓已有 |
| **Gemini CLI**（Apache-2.0） | OSS 仍日更，但 C 端已转向闭源 Antigravity；保留作工程硬化参考 | 不受信目录 fail-closed、MCP 信任治理、截断/nudge 等硬化范式（Batch 6 已吸收大半） | 商业动向不再作为产品对标 |
| **Qwen Code**（Apache-2.0） | 0.30.0（12-13）：**子代理可编辑独立 git worktree**、默认会话上限 32→128；0.29：受限无网 shell profile、per-server MCP trust、跨 worktree 共享记忆；0.23：live subagent status、goal 花费/预算视图、`/rewind`、Fork Subagent | **子代理 worktree 隔离**、fork 子代理、live 子代理状态、goal 预算视图、`/rewind` 文件+会话恢复 | 不做 128 会话规模承诺（先看本机资源与 token 成本） |
| **OpenHands**（MIT） | Agent Canvas 本地并行工作台；ACP 可驱动 Claude Code/Codex/Gemini/OpenCode/Pi；事件驱动 automations（GitHub/GitLab/Slack/Jira/Linear/CI/webhook/cron）；Skills 支持 keyword/task 触发与 `mcp_tools:` 按需激活 | **Skills 触发与 MCP 按需作用域**、事件驱动 automation 的触发模型、并行子代理/工具并发策略 | 不做完整多代理宿主/云服务编排；不建 Slack/Jira/Google 连接器套件 |
| **Kilo Code**（MIT，v7.x） | 重建在 OpenCode server 上；**Agent Manager**（每 agent 一个 worktree）、并行子代理委派、**per-subagent model/provider/effort**；`@model/@past-chats/@worktrees` 引用；PR review 评论流；v7.7.5 起 `/goal` 从新建 worktree 提示符启动 | **per-subagent 模型/强度路由**、Agent Manager 式看板、`@past-chats/@worktrees` 引用、PR 审查流 | 不跟“重做一套 IDE 扩展”；其多 surface 同步可等协议稳定后评估 |
| **Goose**（Apache-2.0，Linux Foundation） | Recipes：可移植 YAML 工作流、cron、`sub_recipes`、retry checks/on_failure；Code Mode；MCP OAuth | **声明式 Recipes/工作流**可作为 skills + automation 的模板层；子配方隔离执行 | 不引入第二套 YAML 运行时；优先用现有 skills/automation 表达 |
| **Pi**（MIT） | 极简 harness；Pi 1.0 + 实验性 **Pi Durable**：每步先提交再展示、崩溃后中间态恢复、多客户端共享 run、树形会话/分支；Codemode + MCP + cache warming | **durable session/崩溃恢复**、树形会话、多客户端同 run；其 codemode/cache 方向本仓已有 | 不学“只有 4 个工具”的极简路线（dtcode 的 codegraph/LSP 是优势） |
| **DeepSeek Harness（DSH）**（MIT，开发预览） | “一切皆插件”的 Cordis 插件内核；PTC/Code Mode；**append-only SessionEventLog**（resume/fork/search/replay 共用）；sandbox modes；标准/PTC/minimal/creator 预设；automations | **append-only 会话事件日志**、事件流统一 replay/search/fork、插件依赖治理 | 不引入“一切皆插件”内核重构（成本高、供应链面大）；其社区插件同权风险引以为戒 |
| **MiniMax Code**（MIT，CLI） | 终端 harness + headless/SDK + ACP server；沙箱 JS 工具批处理；**24h 后台任务**；侧问（side question）；hooks；远程 MCP OAuth；预览版并行 workline 协调器 | 后台任务长期存活与撤销、侧问、ACP 服务端（本仓已有） | 预览版协调器不跟；其“工具批处理”方向本仓 codemode 已有 |
| **Kimi Code**（MIT） | CLI 2.0（TS/Node）+ 桌面 + VS Code；3 类子代理（coder/explore/plan，独立上下文、不嵌套）；三级权限；Plan 必须人工审阅；MCP/技能/插件 | 子代理角色细分、Plan 强审阅体验、长上下文技能 | 不嵌套子代理的限制不适合 dtcode 的深度守卫方案，保持现有 `max_subagent_depth` 即可 |
| **Grok Build**（Apache-2.0） | 终端原生；**最多 8 个并行子代理，各自独立 git worktree**；diff/plan review、后台任务、headless stream JSON | **并行 worktree 子代理**、并发上限与看板 | 不跟云定价/远程控制；并发数按本机资源与 token 预算设上限 |
| **ZCode**（客户端 Apache-2.0） | Goal Mode、子代理、远程控制、空闲任务、SSH/WSL/Docker 工作区、飞书/微信机器人；GLM 长上下文 | Goal Mode（本仓已有）、远程工作区形态参考 | **安全前车之鉴**：2026-09 曾有工作区含完整 git 历史被上传的争议；任何远程/遥测增强必须显式 opt-in、可审计、默认本地 |
| **Cline / Continue / Aider / Roo / SWE-agent / Plandex** | Cline 2026-12-16 被 Replit 收购（许可证保留，托管服务收缩）；Continue 报道停运/只读；Aider 2025 年后基本停更；Roo 已归档；SWE-agent 停更；Plandex 云关停 | 仅保留存量设计参考（git-centric 撤销、PR 审查等） | **不作为新特性来源**；每季度复核一次活跃度 |
| **Orca**（非 OSS，桌面编排宿主） | worker/task/dispatch/mailbox/decision gate、worktree/terminal/browser/plugins、远程配对 | **ACP 服务端联调（S5）**；其工作区/终端管理体验可参考 | 不吸收完整编排宿主；不做 ACP 客户端/远程 VM/TSX 插件运行时（详见前轮评估） |

### 1.2 跨项目收敛出的 6 个方向

1. **子代理并行与隔离**：OpenCode 2、Qwen、Kilo、Grok Build、MiniMax、Kimi、Orca 都收敛到“后台子代理 + 独立上下文 + worktree 隔离 + 可观察状态”。
2. **worktree 成为默认隔离原语**，但竞品也承认它只隔离文件，不隔离端口/数据库/语义冲突；本仓需显式提示而不是假装安全。
3. **持久化/可恢复执行**：Pi Durable、DSH append-only log、Codex live state across switches、Qwen `/resume` 三种模式与 `/rewind`。
4. **权限与信任策略分层**：OpenCode ordered permissions + non-interactive policies、Codex HostToolPolicy/插件内容哈希、Gemini/Qwen per-server MCP trust。
5. **Skills/Plugins/MCP 的按需加载**：OpenHands skill-scoped MCP、DSH 插件内核、OpenCode 插件热重载；共同目标是**省 token + 缩小供应链面**。
6. **任务/花费/状态可见性**：Qwen goal 花费视图、Kilo Agent Manager、Codex OTel 网关、Orca worker 资源面板；并行化越强，可见性越重要。

---

## 2. 本仓现状（2026-12 实读，已按评审修订）

### 2.1 已具备、不要重复建设（Batch 6–14 成果）

- **ACP 服务端** S1–S4：`crates/cli/src/commands/acp_serve/`，含会话/流式/权限/生命周期/配置项；S5 真实宿主联调待做（RFC batch14）。
- **daemon + cron automations**：`crates/core/src/automation.rs`、`automation_store.rs`、`crates/cli/src/commands/automation_api.rs`；支持 missed policy/catchup/run 记录。
- **桌面多会话并行、事件按会话路由、会话事件缓冲/回放、每会话 worktree 隔离与孤儿回收**：v0.11.0 / 3a–3c 系列提交；Desktop `SessionMenu` 已有 worktree 创建/释放/孤儿清理入口（`desktop/src/components/chat/SessionMenu.tsx:122-310`、`desktop/src-tauri/src/commands/runtime_registry.rs:203-330`）。
- **子代理基础**：`crates/core/src/agent/subagent.rs` + `crates/tool-builtin/src/subagent.rs`；内置角色 + `.dtcloud-code/agents/*.md` 声明式代理；声明 frontmatter 支持 `model`、`tools`；`list_subagents` 是 Desktop 静态预设目录（search/review/test/docs/security），不是运行态列表。
- **跨进程任务派发与认领**：`crates/core/src/task_dispatcher.rs`、`task_registry.rs`（inotify + SQLite 原子 claim + inbox）；`task_run.rs` 目前只读 `payload.task`、丢弃角色/模型/工作区，完成事件不含真实回复，失败一律写 blocked。
- **Batch 6 已落地**：MCP OAuth、输出截断检测 + corrective nudge、工作区信任模型（目前仅覆盖 hooks/skills/mcp_servers）、sessions.db 损坏自愈、副作用工具失败 fail-fast。
- **其他已落地**：并行只读工具执行、`codemode` 切片（白名单 + 逐调用权限闸）、compaction 用量校准（Batch 7.5）、Claude prompt cache 断点、context recall、goal token 预算 + handoff note、OTel 遥测、LSP + **codegraph 15 工具**（12 + `ast_search`/`ast_find`/`ast_edit`）、headless `--output-format json/stream-json`、插件市场、插件 MCP OAuth、桌面/WebUI/TUI 多端。
- **会话持久化**：`branch_session`、`rewind_last_turn`、`pending_turn`/`mark_turn_pending`、`sessions.db` WAL + integrity_check 自愈；`sessions` 表没有 workspace/project 字段，也没有 FTS。
- **桌面端已有能力**：`TasksPanel`（用户任务 / shared 模式走 `/daemon/bg`）、`AgentPanel`（自定义代理管理，不是运行态子代理）、`SessionMenu` worktree 入口、事件缓冲/回放（仅 in_process 模式）。

### 2.2 本轮确认的真实缺口（代码锚点）

| # | 缺口 | 证据 |
|---|---|---|
| G1 | **后台子代理是假后台**：`bg:true` 内联路径直接报错未实现；`cross_process` 忽略 `_bg` 并阻塞等 TaskWatcher 最长 30 分钟。`task-run` 不读 role/模型/工作区，done 事件不含真实回复；无 cancelled 状态/cancel 通道/并发上限 | `crates/core/src/agent/subagent.rs:254-259`、`:300`、`:350-401`；`crates/cli/src/commands/task_run.rs:70-77,122-135,179-185`；`crates/core/src/task_registry.rs:16-27` |
| G2 | **子代理隔离/路由不完整**：声明代理可用 `model`，但 `provider` 解析后仅告警丢弃；无 reasoning effort；无 per-subagent worktree；自定义代理在 cross_process 下被拒（inline-only） | `crates/core/src/agents.rs:203-205,217-224`；`crates/core/src/agent/subagent.rs:102-110,250-252` |
| G3 | **子代理运行态不可见**：Desktop `tauriListSubagents`/`tauriSubagentRun`/`onSubagentEvent` 已定义但无消费组件，且事件 payload 类型不匹配（emit 对象、监听类型 string）；shared daemon 模式无 subagent 事件推送；`list_subagents` 是静态预设目录；TUI 已有 task_registry 任务树但无子代理详情/取消/结果。Desktop `TasksPanel` 与 `BgManager`、`task_registry` 是几套并行状态源 | `desktop/src/lib/tauri.ts:328-332,539-541`；`desktop/src-tauri/src/commands/agents.rs:224-373`；`crates/cli/src/tui/state.rs:1309-1347` |
| G4 | **worktree 生命周期缺统一入口与持久化占用信息**：CLI 只有 `--worktree`/`--worktree-discard` 旗标，无 `worktree` 子命令；Desktop 已有 SessionMenu 的创建/释放/孤儿清理；WebUI/daemon/ACP 无 worktree API；会话↔worktree 映射只在桌面内存 HashMap，重启后无法判断“是否被占用”；`Worktree::create` 硬编码 HEAD、分支名仅秒+计数器、无 base ref、无脏检查/所有权清单 | `crates/cli/src/main.rs:168-179,550-565`；`crates/core/src/worktree.rs:79-126,276-335`；`desktop/src-tauri/src/commands/runtime_registry.rs:51-71,203-330` |
| G5 | **会话检索与跨端引用缺失**：session_store 无 FTS/搜索 API/CLI；WebUI 只有客户端按标题/模型过滤已加载列表；`@`/`#` picker 仅文件引用；无 `@session/@worktree` 后端展开与 provenance | `crates/core/src/session_store/schema.rs:304-345`；`webui/src/components/chat/SessionList.tsx:78-84`；`packages/shared-ui/src/components/chat/InputArea.tsx:28-32`；`crates/core/src/file_context.rs:14-50` |
| G6 | **崩溃恢复粒度粗**：`pending_turns` 只存 input/started_at；没有按工具调用的事件日志/副作用标记；没有 turn_id；消息 batcher 是 50ms 尽力而为批写，不能作为崩溃恢复的 write-ahead 保证 | `crates/core/src/session_store/persistence.rs:79-112`、`:231-258`；`schema.rs:328-332`；`crates/core/src/agent/batcher.rs:1-75` |
| G7 | **插件能力与信任薄弱**：`plugin.toml` 只被原样读取，从未解析/合并；`HookConfig` 没有 `plugin_root` 字段（仅注释留待后续）；`plugin_install` 把插件 skills/commands 复制进全局用户目录，无来源跟踪；`config.plugins` 绕过 MCP 信任门 | `crates/core/src/plugin_install.rs:1-20,173-180,243-352`；`crates/core/src/hook.rs:70-84`；`crates/cli/src/commands/plugin_tools.rs:161-193` |
| G8 | **automation 只有 cron 触发**：`Automation` 无 trigger 类型/webhook 字段；`webhooks` 段仅 outgoing 通知；automation 路由挂在 daemon IPC / WebUI session cookie 鉴权面，没有独立 HMAC webhook 入口 | `crates/core/src/automation_store.rs:42-61`；`crates/config/src/types/root.rs:118-122`；`crates/cli/src/commands/automation_api.rs:49-69` |
| G9 | **权限引擎已有 glob，但缺策略分层与上下文**：规则字符串已支持 `Tool(spec)` 前缀/glob（`policy.rs:15-24,64,220-235`），但优先级固定 deny > ask > allow（非有序/最后匹配）；无非交互 policy 层；无 provider/mcp/skill/plugin 维度；`PermissionGate::check` 没有 provider/session/skill/plugin 上下文；session grant 在 `policy.decide` 之前短路（可绕过 deny） | `crates/config/src/types/security.rs:5-45`；`crates/permission/src/policy.rs:120-170`；`crates/permission/src/gate.rs:200-265`、`agent/types.rs:265-273` |
| G10 | **浏览器工具是一次性 headless**：仅顶层 URL 校验一次，重定向/子资源/JS fetch/WebSocket/DNS rebinding 可绕过 SSRF；临时 profile/截图路径可预测且不清理；只杀主进程；`read_only()` 返回 true 但会写截图；BrowserPanel 是 iframe 且允许 popups | `crates/tool-builtin/src/browser_tool.rs:1-30,83-87,240-252,333-351,472-500`；`crates/core/src/ssrf.rs:88-131`；`desktop/src/components/panels/BrowserPanel.tsx:152-158` |
| G11 | **Skills 无按需触发与 MCP 作用域**：frontmatter 仅 name/description/allowed-tools 等，无 keyword/task 触发或 `mcp_tools:`；skills 中的 `` !`cmd` `` 预处理无权限门；`mcp_disclosure` 启用状态是进程级全局（跨 session）；`mcp_tools` 已是内置工具名，需避免命名冲突 | `crates/core/src/skills/mod.rs:29-60,347-403`；`crates/core/src/skills/expand.rs:48-84`；`crates/core/src/mcp_disclosure.rs:34,120-139` |
| G12 | **ACP S5 / Orca canonical id 未完成**：真实宿主握手/权限/写入行为未记录；`session/new` 的 `cwd` 仅记录警告、`mcpServers` 未处理；Orca 硬编码 ACP 目录需外部发版 | `docs/plans/batch14_rfc_acp_server.md` §7/§11/§12；`crates/cli/src/commands/acp_serve/mod.rs:243-254` |
| **G13** | **P0 安全前置：不受信项目配置可覆盖安全敏感段**：项目 `dtcloud-code.toml` 被无条件合并，可覆盖/替换 `permissions`、`sandbox`、`network`、`providers`、`[[plugins]]`、`mcp_servers`、`telemetry`；信任指纹只覆盖 hooks/skills，不含项目配置/commands/agents/AGENTS.md；项目 agents 仅按路径信任；`config.plugins` 在不受信回落里被重新无过滤加回 | `crates/config/src/loader.rs:22-48,491-610`；`crates/config/src/trust.rs:114-170`；`crates/core/src/agents.rs:144`；`crates/cli/src/commands/plugin_tools.rs:161-193` |
| **G14** | **P0 安全前置：插件安装/MCP 凭据处理与 Desktop 权限 parity**：插件名仅拒绝空/`/`，`.`/`..` 可导致删除/越界；git clone 无 scheme/leading-`-`/`--`/commit pin 校验；复制插件 skills/commands 跟随符号链接且写全局层；MCP env/headers/URL 可展开父进程 `*_API_KEY`；Desktop chat 未接 `with_permission_gate_arc`/subagent capability，worktree 沙箱仍从进程 cwd 构建 | `crates/core/src/plugin_install.rs:103-180,219-340`；`crates/plugin/src/transport/mod.rs:46-69,130-136`；`desktop/src-tauri/src/commands/chat.rs:454-495`；`desktop/src-tauri/src/commands/agents.rs:309-357` |

> 说明：G12 是外部依赖项，但 dtcode 侧可先完成 Zed / mock host 与 Orca 借槽验证，不应阻塞 Batch 15 其他项。

---

## 3. 改进方案（分批，已按评审修订）

### Batch 15.0：P0 安全前置（必须先做，约 28–40h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 15.0a **项目配置信任收口** | 定义项目配置信任策略：不受信工作区忽略/拒绝安全敏感段（`permissions`、`sandbox`、`network`、`providers`、`plugins`、`mcp_servers`、`telemetry`、`hooks`；仅允许格式化/模型提示等安全键）；项目层采用“只能收紧、不能放宽”合并；信任指纹扩展覆盖 `dtcloud-code.toml`、项目 commands、agents、AGENTS.md；`agents.rs` 改用内容/工作区信任判定；`config.plugins` 纳入 MCP 信任门 | gemini-cli fail-closed 范式、Codex 内容哈希信任 | 12–16h | 恶意项目 TOML 无法放宽权限/沙箱/网络/替换 provider/注入插件；不受信工作区有明确提示；迁移兼容既有受信项目；回归测试 |
| 15.0b **插件/MCP 凭据安全热修** | 插件名校验（禁止 `.`/`..`/首尾点，限定字符集）并做 canonical 包含校验；git URL scheme 白名单、拒绝 leading-`-`、加 `--`、固定 commit、`GIT_CONFIG_NOSYSTEM=1`/`GIT_TERMINAL_PROMPT=0`；拒绝复制符号链接；先停止写全局用户目录（改为隔离插件层）；MCP `env`/headers/URL 禁止对不受信/插件条目展开父进程敏感变量（如 `*_API_KEY`）；统一 `spawn_blocking` | OpenCode 插件治理、Codex 插件权限 | 8–12h | `plugin remove ..`/恶意 URL/符号链接/密钥 env 展开回归测试通过；卸载不越界；不影响合法静态配置 |
| 15.0c **Desktop 权限/工作区 parity** | `desktop/src-tauri/src/commands/chat.rs` 与 `agents.rs` 补齐 `with_permission_gate_arc`、`with_subagent_capability`；worktree 会话的 `Sandbox` 从 worktree 根构建而非进程 cwd；避免 ToolRegistry 与 Sandbox 使用不同根；相关 Tauri 命令统一；补测试 | 本仓 CLI builders 范式 | 8–12h | Desktop 写工具必须过 gate；worktree 会话读写限制在自身根；subagent_run 受权限门约束；单测 + 模拟 Tauri 测试 |

### Batch 15：并行子代理基础与宿主闭环（P0/P1，约 56–78h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 15.1 **ACP S5 真实宿主联调** | 用 `agentCmdOverrides` 借 dsh 槽位试 Orca；Zed 走 ACP Registry；验证 session cwd 与进程 cwd 一致性（当前 `cwd` 仅告警）、写工具权限往返、`mcpServers` 忽略行为；记录到 batch14 RFC；向 Orca 提 canonical id 需求 | Orca / Zed ACP | 6–8h | 真实宿主能新建会话、流式渲染、权限框、写工具；cwd/mcpServers 行为有记录；跨端协议跑 `quality:full` |
| 15.2a **任务队列加固与 `task-run` v2 协议** | 任务根统一 `0700`/文件 `0600`、去掉共享 `/tmp` 回退或加隔离；统一 `home_dir` 解析；任务文件原子写；watcher 先于发布注册/启动扫描已有 inbox；按 task id 过滤事件或每任务独立 inbox；`parent_id`消毒、task_id UUID 强校验、路径越界拒绝；事件绑定 task_id+nonce，结果/错误按 untrusted provenance 包装；`task-run` payload v2 接收 role/declaration、model/provider/effort/tools、workspace/worktree root、depth、plan/sandbox/approval policy、trust、parent context；done 事件带真实回复与 usage、区分 error/cancelled、超时/大小上限 | Orca worker、MiniMax 后台任务、Qwen worktree 子代理 | 10–14h | 并发 3 个任务事件不串台；快速任务不丢事件；恶意任务文件/伪造事件/越界 parent 被拒；Windows 无 HOME 可用；迁移/回归测试 |
| 15.2b **后台子代理执行（按入口分策略）** | D-01 拍板：`Agent::run` 是 Send，进程内后台用 `tokio::spawn`（BgManager 已验证）；需要进程退出存活/强隔离时走 cross-process `task-run` v2。Desktop 不能直接 `current_exe()` 拉起 task-run（会启动桌面程序），需定位 `dtcode`、复用 daemon `/daemon/bg` 或进程内方案。`bg:true` 修复，不再返回假成功；定义 `mode × bg` 矩阵（保留非 bg cross_process 同步语义兼容）；cross_process 同样执行深度/plan-mode/信任守卫；父取消联动、子取消独立、进程树终止（Windows Job object/进程组）；并发/扇出/深度/预算上限；审批语义明确（转发 pending_approval 或 fail-closed，不能无人值守卡死）；更新 `subagent` 工具 schema/description 与测试 | OpenCode 后台子代理、Kilo 并行委派、MiniMax 24h 任务 | 14–20h | 3 个后台子代理并行，父 turn 立即继续；取消 A 不影响 B；结果/usage 落库；plan mode/max_depth=0 在两条路径均生效；Desktop/CLI/serve/ACP 各有可用路径 |
| 15.3a **统一子代理状态源与 API** | 明确唯一事实源（建议 task_registry 持久状态 + 进程内事件聚合，daemon BgHub/Desktop TASKS/Subagent 状态统一映射或迁移）；TaskRecord/BgStatus 增补 tokens/耗时/最后活动/结果引用；新增 `/api/subagents`（或与前缀不冲突的命名）与 daemon 路由；shared 模式事件或轮询；Desktop Tauri 命令注册到 `lib.rs::generate_handler!` | Qwen live subagent、Kilo Agent Manager、Orca worker 资源视图 | 10–14h | 三端看到同一状态；取消/结果读取一致；事件/轮询无监听器泄漏；role 列表（core 6 角色 vs Desktop 5 预设）明确统一或区分 |
| 15.3b **子代理运行态 UI** | 扩展 Desktop `TasksPanel`/TUI 任务树（不要重造面板）；WebUI 新增子代理/任务面板并注册 nav；显示运行中/等待审批/完成/失败、角色/模型/耗时/tokens；取消按钮；共享 UI 组件与导出；修正 `onSubagentEvent` payload 契约；zh-CN/en-US 三端 locale 与 parity 测试；键盘/窄屏 | Codex 会话状态、Kilo 看板 | 10–14h | 三端可见/可取消；类型契约测试通过；Tauri 命令在 handler 注册；i18n parity 通过；窄屏键盘测试 |
| 15.4 **回归/集成/E2E** | ACP mock-host JSON-RPC 集成测试；子代理并发/取消/快速任务/事件防护集成测试；Desktop（mock Tauri）与 WebUI 子代理/任务 UI 测试；协议 schema 重生成回归 | 本仓测试范式 | 6–8h | 相关测试全绿；协议类型生成检查通过；`quality:full` 通过 |

**关键设计决策（D-01 先拍板）**：
- 进程内后台与 cross-process 的职责边界；Desktop/WebUI/serve/ACP/TUI 各自走哪条路径；
- 审批通道：后台子代理遇到 Ask 是转发宿主审批、持久化 `pending_approval`，还是按 fail-closed 拒绝并记录；
- `mode × bg` 行为矩阵与兼容策略；不能破坏现有非 bg `cross_process` 同步契约。

### Batch 16：子代理隔离、路由与 worktree 管理（P1，约 84–118h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 16.1a **worktree API/安全加固/所有权** | `Worktree::create` 增加 base ref 参数并用 `git check-ref-format --branch` 校验（拒绝 leading `-`）；分支名改 UUID/pid 防同秒跨进程碰撞；显式所有权清单（worktree id/session/hash/path）替代“任何 `dtcloud/` 分支都算受管”；路径 canonicalize 并必须位于受管根下；git 调用加 hardened env/config（`GIT_CONFIG_NOSYSTEM=1`、`GIT_TERMINAL_PROMPT=0`、`-c core.hooksPath=`、`-c core.fsmonitor=false`、`--`）；异步路径走 `spawn_blocking` + 取消；remove/prune 加 dry-run/脏检查/确认 | Qwen 0.30、Grok Build、Kilo Agent Manager、Orca worktree | 10–14h | 用户自有 `dtcloud/` 分支不被误删；脏 worktree 不被静默删除；并发创建不碰撞；特殊路径/大小写测试；git 注入回归 |
| 16.1b **workspace/sandbox/root 基础设施（重点）** | 修 `worktree_root` 位于 `~/.dtcloud-code` 被沙箱 `PROTECTED_BASENAMES` 无条件保护的问题（移出受保护目录，或仅保护工作区根内的元数据目录）；修 `Sandbox::resolve_path` 对已存在相对路径按进程 cwd canonicalize 的缺陷；修 symlink 祖先逃逸与 `\\?\UNC\` 前缀处理；明确读边界（当前 `check_read` 无工作区读限制，需限制或明确“文件工具只写隔离、读不隔离”的边界）；新增 per-root `Registry`/Sandbox/OS 沙箱/权限门构建；把所有路径工具与 codegraph/LSP 接入 workspace root（当前仅 read/write/edit/glob/grep/bash/ast_*；`ls`/`move_file`/`search_replace`/`apply_patch`/`read_image`/`ranked_find`/底座工具等缺失）；清理/隔离进程全局状态（`DTCLOUD_CODE_PROJECT_ROOT` set_var、cwd、hooks/skills/agents/project instructions/verify/git_workflow）；file locks 使用唯一 owner + 绝对 canonical 路径，并声明跨进程锁不在本批范围；子代理 worktree 的信任语义（受管根是否自动受信） | 本仓 sandbox、Desktop registry_for_root 范式 | 20–28h | 子代理/会话在 worktree 内所有写工具与 bash 均不能越界（或按平台明确边界并有测试）；worktree 内项目指令/skills/hooks 不与其他会话串扰；committed symlink/Windows junction/UNC 测试通过 |
| 16.1c **子代理 worktree 集成** | 子代理参数/声明增加 `worktree: true`（更新工具 schema/frontmatter 解析）；从父 HEAD 或指定 base ref 创建 `dtcloud/<id>`；子代理沙箱/根/registry 绑定该 worktree；子代理 git_workflow 绑定 worktree 路径（当前子代理不继承 git_workflow，需显式 open）；结果返回路径/分支/变更摘要/未提交状态；默认保留、可声明丢弃；非 git 仓库明确报错 | Qwen 0.30、Grok Build、Kilo | 10–14h | 两个子代理并发改同一文件互不覆盖；子代理无法逃出自身 worktree；变更可审阅/清理；单元 + 真实 git 集成测试 |
| 16.2a **子代理路由 v2** | 声明 frontmatter 支持 `provider`（落地解析、校验、构造 provider，需 Agent 携带 provider catalog 或解析 seam）、`model`、`reasoning_effort`、`max_steps`、`tools`、`worktree`；桌面 subagent 路径 parity；错误诊断清晰；更新 `agents.rs`/`agent/config.rs`/`builders.rs`/Desktop `agent_components.rs` 等落点 | Kilo per-subagent model/effort、Codex subagent 配置 | 10–14h | 不同子代理用不同 provider/model/effort；无效配置明确报错；Desktop/CLI 行为一致；测试 |
| 16.2b **fork 子代理 + 用量归因** | `fork` 模式继承父会话裁剪上下文（有 token 上界），与现有最近 6 条模式并存，保持 provenance；扩展 `UsageEntry`（serde default 兼容旧日志）：session/turn/subagent_task/automation 归因字段并贯通 Agent 调用点/子代理/task-run/automation/serve/daemon；rotation/旧日志兼容 | Qwen Fork Subagent | 10–14h | fork 上下文有界且不注入指令；usage 可按子代理/会话归因；旧 `usage.jsonl` 可读；隔离测试 |
| 16.3a **持久化占用 + worktree CLI** | session_store（或独立表）持久化 session↔worktree 映射（owner/session/branch/path/created_at/状态）；新增 `dtcode worktree list/ps/prune/cleanup --json`；显示分支/路径/脏状态/占用/最后活动；`prune` 仅清理受管且无占用/已确认的孤儿；危险操作确认；复用 core `list_managed/remove` | Orca `worktree ps`/cleanup、Kilo Agent Manager | 10–14h | `list` 与 git 状态一致；重启后占用可判断；prune 不误删用户分支/脏工作区；`--json` 可被宿主消费 |
| 16.3b **worktree API 与看板** | core/daemon/serve 暴露 worktree 查询/清理 API（含鉴权）；扩展 Desktop `SessionMenu`（已有入口）并补 WebUI 会话/工作区视图；显示列/操作；shared-ui 组件、i18n、键盘/窄屏 | Desktop SessionMenu 现有范式 | 10–14h | Desktop/WebUI 可管理 worktree；WebUI/daemon shared 可用；测试覆盖 SessionMenu + e2e |
| 16.4 **语义冲突提示与文档** | worktree 只隔离文件，不隔离端口/数据库/共享环境变量/外部服务；UI/文档明确；不自动合并；可选记录常用端口提示 | 跨项目经验 | 4–6h | 并行界面有明确提示；文档更新；不自动合并/不静默覆盖用户分支 |

### Batch 17：持久化、恢复与检索（P1/P2，约 66–90h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 17.1a **write-ahead turn 事件日志** | 新增 `turn_id` 与 append-only `turn_events`（或等价表）：**副作用工具执行前**先持久化 intent（直接 SQLite 事务/`spawn_blocking`，不能依赖 50ms 尽力而为 batcher）；执行后持久化 terminal 事件；非关键/只读事件才可批写；记录 tool call id/工具名/参数摘要/状态/结果引用/大小上限/脱敏；明确 crash 时 in-flight 副作用工具为“unknown/可能已执行”；迁移可重复、旧库无损；DB 权限 0600/0700 | Pi Durable、DSH SessionEventLog、Codex worker resume | 12–16h | 工具执行中途崩溃后能区分 completed/unknown；迁移/崩溃/脱敏/权限测试；不阻塞异步路径 |
| 17.1b **崩溃恢复与 pending 集成** | 复用并扩展现有 pending/resume 链路（`/api/chat/pending`、`/api/chat/resume`、Desktop commands、shared PendingTurnBanner、TUI/REPL）：启动时展示断点、已执行/unknown 的副作用工具；提供 resume/retry/discard；默认不自动重放副作用工具；unknown 必须显式确认；不可只写一份新的并行恢复 UX | Pi Durable、Codex live state | 8–12h | 模拟崩溃后三端都能看到断点并安全恢复；未知工具不被自动重放；测试 |
| 17.2 **`/rewind` 与 `/resume` 模式** | 先定义与现有 `/undo`、`/checkpoint`、`/resume <id>` 的兼容语义（例如保留 `/resume <id>`，新增 `/resume --mode`）；`/rewind [turn]` 需通用截断到 seq 查询与 fork-vs-truncate 决策；checkpoint 元数据补 session_id/turn_id/seq；若要在 serve/Desktop/daemon 提供 `/rewind`，需启用其 git_workflow/auto-checkpoint 并补 host 路径；定义脏工作区/未跟踪文件拒绝与确认规则、ref 校验、禁止静默 `--force`、会话与文件回滚顺序/崩溃处理；命令目录/TUI/REPL/WebUI/Desktop intercept 同步 | Qwen `/rewind`/`/resume` 三模式 | 14–18h | 回退后会话与工作区一致；脏工作区有确认/拒绝；旧 `/resume <id>` 不回归；三端命令测试 |
| 17.3a **会话作用域元数据 + FTS + API/CLI** | sessions/messages 增加 workspace/project 归属（迁移+旧行 backfill 策略）；FTS5 索引/触发器覆盖 title/rewrite/branch/rewind/delete/purge/retention；`dtcode session search <q> --json`；`/api/sessions/search`（带鉴权/范围/limit/脱敏）；WebUI/Desktop 在现有客户端过滤基础上接入服务端搜索；搜索/引用 snippet 脱敏，排除凭据/敏感文件内容 | Kilo `@past-chats`、Orca `search`、OpenHands | 14–18h | 万级消息可检索；跨工作区默认不可见（或显式 opt-in）；删除/回退/分支后索引一致；401/200 路由测试 + 迁移测试 |
| 17.3b **`@session/@worktree` 引用** | 核心展开层（类似 `file_context::expand_file_references`）解析 `@session:`/`@worktree:`，读取范围受当前工作区/沙箱限制；内容用 nonce provenance 包裹为不可信数据；五个调用点（serve/REPL/TUI/Desktop/ACP 若适用）接入；InputArea picker 数据源 + 前后端测试 + i18n | Kilo `@worktrees`、本仓 file_context | 8–12h | 引用解析/范围/注入防御测试；picker 键盘操作与窄屏；五端行为一致 |
| 17.4 **多端切换保持实时输出** | 现状修正：`chat --daemon` 是行式 attach REPL，TUI attach 经 CLI 不可达；Desktop 事件缓冲/回放仅 in_process；shared daemon 模式无事件缓冲；WebUI SSE 无 event id/游标、`TurnHub` 无回放窗口。需先出协议设计（event id 或 `/api/session/events?after=`、保留/溢出语义），修 `main.rs` 路由或明确放弃 TUI attach，补 shared-mode Desktop 缓冲、WebUI SSE 游标回放与 shared-ui/daemon 类型、e2e recovery 断言 | Codex 0.177 live state across switches | 10–14h | 切换/重连不丢流不重复渲染；TUI 行为与文档一致；e2e recovery 覆盖回放 |

### Batch 18：技能/插件/MCP 生态治理（P2，约 52–68h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 18.1a **插件清单 v2 与安装安全** | 严格解析 `plugin.toml`（当前未被消费）：schema version、name/version/description、权限声明（fs/network/env/tools/hooks）、内容哈希；安装/更新展示权限与哈希并批准；pin commit + 记录 source/commit/hash；插件 artifacts 放隔离层并带来源，不能覆盖用户全局 skills/commands；旧安装迁移；`dtcode plugin inspect/update/enable/disable/remove` 清理准确；移除/更新回滚到已批准哈希；`spawn_blocking`；安全校验沿用 15.0b 并补测试 | Codex 插件内容哈希信任、OpenCode 插件治理、DSH 供应链教训 | 14–18h | 未批准/哈希变更不执行；插件不能越界/覆盖用户文件；卸载清理完整；`. / ..`/恶意 URL/符号链接/哈希不匹配测试 |
| 18.1b **插件 hooks 与执行安全** | 给 `HookConfig` 增补 plugin_root/plugin_id/cwd/工作目录与 shell 选择（Windows 兼容）；插件 hooks 绑定插件批准与内容哈希（加载/执行时校验）；执行用 safe_env_subset + 清单声明 env；限制 timeout 上限、输出大小上限、杀进程树；完整工具参数/结果先脱敏；`additionalContext` 以 untrusted provenance 注入；定义失败策略（fail-closed/配置）、审计 hook id/hash/decision；执行时重载/失效；包含 hook 定义在哈希内 | Codex 0.173/0.175 插件 hooks | 12–16h | 未批准/篡改插件不执行？不泄漏 env 密钥；输出洪泛/超时/进程树被测；注入内容带 provenance；Windows shell 可用 |
| 18.2 **Skills 按需触发与 MCP 作用域** | frontmatter 支持 keyword/task 触发（仅来自受信技能元数据，绝不来自仓库内容或 prompt 文本）；`mcp_tools:` 键避免与内置 `mcp_tools` 工具重名；仅激活客户/会话级作用域，受信服务器校验，会话结束/信任撤销清理；依赖 18.3 的池化/懒启动 manager；项目技能/agents/commands 内容信任判定；禁止或门控不受信/插件技能中的 `` !`cmd` `` shell 预处理；记录 token 占用对比 | OpenHands Skills 触发 + `mcp_tools:`、OpenCode skills、Qwen workspace-scoped skills | 12–16h | 未激活不启动 MCP/不占 schema；激活/清理/跨会话隔离；不受信技能不能自动触发或执行 shell；token 对比数据 |
| 18.3 **MCP 管理统一、连接复用与 per-server 策略** | 纠正现状：CLI serve/daemon 进程内已共享 Registry/连接；真实缺口是 Desktop `McpProcessManager` 重复 spawn、Desktop 与 CLI 两套 manager、per-root registry、跨进程无共享、无空闲回收/重连；统一 manager/接入 daemon 或明确只做进程内 + 重连/空闲；pool key = `(server, workspace/canonical root, trust/fingerprint, effective config/auth scope)`；per-server trust 策略在调用前生效；**禁止 MCP env/headers/URL 对不受信/插件条目展开父进程敏感 env**；HTTP MCP SSRF/HTTPS/重定向规则；OAuth 凭据按 workspace 隔离；空闲关闭清理 session/auth state | OpenCode MCP pooling、Codex MCP 共享、Qwen per-server trust | 14–18h | 多会话不重复拉起同 server；跨工作区不共享错误状态；策略拒绝先于调用；env 泄露/恶意插件/跨项目泄漏测试；与 18.2 联动 |

### Batch 19：权限策略、事件自动化与成本可见性（P2，约 42–58h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 19.1 **权限策略 v2 + `policy explain`** | 落点修正：`crates/permission/src/{policy,gate}.rs`（不是 `core/rules.rs`）、`crates/config/src/types/security.rs`、各入口装配（TUI/REPL/serve/ACP/Desktop/daemon/task-run/feishu/wecom）与 `automation_api::DenialCountingGate`；扩展 gate 上下文（provider/session/skill/plugin/tool/调用来源），补全 canonical family/subject（`move_file` source/destination、`apply_patch` 等）；规则支持有序/最后匹配但必须保留**安全底线**：deny/session grant 之外，显式 deny 与危险命令/复合 bash 降级不可被 grant/allow 绕过（当前 grant 在 decide 前短路，需重构）；旧 allow/ask/deny 迁移保持当前行为；`persist_target=project` 必须受信工作区 + 确认；automation/webhook/无人值守禁止 `yolo`/danger 预设（除非显式管理员 opt-in 并审计）；`policy explain` 复用同一内核并脱敏参数；规则维度不能自授权（plugin/skill 规则需批准） | OpenCode 2 ordered permissions + policies、Codex HostToolPolicy、Qwen MCP trust | 16–22h | 规则解释与真实 gate 逐项一致（属性/回归测试）；旧配置兼容；grant 不能绕过 deny/底线；无人值守不挂起/不放宽；各入口 parity 测试 |
| 19.2 **事件驱动 automations（webhook/CI）** | 明确 transport/auth 设计：独立 incoming webhook 路由（不复用 session cookie；不直接默认挂 TCP 公开端口），默认仅 loopback/私网绑定，公网需显式 opt-in + TLS；HMAC-SHA256 原始 body + 时间戳 + 常量时间比较；持久化 replay/idempotency 存储、速率限制、body 大小上限、secret 0600 + 日志脱敏；webhook 只能触发预先创建的 automation ID/事件白名单，不能创建/修改 automation 或指定 `mode_preset`；payload 以 untrusted provenance 注入；run log 记录触发源/event id/脱敏错误；复用 feishu/wecom 的验证模式但不继承默认 `0.0.0.0`；daemon-only opt-in，schema 增 trigger/idempotency/rate-limit 状态；测试 bad HMAC/replay/oversize/rate limit/injection | OpenHands 事件触发、Feishu/WeCom 现有校验范式 | 16–22h | 鉴权失败/重放/超大请求/限流/注入测试通过；默认不暴露公网；不影响现有 cron；审计可查 |
| 19.3 **成本/预算可见性** | 依赖 16.2b 的 `UsageEntry` 归因字段与定价表配置（tokens + 可选估算费用）；按 goal/session/subagent/automation 聚合；TUI/Desktop/WebUI 视图与阈值告警；成本 API 带鉴权/工作区范围；持久化/日志脱敏、DB 0700/0600；不重复造 OTel（已有） | Qwen goal 花费视图、Codex OTel、Orca 资源面板 | 10–14h | 并行子代理/automation 花费可拆解；超预算提示；隔离 HOME/DB 测试；旧日志兼容 |

### Batch 20：持久浏览器自动化（P3，约 22–30h）

| 项 | 现状/做法 | 借鉴 | 工时 | 验收 |
|---|---|---|---|---|
| 20.1a **浏览器会话与安全边界** | 默认隔离临时 profile（0700、系统/应用数据目录、退出清理），持久 profile/连接已有 Chrome 需显式 opt-in + 权限门 + 每 profile 授权/域名限制，默认绝不用用户主 profile；**SSRF 下沉网络层**：CDP Fetch/代理逐请求校验并 pin 解析 IP，校验重定向/子资源/WebSocket/DNS rebinding，拒绝内网/回环/link-local/metadata/CGNAT/保留段与非 http(s)（含 file/data）；浏览器二进制路径校验；临时文件安全创建并清理；终止完整进程树（Job object/进程组 + 取消令牌）；凭据/cookie 不外泄、静态 0600 | Orca browser automation、OpenCode/Playwright MCP 形态 | 12–16h | 重定向到 localhost/页面 JS fetch 内网/DNS rebinding/IPv4-mapped IPv6 测试被拒；清理/权限/进程树测试 |
| 20.1b **页面交互与面板** | 无障碍 snapshot + ref、click/fill/select/wait/screenshot、console/network 日志；写操作非只读并走 permission gate、审计；BrowserPanel 收紧 iframe sandbox（去不必要 popups、URL 校验）或改用受控视图；i18n/键盘/窄屏 | 同上 | 10–14h | 交互/断言/截图可复现；权限门调用与只读标记正确；SSRF 回归；面板安全测试 |

---

## 4. 不建议吸收 / 观察池

| 项 | 处理 | 原因 |
|---|---|---|
| 完整 Orca 编排宿主（跨 agent / 跨主机 worker、mailbox、decision gate、远程 VM/配对、移动端） | 不做 | 与 dtcode 定位冲突；ACP 作为 agent 被宿主驱动更划算 |
| ACP 客户端、Orca 私有 `session/fork/steering/child_update` | 不做（首期） | batch14 RFC 已明确非目标；宿主能力下沉会扩大维护面 |
| TSX/Node 插件运行时（Orca/DSH/OpenCode 式面板、主题、编辑器插件） | 不做 | 引入 JS 运行时与 UI 宿主，供应链风险大；保留 MCP/skills/commands/声明式插件 |
| Slack/Gmail/Google Workspace/Jira/Linear 连接器套件 | 不内置 | 偏通用助理；需要时用 MCP server 或插件接入，避免核心膨胀 |
| Computer Use / iOS/Android 模拟器 | 不做核心 | 独立平台能力，安全面大；外部插件/MCP 更合适 |
| 云沙箱、托管云会话、远程控制/移动端 | 观察 | 与“本地优先/单一静态二进制”定位冲突；ZCode 上传争议是前车之鉴 |
| 语音 | 观察（ROADMAP P3 不变） | ROI 仍低 |
| Aider / Plandex / SWE-agent / Roo Code / Continue | 不跟新特性 | 停更/归档/商业变化；仅保留存量设计参考 |
| Grok Build / ZCode / Kimi / MiniMax 的 UI/定价/远程控制 | 只取能力方向 | 不复制其商业形态；安全与隐私模型需自行验证 |
| Pi 极简 4 工具路线 | 不跟 | dtcode 的 codegraph/LSP/技能/桌面/多端是差异化优势 |

---

## 5. 推荐排期与依赖（评审修订）

| 阶段 | 内容 | 工时 | 依赖/门禁 |
|---|---|---|---|
| **M-1 安全前置** | Batch 15.0（项目配置信任、插件/MCP 凭据热修、Desktop parity） | 28–40h | **先于一切新功能**；安全回归 + `quality:full` |
| **M0 设计冻结** | D-01～D-05 RFC（后台子代理/任务队列、worktree 隔离、插件/策略/信任、ACP S5 证据、turn journal/session 作用域） | 30h | 无；拍板后开工 |
| **M1 Batch 15** | ACP S5、任务队列加固 + task-run v2、后台子代理执行、状态聚合/API、UI、回归 | 56–78h | 依赖 15.0 + D-01/D-04 |
| **M2 Batch 16** | worktree API/安全、workspace/sandbox 基础设施、子代理 worktree、路由 v2/fork/用量归因、worktree CLI/API/看板、冲突提示 | 84–118h | 依赖 15.2；D-02；沙箱安全回归 |
| **M3 Batch 17** | write-ahead journal、崩溃恢复、`/rewind`/`/resume`、会话作用域+FTS、`@session/@worktree`、多端实时输出 | 66–90h | 依赖 D-05；schema 迁移回归；TUI 路由修正 |
| **M4 Batch 18–19** | 插件清单 v2/hooks、Skills 触发/MCP 作用域、MCP 统一/池/策略、权限策略 v2、webhook automation、成本视图 | 94–126h | 依赖 15.0；18.2 依赖 18.3；19.2 依赖 19.1；`quality:full` + 安全审查 |
| **M5 Batch 20** | 持久浏览器自动化 | 22–30h | 按需启动；安全回归 |
| **合计** | | **约 380–512h** | 1 名主线 + 并行智能体约 7–10 周；2 条实现线可压到 5–7 周 |

**先做 15.0**：评审发现的几个信任边界缺口是“现网风险 + 后续功能的地基”，必须先修；同时启动 D-01～D-05 RFC。**M1 完成并验证后**再开启依赖隔离/并行的 M2 与 M4 任务。

---

## 6. 验收指标

1. **安全前置**：恶意项目配置无法放宽权限/沙箱/网络/Provider/插件；不受信工作区项目插件/agents/commands 不生效且有提示；`plugin remove ..`、恶意 URL、符号链接、MCP 密钥 env 展开均被拒；Desktop 写工具过 permission gate 且 worktree 沙箱根正确。
2. **后台子代理**：父代理发起 3 个并行子代理后立即继续；每个子代理有独立 task id 与状态（queued/running/done/error/cancelled）；取消/失败不互相污染；结果 + usage 可查；重启后 registry 可查；`bg:true` 无假成功；plan mode/max_depth=0 在进程内/跨进程均生效。
3. **隔离**：两个子代理在独立 worktree 修改同一文件互不覆盖；子代理无法读写自身 worktree 之外（按平台明确边界并有测试）；清理后 `git worktree list` 无残留；主工作区无影响；worktree 内项目技能/指令不串扰。
4. **可见性**：Desktop/TUI/WebUI 都能看到运行中/等待审批/完成/失败；显示模型、耗时、token；shared daemon 模式不丢状态；状态源统一。
5. **恢复**：模拟工具调用中途崩溃，重启能展示断点（completed/unknown）并提供安全 resume/retry/discard；副作用工具默认不自动重放；`/rewind` 与 `/resume` 不破坏既有命令语义。
6. **检索**：会话 FTS 搜索返回正确结果；跨工作区默认不可见；`@session/@worktree` 内容带 provenance；删除/回退/分支后索引一致。
7. **插件/技能**：未批准插件不能执行 hooks/工具；内容哈希/权限变更会重新要求确认；未激活技能不启动 MCP、不占工具 schema；不受信技能不能自动触发或执行 shell 预处理。
8. **策略**：`policy explain` 与真实 gate 决策一致（含 grant/deny/复合/危险命令）；CI/automation 无人值守场景不会卡在 ask、也不能使用 yolo/danger 预设；旧配置兼容。
9. **自动化/成本**：webhook 鉴权失败/重放/超大/限流/注入测试通过；默认不暴露公网；成本可按 goal/子代理/automation 拆解。
10. **安全不退化**：所有新增文件/终端/浏览器/网络路径继续过 sandbox/permission/SSRF/密钥脱敏；测试不触碰真实 `~/.dtcloud-code`；DB/队列目录权限收紧。

---

## 7. 风险与红线（评审修订）

1. **后台子代理不是 Send 问题，而是生命周期与信任问题**：`Agent::run` 实际 Send（可 `tokio::spawn`）；真正风险是任务队列是本地可写文件通道、跨进程深度/策略/工作区上下文丢失、事件串台、取消/进程树清理、Desktop 不能按 `current_exe` 拉起 `task-run`。D-01 必须逐项拍板。
2. **并行成本**：并行子代理/自动化成倍消耗 token；必须并发上限、扇出上限、预算告警、UI 明示，默认保守。
3. **worktree 不是完整隔离**：端口、数据库、共享环境变量、外部服务仍可能冲突；只在文件层声称隔离，UI 明确提示，不自动合并。且受管 worktree 当前位于沙箱受保护目录，必须先修根路径/保护规则。
4. **插件供应链**：插件 hooks/工具以同用户权限运行；必须版本化、权限声明、内容哈希、显式批准、项目层信任门控、安全 env、输出/超时/进程树限制；不引入第二个 JS 运行时。
5. **自动化 webhook**：默认仅本机/私网、独立鉴权（HMAC + 时间戳 + 重放防护 + 限流 + body 上限）、只触发预建 automation、payload 按不可信数据包裹；`mode_preset` 默认受限、禁止 yolo。
6. **会话检索隐私**：sessions 表需补 workspace/project 元数据后才能做范围过滤；搜索/引用先脱敏、排除凭据；输出到模型的内容按不可信数据包裹，避免 prompt injection。
7. **权限策略不能自相矛盾**：安全底线（显式 deny、危险命令/复合 bash 降级、权限门）必须高于 session grant/allow；旧配置迁移需有行为对拍；无人值守禁止放宽预设。
8. **异步与持久化**：新增等待点传 `CancellationToken`；SQLite/文件 I/O 走 `spawn_blocking` 或异步 API；worktree/git/plugin clone 等同步调用修到异步路径；schema 迁移可重复执行并带旧数据升级回归；i18n 同步 zh-CN/en-US。
9. **跨端协议**：涉及 `StreamEvent`/session/subagent/Tauri command 改动时，按 AGENTS.md 同时检查 Rust、WebUI、Desktop 与 shared-ui 协议类型，补交互测试，跑 `quality:full`；协议生成物（`packages/shared-ui/src/types/generated/`）随 PR 更新。

---

## 8. 参考来源

### 本仓文档/代码

- [batch14_rfc_acp_server.md](batch14_rfc_acp_server.md)
- [coding_agent_product_optimization_2026-10.md](coding_agent_product_optimization_2026-10.md)
- [batch7_rfc_daemon_automations.md](batch7_rfc_daemon_automations.md)
- `crates/core/src/agent/subagent.rs` / `crates/core/src/worktree.rs` / `crates/core/src/session_store/`
- `crates/core/src/plugin_install.rs` / `crates/core/src/hook.rs` / `crates/config/src/types/security.rs`
- `crates/config/src/loader.rs` / `crates/config/src/trust.rs` / `crates/permission/src/{policy,gate,sandbox}.rs`

### 2026-12 外部调研（方向参考，非一手规格）

- OpenCode 文档与 V2 迁移：https://opencode.ai/docs/config/ · https://capitalandcompute.net/blog/opencode-2-0-what-changed · https://www.turboai.dev/blog/opencode-2-versions
- Codex CLI 0.177 变更：https://codex.danielvaughan.com/2026/12/11/codex-v0177-stable-plugin-search-conversation-switching-vim-counts-otel-gateway · https://www.turboai.dev/blog/codex-cli-v0-177-0 · https://codex.danielvaughan.com/2026/05/21/codex-cli-v0133-alpha-subagent-hooks-goal-db-permission-profile-apis-multi-agent-orchestration
- OpenHands：https://docs.openhands.dev/ · https://docs.openhands.dev/sdk/guides/parallel-tool-execution · https://openhands.dev/blog/what-are-coding-agents
- Qwen Code 周报：https://qwenlm.github.io/qwen-code-docs/zh/blog/updates/weekly-update-2026-07-23 · https://qwenlm.github.io/qwen-code-docs/zh/blog/updates/weekly-update-2026-05-21 · https://agentsai.fyi/news/qwen-code-worktree-isolation-session-cap-2026-12-14
- Kilo Code：https://blog.kilo.ai/i/192608130/the-agent-manager · https://agentbreakingchanges.com/tools/kilo-code/v7.7.5
- Goose：https://github.com/aaif-goose/goose
- Pi：https://www.elseif.net/earendil-launches-pi-10-agent-harness-with-durable-session-support · https://explainx.ai/blog/pi-minimal-agent-harness-mario-zechner-guide-2026
- DeepSeek Harness：https://deepseekharness.online/en/intro · https://github.com/deepseek-ai/deepseek-harness
- 国产开源编程 Agent 对比：https://ai.dosa.dev/blog/open-source-coding-agents-chinese-ai-labs
- 开源编程 Agent 盘点（含 Cline/Continue/Aider 状态）：https://treq.dev/compare/open-source-coding-agents · https://caprock.dev/guides/open-source-ai-coding-agents · https://innvesti.com/reports/replit-buys-cline-best-open-source-coding-agents-2026
- 终端/桌面 harness 对比：https://outofcontext.dev/blog/goose-claude-code-opencode-pi/ · https://mysummit.school/blog/en/coding-agents-review-2026

### 下一轮复核

- 建议下次复核：2027-03。复核项：Orca canonical ACP 目录是否已收录 dtcode、OpenCode 2/Codex CLI 插件协议是否稳定、Pi Durable / DSH 事件日志是否成为通用范式、Cline/Continue 生态是否恢复。
