# 编程智能体产品优化计划（2026-10 第二轮对标）

> 建立日期：2026-10-20
> 前序：[coding_agent_product_optimization.md](coding_agent_product_optimization.md)（2026-08-09，Phase 1–4 已全部落地）。
> 数据底座：`reports/oss-bench-2026-10/` 四份对标调研（共 12 个开源项目，全部能力声明附一手 URL）：
> [codex-opencode.md](../../reports/oss-bench-2026-10/codex-opencode.md) ·
> [aider-plandex-qwen-mimo.md](../../reports/oss-bench-2026-10/aider-plandex-qwen-mimo.md) ·
> [popular-ide-agents.md](../../reports/oss-bench-2026-10/popular-ide-agents.md) ·
> [popular-cli-agents.md](../../reports/oss-bench-2026-10/popular-cli-agents.md)。
> 原则：沿用 08 轮「不堆孤立入口」；本轮新增一条来源纪律——**只向活跃项目对标**（见 §1）。
> 所有「现状」均经本仓代码核实（2026-10-20，master `cc6bb8f`），非凭文档推断。

---

## 1. 对标来源换血（2026-10-20 GitHub API 实测）

### 1.1 活跃对标源

| 项目 | 活跃度 | 对标价值 |
|---|---|---|
| Codex CLI | 9–10 月 20 个稳定版，0.163（10-15） | 权限/沙箱/daemon/多智能体，同 Rust 可直接抄 |
| OpenCode | v2.1.1（10-20），1.x+2.x 双线 | Code Mode 默认化、MCP OAuth、权限 UX |
| Qwen Code | 周更，v0.25.3（10-19） | /goal 自主闭环、上下文归因、steering 细节 |
| MiMo-Code | v0.1.15（09-22），仓库当天仍推送 | Token Efficient、/context-limit、蒸馏 |
| Pi（earendil-works/pi） | v1.3.0（10-15），10 月 2–4 天一版 | **codemode 最完整参考实现**、MCP OAuth、cache 保全 |
| DeepSeek Harness（DSH） | v0.2.1-rc.2（10-17），255.6k★ | PTC Mode、一切皆插件、automations |
| Cline | 71.0k★，日更 | 云会话、超大结果缓存分页、compaction 校准 |
| Kilo Code | 27.7k★，周更 | Agent Manager 多代理工作台、run --auto、移动遥控 |
| goose | 55.5k★，v1.55.0（10-16） | MCP OAuth pre-registered clients、cache-safe 组装、安全教训 |
| Zed / OpenHands | 92k★ / 91.4k★ | ACP、Parallel Threads；corrective nudge、verify 证据化 |

### 1.2 降权 / 停用

| 项目 | 事实 | 处理 |
|---|---|---|
| Aider | 2026-05-22 后零提交，release 停在 2026-02 | 只参考存量（repo map tag 清单等） |
| Plandex | 云服务 2025-10-03 关停，仓库停更 | 只参考存量设计（plan 分支、角色 fallback） |
| SWE-agent | release 停在 2025-05-22 | 停用 |
| Roo Code | **已归档关停**（24.3k★） | 停用 |
| Gemini CLI | 个人账号 2026-06-18 停服、商业转闭源 Antigravity（官方 discussion #28017）；**OSS 仓库仍日更 nightly** | 作为工程硬化参考保留，商业动向不再跟 |
| Continue / Tabby / Crush | release 停更或未深挖 | 观察池 |

---

## 2. 相对 08 轮的差集与勘误

### 2.1 强化（多项目独立收敛，可直接立项）

- **Code Mode / 工具编排下沉**：OpenCode 2 默认开启 + Codex 0.162/0.163 + Pi codemode + DSH PTC Mode —— **4 家独立收敛**。本仓切片 1-2 已在 master（见 §3 Batch 7.1，定位是「完备化」非「新建」）。
- **MCP OAuth**：OpenCode 2（PKCE/CIMD/DCR）、Codex `/mcp login`、Pi `pi mcp login`、goose v1.47 pre-registered clients —— 规格可从三个实现拼装。
- **共享后台 daemon + automations**：Codex 0.154→0.163、DSH Web 内置 cron、goose 扩展后台加载、OpenHands automations。
- **权限硬化范式**：gemini-cli v0.59→v0.65 连续四版做同一件事——不受信目录强制只读 settings、fail-closed 工作区信任、受限模式过滤 mcpServers。

### 2.2 勘误（对照本仓代码核实后修正调研结论）

1. ~~输出上限自动续答~~：无同行做全自动；主流是**截断检测**（Pi #10799，print 模式 exit 1）+ **corrective nudge**（OpenHands #17864）。本仓 provider 层目前**无** `finish_reason` 处理（grep 证实），`core/truncate.rs` 的 managed output 只覆盖工具结果——缺口真实存在，但做法按「检测+nudge」而非全自动续答。
2. ~~目标级自主仲裁缺失~~：`core/goal_judge.rs` 已有（2026-07-04，独立 judge 评估停止条件）。真实缺口是 **token 预算封顶 + 停止前 handoff note**（Qwen 2026-08-27/09-17）。
3. ~~工具调用洪水检测~~：`core/loop_guard.rs`（同 `(tool,arguments)` 重复且无进展，第 3 次熔断）+ `core/runaway.rs`（流式退化重复，issue #225）已覆盖大半。MiMo v0.1.15 只剩「**副作用失败后依赖调用 fail-fast**」这一增量。
4. MCP OAuth 有既有资产可复用：`core/src/auth.rs`（Authorization Code 全流程：本地回调 + 浏览器拉起 + token 持久化）+ `core/src/util/atomic.rs`（凭据原子写）。

---

## 3. 分批实施

### Batch 6：低成本高收益（约 4–5 人日）

| # | 项 | 现状与落点 | 借鉴来源 | 做法 | 工时 | 验收 |
|---|---|---|---|---|---|---|
| 6.1 | **MCP OAuth 全链路** | `crates/plugin` MCP stdio/HTTP 客户端无 OAuth | OpenCode v2 docs、Pi #10565、goose v1.47.0、gemini-cli #29081 | PKCE 授权码；客户端注册三级：预注册 → CIMD → DCR；token 刷新；凭据外置（`util/atomic.rs` + chmod 600）；`dtcode mcp login/status/logout`；**发现元阶段接 `core::ssrf`** | 24–32h | 带 OAuth 的远程 MCP 全流程可用；过期自动刷新；SSRF 用例覆盖 |
| 6.2 | **输出截断检测 + corrective nudge** | 无 `finish_reason` 处理 | Pi #10799、OpenHands #17864 | 检测 `finish_reason=length`/输出上限 → 部分输出照常返回 + 注入续写 nudge → 有界重试（≤2 次），组装方式对 prompt cache 友好 | 8–12h | 人造截断场景 turn 不再静默半截结束 |
| 6.3 | **权限 UX 硬化** | permission crate 引擎强、UX 层缺 | gemini-cli #29099/#29583、OpenCode #54839/#56659、Codex #53150/#49353 | ① 不受信目录强制只读加载 `.dtcloud-code` settings（fail-closed）② restricted 模式过滤 mcpServers ③ 按项目 auto-accept ④ 已保存权限可编辑 ⑤ resume/fork 还原权限快照、denied reads 保留 | 16–24h | 不受信目录下设置不生效且有明确提示；resume 后权限状态一致 |
| 6.4 | **sessions.db 损坏自恢复** | 已有 busy_timeout，无损坏恢复 | gemini-cli #29499/#29558、Codex 0.161 #49701 | 启动 `integrity_check` → 损坏则改名备份 + 重建 + 告警 | 8h | 人为破坏库文件后启动自愈并保留告警 |
| 6.5 | 副作用失败依赖跳过 | `loop_guard.rs` 已覆盖重复熔断 | MiMo v0.1.15 | 副作用工具失败后，依赖其输出的调用 fail-fast 并标注原因，不再连环空转 | 4h | 注入场景无连环重试 |

### Batch 7：架构级（每项先出 RFC 再动手）

| # | 项 | 现状 | 借鉴来源 | 做法 | 工时 |
|---|---|---|---|---|---|
| 7.1 | **Code Mode 完备化（切片 3+）** | 切片 1-2 已落地：`crates/tool-codemode`（QuickJS 沙箱）；`[codemode]` 默认关（opt-in 灰度）；只读四件套白名单（read_file/ls/glob/grep）；`include_mcp` 桥——MCP 工具以 `tools.mcp__<server>__<tool>` 进脚本、schema 出请求目录、预算目录 + searchTools 兜底、非只读 MCP 使 codemode 转 write。已知限制：TUI `/mode` 热切重建的 gate 暂不回灌 | Pi codemode（reachesTools/worker admission 限 2/deadline）、DSH PTC（in-memory 复用+沙箱策略）、OpenCode 2 权限联动、Codex 0.162/0.163 ranked search | ① 写工具准入策略：替代只读硬限，逐调用过 permission gate 裁决 ② searchTools 排序增强 ③ 灰度指标（schema token 占用 before/after）→ 评估默认开启 ④ 修 `/mode` 热切 gate 回灌 | 40h |
| 7.2 | **共享后台 daemon（opt-in）+ automations** | serve + SessionManager + `/bg` 已就绪，无常驻跨端共享 | Codex 0.154→0.163 `/daemon`、DSH automations、goose v1.49、OpenHands #17105 | 常驻进程 + TUI/WebUI/Desktop 连接同一批会话与后台任务 + Web 内置 cron automations；**红线见 §5.1** | 40h |
| 7.3 | **Prompt cache 保全** | 无处理：多 Provider 路由切换、工具集变动会打爆上游缓存 | Pi #10853/#10720、goose v1.46.0 append-only turn context | 请求组装 append-only；thinking level / 工具集变更排尾部；serialize 省略 thinking blocks | 16–24h |
| 7.4 | 只读工具并行执行 | dispatch 串行 | Codex 0.163 #52245 | 只读白名单（skill/记忆/历史/搜索类）并发执行 + 结果有序回灌 | 16h |
| 7.5 | compaction 用量校准 | 三阶段 compaction 按字符估算 | Cline v4.1.19 | 用 provider 实报 usage token 按偏差缩放保留量 | 8h |

### Batch 8：生态与体验（按需拉取）

| 项 | 来源 | 工时 |
|---|---|---|
| ACP 适配器——一次接入 Zed/JetBrains/Neovim/Emacs，不自研 fork 先行 | Zed ACP Registry；Cline/Kilo/DSH 均已接 | 24h |
| 超大结果分页读回（managed output 加 `://cache` 式引用 + read 翻页） | Cline v4.1.23/sdk v0.0.89 | 12h |
| 多代理聚合视图（worktree 扇出 + 看板 + PR panel） | Kilo Agent Manager、Zed Parallel Threads | 24–40h |
| @历史会话引用（免 resume 注入上下文） | Qwen 2026-07-30 | 8h |
| 上下文占用归因（/context 按文件/扩展拆解） | Qwen 2026-09-24 | 8h |
| /context-limit 按模型提前 compaction 点并 clamp 真实窗口 | MiMo | 4h |
| goal token 预算封顶 + 停止前 handoff note | Qwen 2026-08-27/09-17 | 8h |
| plan 内容级版本分支（与 ROADMAP Compose Mode 合并评估） | Plandex 存量 | 先评估 |
| 角色级 fallback 链（agent identity 加角色粒度） | Plandex 存量 | 8h |
| repo_map 语言 tag 补齐（Fortran/Haskell/Julia/Zig/Bash） | Aider 2026-05 | 4h |
| `/ok` 快捷确认、`--commit-language` | Aider HISTORY | 4h |
| OSC 7501 程序状态 / OSC 52 远程剪贴板 | Pi、Codex 0.163 | 4h |
| 模型元数据 schema（per-key context/价格，live+bundled fallback） | Pi、goose models.dev | 8h |
| 无人值守 `run --auto`（task_run 延伸，CI 场景） | Kilo | 8h |
| 会话轨迹→记忆蒸馏（auto-distill 已有，补「记忆」形态落 FTS5） | MiMo /dream | 8h |

### 观察池 / 不做

- **语音**：ROADMAP P3 不变（Qwen Live、Gemini Live、OpenCode voice 均已验证方向，dtcode ROI 仍低）。
- **自研 VS Code 扩展**：先走 ACP；OpenCode vscode-v1.0.0 留作后续对标。
- **云端沙箱会话、移动端遥控**：daemon 落地后的二阶项（Cline Cloud sessions、Kilo v7.8 移动遥控）。
- **Aider / Plandex / SWE-agent / Crush**：停更或未核，不作新特性来源。
- **OpenClaw**：自述为通用 AI 助理而非编码智能体，不入对标。

---

## 4. 已具备的竞争基础（本轮对照确认，勿回退）

- 权限/沙箱强于多数对标：三轴门控 + 危险命令黑名单 + landlock/seccomp + Guardian LLM 审查 + SSRF 防护（对标集中仅 Codex 覆盖三 OS 沙箱，OpenCode/Cline/Kilo 无 OS 级沙箱声明）。
- 08 轮成果（steering 队列、TurnStatus 时间线、变更聚合审阅、上下文发现、会话分支）全部在线。
- codegraph 12 工具 / repo_map(tree-sitter) / lsp_query 在对标集中基本独有（Pi/DSH/Cline/Kilo 未见同物）。
- 已对齐生态标准的部分保持跟随即可：AGENTS.md、Skills 目录兼容、MCP 配置兼容（opencode.json/mcp.json）。

---

## 5. 安全与设计红线（本轮新增教训）

1. **常驻服务必须 opt-in、显式生命周期、更新不中断 turn**——Codex 0.157 默认自启 daemon（374MB 常驻 + 每小时自更新强杀进行中 turn）引发 issue #48195 社区强烈反弹，dtcode 做 daemon 时以此为镜。
2. **MCP OAuth 与 SSRF 缓解同步做**（gemini-cli #29081：OAuth 发现元阶段即可被用于内网探测）——实现落在 `core::ssrf` 复用。
3. **审查器自身纳入威胁模型**（goose GHSA-r5pp-p5r8-466r：review 功能经 `git core.fsmonitor` 被任意命令执行）——Guardian / loop_guard 的输入面需专项自查。
4. **不受信目录默认 fail-closed 降级**（gemini-cli v0.59–v0.65 范式）：工作区未建立信任前，settings 不生效、MCP servers 过滤、PATH helper 不执行。

---

## 6. 验收指标

- 20+ MCP 工具场景：system prompt 中工具 schema 占用较基线下降 ≥50%（Code Mode 灰度实测，给 before/after 数据）。
- 截断场景：turn 无静默半截输出，全部有 nudge/重试记录。
- 不受信目录：settings 不生效且有明确 UI 提示；resume 后权限状态与关闭前一致。
- sessions.db 人为破坏后启动自愈并保留告警。
- 同会话连续 turn 的 provider cache hit 率可测量，且路由切换不归零。

---

## 7. 证据边界与维护

- 星数为 2026-10-20 单时点 GitHub API 实测；DSH 建 2 个月 255.6k★ 增速异常，外部引用需注明时点。
- OpenCode「shared daemon」仅二手来源（saascity.io），官方一手未取证；「MCP 上下文膨胀减 69%」单一二手来源，未采信。
- Crush / SWE-agent 仅入表未深挖；herdr / Codewhale / cmux 等 2026 新星仅核活跃度、能力未核。
- codemode 切片 1-2 代码已在 master（`crates/tool-codemode`），CHANGELOG 暂未收录该轮条目——随下个版本发布补记。
- 对标活跃度建议季度复查（下次 2027-01），停更项目及时移出活跃对标源。
