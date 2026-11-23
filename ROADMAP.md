# DTCode Roadmap

> 基于 [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) (Go) 和 [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) (Rust) 的差距分析，规划后续补充方向。

## 已完成里程碑

| 里程碑 | 提交 | 内容 |
|--------|------|------|
| M1 | `897ac6f` | 7 crate workspace, Provider/Tool trait, TOML config, CLI |
| M2 | `f09b6af` | 流式 SSE Agent 循环, Ctrl-C, 权限门控, chat |
| M3 | *(含M1)* | 8 内置工具 (read/write/edit/move/bash/ls/glob/grep) |
| M4 | `8ca2627` | Sandbox, 交互式审批, Bash 安全检查 |
| M5 | `26aa1a1` | MCP stdio + HTTP transport, 工具适配器, 参考插件 |
| M6 | `cda8219` | Compaction, Coordinator, slash commands, serve web |
| 联调 | `7b2054d` | 真实 DeepSeek API 端到端验证通过 |
| TUI | `181444a` | ratatui + crossterm 终端聊天界面 |
| **DTCloud Toolkit** | `ea94e68` | **DTCloud 模块开发工具链（4 工具）+ PostgreSQL + DTCloud-Plus + Flutter** |
| **Agent 优化** | `0d5859a` | reject_tool 去重 / auto_mode 修复 / UTF-8 panic ×6 / session_store 连接复用+竞态修复 |
| **UI 重设计** | `5d002c5` | TUI 语义配色 + 桌面版 VS Code 风格布局 + 设计令牌系统 |
| **并发解耦** | `6521fb4..924c4b0` | 异步 IO 扫荡 + `/compact` 三阶段拆锁（summarize 不持锁）+ `SessionManager` 跨会话真并发（P1 core 池 / P2 serve / P3 feishu / P4 chat REPL）。`Agent::run(&mut self)` 全程未改 |
| **智能模型选择** | 2026-08-02 | **能力漏斗路由 + 失败降级链 + 防误杀三层**（19 阶段闭环）：第一轮（0-12）核心体系——`CoreError::ProviderErrorTyped` 结构化错误分类（16 种 ProviderErrorKind，区分瞬态/能力/配置）→ `provider_error_classify` 共享分类（429/402/400+image 等细分）→ `ModelCapabilities` 能力卡（vision/tool_use/reasoning/long_context + strengths + tier + Evidence 阈值翻转/成功回滚）→ `capability_router` 三步漏斗（①能力过滤②擅长打分③难度匹配）→ `FallbackProvider` 降级链（熔断器 + 上下文兼容校验 + provider 内层重试耗尽才降级）→ `capability_probe`（AI 查询 + 探针实测）→ `capability_log` 运行时采集 + 离线校准 → `provider_setup` 单点注入（chat/serve/feishu/wecom/task_run 全覆盖）→ `dtcode config` 交互式配置（路由预览/校准报告）。第二轮（13-18）深化——熔断器读 `Retry-After` 动态冷却（商汤 1500 次/5h 窗口）→ 能力漏斗接入 `Agent::run` turn → `capability_log` 采集接入 turn 结束 → preset 能力卡版本化（`preset_overrides.json` 远程热更新，解决供应商升级模型导致的 preset 过时）→ `probe_capability_upgrade` 周期探测能力升级（被动回滚 + 主动探测双保险）→ `dtcode config` 交互式添加模型（填→查→测→预览→保存）|

---

## 差距分析：AtomCode 有而我们缺的

### 🔴 高价值差距（核心能力缺失）

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 1 | **代码图谱工具 (8个)** | `list_symbols` `read_symbol` `find_references` `trace_callers` `trace_callees` `trace_chain` `file_deps` `blast_radius` | ✅ | `crates/tool-codegraph/`，8 工具全注册，含 lsp_query(definition/hover/references/callHierarchy/diagnostic)——diagnostic 为 2026-09-03 Batch 3 C3 补真（此前文档声称有而实现无，已修正） |
| 2 | **Web 工具 (2个)** | `web_search` `web_fetch` | ✅ | `crates/tool-builtin/src/web_fetch.rs` + `web_search.rs`，工具注册于 `all_builtins` |
| 3 | **Session 持久化** | SQLite 持久化，`/resume` `/undo` `/compact` `/clear` `/cost` `/sessions` | ✅ | `crates/core/src/session_store.rs`(SQLite), 所有 slash 命令在 `cli/commands/chat/handlers.rs` |
| 4 | **search_replace 工具** | 批量多行多站点替换 | ✅ | `crates/tool-builtin/src/search_replace.rs`，工具注册于 `all_builtins` |

### 🟡 中价值差距（体验与生态）

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 5 | ~~**Skills 系统**~~ | ✅ **已实现**：`SKILL.md` + frontmatter（6 字段 name/description/disable_model_invocation/user_invocable/argument_hint/allowed_tools）+ namespace `foo:bar` 命名空间，加载自 `~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`，`use_skill` 工具 + `/skill` 菜单 slash。6 阶段 expand 协议（`$ARGUMENTS[N]`/`$N`/`$ARGUMENTS`/`${CLAUDE_SESSION_ID}`/`${CLAUDE_SKILL_DIR}`/`` !`cmd` ``）。per-skill tool ACL 真接 permission gate | `crates/core/src/skills.rs` + `tool-builtin/src/use_skill.rs` |
| 6 | ~~**change_dir 工具**~~ | ✅ **已实现**：`change_dir` 工具，切换 agent 工作目录 + 更新 sandbox workspace_root | `tool-builtin/src/change_dir.rs` |
| 7 | ~~**auto_fix 工具**~~ | ✅ **已实现**：自动 lint/typecheck → 解析错误 → 逐个修复 → 重复直到干净 | `tool-builtin/src/auto_fix.rs` |
| 8 | ~~**项目指令文件**~~ | ✅ **已实现**：多层 `AGENTS.md`（全局 `~/.dtcloud-code/AGENTS.md` + 工作区 `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md` 向上查找双层合并），生态标准兼容（Codex/Cursor/Cline/ZCode/OpenCode）| `crates/core/src/project_instructions.rs`（322 行） |
| 9 | ~~**永久记忆**~~ | ✅ **已实现**：SQLite + FTS5 BM25 检索，跨 session 持久化 `remember`/`recall`/`forget` 工具 | `crates/core/src/memory.rs` + `crates/memory/` |
| 10 | ~~**多 Provider 预设**~~ | ✅ **已实现**：Claude（独立 `provider-claude` crate，Anthropic Messages API 真实现）/ DeepSeek / GLM / Qwen / Ollama / SiliconFlow 预设 | `crates/core/src/provider_presets.rs` + `crates/provider-claude/` |
| 11 | ~~**后台 Session**~~ | ✅ **已实现**：`/bg` 多任务并行，tokio task 后台运行，`/bg list`/`/bg N`/`/bg drop N` | `crates/core/src/bg_session.rs` + `cli/src/commands/chat/handlers.rs` |

### 🟢 低价值差距（锦上添花）

| # | 特性 | AtomCode | 我们 |
|---|------|----------|------|
| 12 | OAuth 登录 | AtomGit OAuth 一键 | ✅ `dtcloud-code login/logout` 子命令，Authorization Code 流程（本地回调 server + 浏览器打开 + code 换 token），token 存 `~/.dtcloud-code/auth.json`（chmod 600），多 issuer 支持 |
| 13 | 图片/VL 预处理 | Ctrl+V 粋试截图 + OCR | ✅ `read_image` 工具（base64+元数据+PNG/JPEG 尺寸解析），TUI Ctrl+V 剪贴板图片粘贴（xclip/wl-paste/pbpaste），chat `/image <path>` slash 命令 |
| 14 | Daemon 模式 | HTTP/SSE API server | ✅ serve 已接入 Agent（`/api/chat` 真实跑 agent，`/api/tools` 列工具） |
| 15 | Plugin 安装 | `/plugin install <git-repo>` | ✅ `dtcloud-code plugin install|list|remove` 子命令 + chat 内 `/plugin` slash；clone 到 `~/.dtcloud-code/plugins/`，surface skills/commands，读 `plugin.toml` MCP 配置 |
| 16 | 首次运行向导 | 3 步交互式 | ✅ 3 步向导（语言+Provider 预设+确认），幂等跳过，cwd 只读时回退 `~/.dtcloud-code/config.toml` |
| 17 | Bash 后台任务 | `run_in_background: true` | ✅ detached spawn + `~/.dtcloud-code/bg/<pid>.log` |

---

## 补充计划（4 个 Phase）

### Phase 1：代码图谱 + Web 工具（最大价值提升）

**新增 10 个内置工具**，让 agent 真正能"读懂"代码库：

| 工具 | 功能 | 实现方式 | 依赖 |
|------|------|----------|------|
| `list_symbols` | 列出文件/目录中的符号（函数/类/常量） | regex/文本匹配（**非 tree-sitter**；真实 tree-sitter 仅 `repo_map` 使用，见下方档 4） | 正则 + 语言规则 |
| `read_symbol` | 读取单个符号的完整定义 | 基于 `list_symbols` 行范围切片 | 复用 `read_file` |
| `find_references` | 查找符号的所有引用位置 | 全词匹配 + 上下文 | 复用 `grep` |
| `trace_callers` | 反向调用图 BFS | regex/文本调用图（非 tree-sitter） | 复用 grep |
| `trace_callees` | 正向调用图 BFS | regex/文本调用图（非 tree-sitter） | 复用 grep |
| `trace_chain` | 两点间最短调用链 | 双向 BFS | 复用调用图 |
| `file_deps` | 文件依赖图（import/use 分析） | 正则 + 语言规则 | 正则 |
| `blast_radius` | 变更影响面分析 | `find_references` 传递闭包（regex） | 复用 |
| `web_search` | 网页搜索 | SearXNG / DuckDuckGo API | `reqwest` |
| `web_fetch` | 抓取网页转 Markdown | HTTP GET + HTML→Markdown | `reqwest` + `html2text` |

**新增 crate**：`crates/tool-codegraph/`（代码图谱工具集）

**预估工时**：4-6h

### Phase 2：Session 持久化 + search_replace + change_dir + auto_fix

| 功能 | 实现要点 |
|------|----------|
| Session 持久化 | `~/.dtcloud-code/sessions/<project-hash>/<id>.jsonl`，每次 turn 追加写入 |
| `/resume` | 列出历史 session，选择恢复 |
| `/undo` | 回退到指定 turn，从 session 文件重放 |
| `/clear` | 清空当前 session 消息，保留 session ID |
| `/compact` | 手动触发上下文压缩 |
| `/cost` | 累计 token 统计显示 |
| `/session` | 新建干净 session |
| `search_replace` | 多文件批量替换，支持 regex + `$1`/`$2` capture group |
| `change_dir` | 切换 agent 工作目录，更新 sandbox workspace_root |
| `auto_fix` | 运行 lint/typecheck → 解析错误 → 逐个修复 → 重复直到干净 |

**预估工时**：3-4h

### Phase 3：Skills + 项目指令 + 永久记忆 + 多 Provider 预设

| 功能 | 实现要点 |
|------|----------|
| Skills 系统 | `SKILL.md` + YAML frontmatter（name/description），加载自 `~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`，`use_skill` 工具，`$` 菜单触发 |
| 项目指令 | `.dtcloud-code.md` 文件，内容注入 system prompt，项目级约定（技术栈/代码风格/命令） |
| 永久记忆 | `~/.dtcloud-code/memory/` 目录，`remember`/`forget`/`memory` 工具，BM25 检索 |
| Provider 预设 | 内置 Claude/GLM/Qwen/Ollama/SiliconFlow 配置模板，`/provider` 命令管理 |

**预估工时**：3-4h

### Phase 4：后台 Session + Bash 后台 + 首次向导 + Plugin 安装

| 功能 | 实现要点 |
|------|----------|
| `/bg` 后台 Session | 最多 16 槽位，tokio task 后台运行，`/bg list`/`/bg N`/`/bg drop N` |
| Bash 后台 | `run_in_background: true` → `tokio::process::Command` detached，返回 PID + log path |
| 首次向导 | 3 步交互：语言选择 → Provider 配置 → 完成 |
| `/plugin install` | git clone 到 `~/.dtcloud-code/plugins/`，加载 skills/commands/hooks |

**预估工时**：2-3h

---

## 优先级总结

| 优先级 | Phase | 核心交付 | 预估 |
|--------|-------|----------|------|
| 🔴 P0 | Phase 1 | 代码图谱 8 工具 + Web 2 工具 | 4-6h |
| 🔴 P0 | Phase 2 | Session 持久化 + search_replace + auto_fix | 3-4h |
| 🟡 P1 | Phase 3 | Skills + 项目指令 + 永久记忆 + 多 Provider | 3-4h |
| 🟢 P2 | Phase 4 | 后台 Session + Bash 后台 + 向导 + Plugin 安装 | 2-3h |

**总计**：~12-17h，新增约 15 个工具 + 6 个子系统，代码量预计从 4800 行增长到 ~10000 行。

> Phase 1-4 已全部完成（含低价值差距 #12-#17）。实际代码量 9187 行，25 个内置工具，9 个 CLI 子命令。

---

## Phase 5：体验深化与遗留联调（✅ 已完成）

Phase 4 落地后发现若干子系统已实现但未完全联调，或体验可进一步打磨。本阶段聚焦"接线 + 流式 + 检索质量"。

| # | 特性 | 状态 | 落地 commit | 实现要点 |
|---|------|------|------------|----------|
| 5.1 | **serve SSE 流式输出** | ✅ 完成 | `ba6b97a` + `serve.rs:121` | `/api/chat/stream` 返回 `text/event-stream`，Agent 通过 `swap_chunk_sender` 注入 `mpsc::Sender<StreamEvent>`，事件类型 `text` / `tool_call` / `tool_result` / `done` / `error`；前端 HTML 内嵌 JS 解析 SSE；`/api/chat` 保留作非流式回退 |
| 5.2 | **`/bg` 接入 chat slash** | ✅ 完成 | `crates/cli/src/commands/chat/handlers.rs:50` | chat 循环持有 `Arc<Mutex<BgManager>>` + `bg_tx`；`/bg <prompt>` / `/bg list` / `/bg drop N` 全部接通，help 文案已更新 |
| 5.3 | **memory BM25 检索** | ✅ 完成（做法优于规划） | `crates/memory/src/lib.rs` | **直接用 SQLite FTS5**：`entries_fts` 虚拟表 + INSERT/UPDATE/DELETE 触发器同步，`MATCH ?1 AND ?2 ORDER BY rank LIMIT 5`。比自建倒排索引省事、准确度更高（FTS5 内置 BM25 评分），查询为空时回退到 `updated_at DESC LIMIT k` |
| 5.4 | **coordinator planner+executor 联调** | ✅ 完成（含安全修复） | `crates/cli/src/commands/mod.rs:163` | `--planner` flag 接入 `Coordinator::with_gates`，planner + executor 双 session 互不污染 prefix cache；修复了之前 `--planner` 绕过 permission + sandbox 的安全 bug（planner 可读 `~/.ssh`，executor 可写 `/etc/passwd`），现统一 `build_permission_gate` + `build_sandbox` 覆盖两条路径 |

### Phase 5 期间同步落地的测试质量改进

| commit | 内容 |
|--------|------|
| `bd71955` | resolve all clippy warnings |
| `4b5fbc8` | test 覆盖扩到 304 个（tool-builtin / tool-codegraph / config） |
| `d170b8b` | bug fixes + integration tests |
| `ba6b97a` | cli lib target + `blast_radius` rust fixes + SSE data-no-space（`5.1` 的一部分） |
| `53ecb2f` | env-var isolation in config tests + session_id 唯一性 + plugin MCP integration tests |
| `747f431` | serialise env-mutating credentials tests（mutex + RAII guard 恢复 HOME） |

测试总数从 M6 后的稳定基线增长到 361。

---

## 参考项目

- [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) — Go 版，config/plugin-driven 架构参考
- [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) — Rust 版，代码图谱/Skills/Session/多 Provider 参考

## Phase 6：对标 OpenCode 体验深化（✅ 已完成）

基于与 OpenCode 的差距分析，聚焦"体验核心 + 差异化 + 重投入"三梯队。

### Phase 6a — 体验核心（✅ 已完成）

| # | 特性 | 状态 | 落地 commit | 实现要点 |
|---|------|------|------------|----------|
| 6.1 | **Plan/Build 双模式 TUI 切换** | ✅ 完成 | `a2b50b1` | Tab 键切换；Plan 模式隐藏 4 个写工具（write_file / edit_file / move_file / bash），同时在 system prompt 注入 read-only 提示；Build 模式恢复完整 registry。生产代码层加 `Registry::excluding`、`Session::replace_system_message`、`Agent::set_tool_registry` / `set_system_prompt` 等 API。 |
| 6.2 | **`@文件引用`** | ✅ 完成（含 2 个 bug 修复） | `b54eb84` | TUI 输入 `@` 触发 picker：fuzzy substring 匹配 `load_project_files()` 缓存的文件列表，↑↓ 选择、Enter/Tab 选中、Esc 取消、Backspace 退格。新增 `App::picker_anchor` 字段追踪 `@` 位置以正确 splice 文本。**bug 修复**：(1) `@` 字符原本未插入 input；(2) Enter/Esc 不清除 input 中的 `@<query>` 残留。配套 5 个 e2e test 覆盖完整状态机。 |
| 6.3 | **`todowrite` agent 工具** | ✅ 完成（含 2 个 bug 修复） | `cd7829b` | tree 结构 id（T1、T1.1、T1.1.1），持久到 `~/.dtcloud-code/todos/<session>.json`，支持 add / list / complete / remove / subtask。**bug 修复**：(1) `remove` 用 `t.id.starts_with("1.")` 误删 id 数字前缀相同的 sibling（"10" / "11" / "100"）；(2) `next_child_id` 同样会误算，把 grandchild（"1.1.1"）算作 direct child。新增 `is_subtask_of`（严格前缀 + 点分隔）和 `is_direct_child_of`（仅 direct child）两个谓词；配套 10 个 unit test。 |
| 6.4 | **`/undo` `/redo` 文件回滚** | ✅ 完成 | `crates/core/src/undo.rs` | 每次写操作前快照文件内容到内存 + 路径映射栈；`/undo` 还原上一个写操作、`/redo` 重新应用。配套 6 个原有 test 全过。chat 内 `/undo` / `/redo` / `/changes` slash 已接通。 |

**Phase 6a 期间同步落地的质量改进:**

| commit | 内容 |
|--------|------|
| `b54eb84` | 6.2 picker bug 修复 + 5 个 e2e test |
| `cd7829b` | 6.3 todowrite 谓词修复 + 10 个 unit test |

测试总数从 363 增长到 378（+15）。

### Phase 6b — 差异化（~5h，P1）

| # | 特性 | 实现要点 |
|---|------|----------|
| 6.5 | **文件变更追踪 + diff 可视化** | ✅ 完成 | `crates/cli/src/tui/{state,ui,app}.rs` | 变更追踪后端早已是 git-centric（`git_workflow.rs`，auto-commit + `/undo`=`git reset`）。本档补 TUI 前端：Ctrl+O 打开大尺寸 diff 面板，unified diff 按 marker 着色（`diff --git`/`index ` 品红、`+++`/`---` 黄、`@@` 青、`+` 绿、`-` 红、`Only in `/`Binary files` 暗灰、context 灰）；Tab 切换 Diff ↔ Log 视图（切回 Diff 时重新拉 `git_workflow::diff()` 保持新鲜）；↑↓/PgUp/PgDn/Home/End 滚动，Esc/q 关闭。打开时刷新 diff 快照；面板打开期间导航键独占（不回灌 chat input）。新增 `ChangesView` 枚举 + `diff_text`/`diff_scroll` 字段，渲染器按行高 clamp scroll，无新依赖 |
| 6.6 | **`AGENTS.md` 自动生成** | `dtcloud-code init` 命令：agent 分析项目结构（list_symbols + read 关键文件）生成 `.dtcloud-code.md` 约定文件 |
| 6.7 | **外部编辑器集成** | chat 内 `\e` 或 `/editor` 触发 `$EDITOR` 写长消息，临时文件回读 |
| ~~6.8 `apply_patch` 工具~~ | ✅ **已实现**：应用 unified diff patch，支持 hunk 定位 + 模糊匹配；归入 `edit` 家族受双轴审批约束。第 19 个内置工具。 |

### Phase 6c — 重投入（~12h，P2）

| # | 特性 | 实现要点 |
|---|------|----------|
| 6.9 | ~~**LSP 集成**~~ ✅ **已实现** | `crates/tool-codegraph/src/lsp_query.rs`(448→行) | 手写 stdio JSON-RPC LSP 客户端(非 tower-lsp,功能等价零额外依赖)。`detect_lsp()` 按扩展名派发 rust-analyzer/typescript-language-server/pyright-langserver/gopls。支持 4 类查询:`definition`/`hover`/`references`/`call_hierarchy`(incoming+outgoing,两阶段 prepareCallHierarchy→incomingCalls/outgoingCalls,解析 `CallHierarchyItem[]` + `SymbolKind` 映射)。完整 Initialize→initialized→didOpen→query→shutdown→exit 生命周期。第 21 个内置工具,归入 codegraph 家族。`which` 预检 + 安装提示 |
| ~~6.10 子代理系统~~ | ✅ **已实现**：`subagent::Subagent` 工具，主代理 spawn 子任务（共享 sandbox/gate/registry），结果回灌。第 20 个内置工具。原 ROADMAP 描述的 `@general`/`@explore`/`@scout` 命名角色尚未区分，当前是通用单 agent spawn。 |
| 6.11 | ~~**SQLite 持久化**~~ ✅ **已实现** | `crates/core/src/session_store.rs` + `memory.rs`(均 rusqlite `bundled`) | Session:`~/.dtcloud-code/sessions.db`,表 `sessions`(id/project/created/updated/preview)+`messages`(session_id/turn/role/content JSON),`with_db` 封装,`append_message`/`load_session`/`list_sessions`/`delete_session` 全套。Memory:`~/.dtcloud-code/memory.db` + FTS5 虚拟表 `entries_fts`(BM25 评分 + 触发器同步),`MATCH` 查询空时回退 `updated_at DESC`。JSONL 已废弃,`compaction.rs` archive 仍用 jsonl(冷数据归档,合理) |

**Phase 6 总预估**：~23h，完成后对标 OpenCode 核心体验。

- [OpenCode](https://opencode.ai) — 体验对标参考（Plan/Build、@文件、LSP、子代理）
- [D1Box Codex](https://gitee.com/d1box/codex) — 参考项目

---

## Phase 7-28：七家对照持续对齐（✅ 已完成）

延续 Phase 6 的七家对照方法论，按 ROI 排期逐项对齐。每个阶段独立 commit + 全量 test 验证。详见 `AGENTS.md`「最近进度」段完整记账。

| 阶段 | 项 | 对标 | 工时 | 测试增量 |
|------|-----|------|------|----------|
| 2 | Provider 补齐 Claude/Ollama | AtomCode | — | +21 |
| 3 | `/effort` reasoning 强度控制 | OpenAI/Claude | — | +8 |
| 4 | 嵌套子代理 + depth 配置 | Qwen | — | +5 |
| 5 | vision_model 自动选择 | MiMo/OpenCode | — | +17 |
| 6/7 | LSP callHierarchy + 进程池 | AtomCode | — | +5 |
| 8/9 | Remote Workspace 档A(SSH bash)/档B(7 FileSystem proxy) | ZCode/Codex | ~3h+~8h | +16+30 |
| 10 | `/distill` workflow packaging | MiMo | ~3h | +5 |
| 11 | auto-distill 会话启动触发 | MiMo | ~2h | +12 |
| 12 | Plan/Build 双主代理档A(plan 落盘+`/plan exit`+拒子代理) | OpenCode | ~4-6h | +17 |
| 13 | ask_user 工具(agent 主动问用户) | OpenCode | ~3h | +15 |
| 14 | Plan/Build 档B 軚量(plan_exit 工具+explore 子代理放行) | OpenCode | ~4-6h | +12 |
| 15 | Edit History 逐文件裁决(git checkout HEAD+TUI Files 视图+`d`/`a`键) | ZCode | ~5-7h | +7 |
| 16 | LSP diagnostic 查询类型(pull-based `textDocument/diagnostic`) | AtomCode | ~3h | +10 |
| 17 | Plan/Build 档B 重型第一档(per-agent identity+5 native 预设+`/agent` slash) | OpenCode | ~8-12h | +14 |
| 18 | per-agent provider 隔离真重建(`AgentIdentity.provider`+`set_provider`热替换) | OpenCode | ~3h | +2 |
| 19 | agent 即配置真文件加载(`.dtcloud-code/agents/*.md`+OwnedAgentIdentity) | OpenCode | ~6h | +24 |
| 20 | Hook 引擎档A 軚量(HookEvent+HookConfig+matches_tool+matching_hooks 纯数据层) | AtomCode | ~3h | +21 |
| 21 | Cross-batch loop guard(防 agent run loop 卡死机制+run loop 接入) | AtomCode | ~4h | +11 |
| 22 | Skill expand 协议軚量(6 阶段占位符替换对标参仓 `Skill::expand`) | AtomCode | ~4h | +14 |
| 23 | Skill frontmatter 多字段+namespace(4 字段+`foo:bar` 命名空间+BTreeMap deterministic) | AtomCode | ~5h | +23 |
| 24 | per-skill tool ACL 真接 permission gate(`<!--skill-acl:-->`标记+run loop 白名单检) | AtomCode | ~4h | +9 |
| 25 | reasoning_content 流式 emit 路径轩量(Chunk::ReasoningDelta+provider 解析+serve SSE) | AtomCode | ~4h | +8 |
| 26 | agent 输出后自验证提示(should_verify 纯逻辑+inject_verify_prompt+run loop 接入) | AtomCode | ~4h | +9 |
| 27 | `/skill` 菜单 UI(chat REPL+TUI 两处 slash 拦截+列表+调用) | AtomCode | ~3h | 0 |
| 28 | Context 窗口管理/工具输出截断轩量(truncate_output+post_process_tool_results+run loop 接入) | AtomCode | ~4h | +45 |

**Phase 7-28 总计**：~80-100h，新增 ~250 单元测试（workspace 759 → 964）。全量 `cargo test --workspace` 0 failed，`cargo clippy --workspace --all-targets` 零新 warning。

> 2026-08-02 状态更新：workspace **1804** 测试全过、clippy `-D warnings` 零警告、fmt 干净；CI 五道门（fmt/clippy/udeps nightly/codespell/cargo deny）全绿，desktop src-tauri 后端 `cargo check` 已纳入 CI。后续 6 个 commit 见 CHANGELOG「工程质量与安全修复」节。

### 剩余候选（重型，ROI 存疑，开做前需与用户确认范围）

| # | 项 | 工作量 | 简述 |
|---|---|---|---|
| 🔵 6 | Remote Workspace 档C | ~40-60h | 对标 Codex exec-server Noise+WebSocket+pty 全套。档A+B SSH proxy 已覆盖终端 REPL 核心需求，真差异是公网中继多 environment 注册（Codex 云服务需求，非本仓终端 REPL 需求） |
| 🟡 8 | 档B 重型后续三选一 | 各 ~6-32h | ① 真双 agent 实例并存可热切换 ② ~~Hook 引擎完整执行器~~ **轻量已接线（2026-08-01）**：executor 早已完整（pre/post tool + user-prompt，script 经 tokio::process 执行），本轮补上 `hooks.json` 加载（`~/.dtcloud-code/hooks.json` + 项目 `.dtcloud-code/hooks.json`）+ `AgentFactory` 统一注入；重型 webhook 路由/async_batcher 仍留档B ③ ~~`/skill` 菜单 UI 的 TUI 面板~~ **已实现**（`tui/app.rs` `skill_picker` + `handle_skill_picker_key`，列表选择+Enter 调用） |

---

## Phase 6a 增量交付（对话控制 + 只读审查）

对标 AtomCode 的低成本 / 高 ROI 项，本轮已落地。内置工具数 19 → 20，slash 命令数 8 → 11。

| # | 特性 | 状态 | 落地点 |
|---|------|------|--------|
| 6a.1 | **`/cost` `/compact` `/context` slash** | ✅ | `chat/handlers.rs` + 新增 `Agent::token_usage`(已有) / `compact_session` / `context_stats` + `compaction::default_archive_dir` |
| 6a.2 | **`code_review` 工具** | ✅ | `tool-builtin/src/code_review.rs`（第 20 个内置工具，只读：收集 git diff + 注入三优先级审查框架 correctness>security>reliability） |

测试：`tool-builtin code_review` 7/7、`core compaction` 6/6，clippy 零警告。

---

## 对标 AtomCode 剩余差距（待办，按优先级）

### 🔴 P0 — 工具能力短板

| 项 | 说明 | 归属 |
|----|------|------|
| ~~`ast_grep` 工具~~ | ✅ **已完成 2026-07-03**（第 4 档，Aider Repo Map 路线）— 见下方"七家对照排期"第 4 项。**未做成 ast-grep 二进制 wrapper，而是 Aider 原教旨的 `repo_map` 工具**：tree-sitter 真实 AST tag 提取 + 文件级引用图 + PageRank 排序 + token 预算渲染 + 进程级 mtime 缓存。补的是"模型看不到仓库结构"这个根问题，比 ast-grep 的"按 pattern 搜代码"价值更大。 | `tool-codegraph` crate |
| ~~`open_file` 工具~~ | ✅ **已完成（commit `5a71bcb`）**：跨平台 `xdg-open`/`open`/`wslview` 派发，WSL 自动检测；detached spawn 不阻塞；6 个 unit test。第 21 个内置工具。 | `tool-builtin` |
| ~~Tool 系统形式化~~ | ✅ **已完成 2026-07-26**（commit `9b8c0e32`）：输出分层存储（managed output，超大结果落盘+摘要，`[output].retention_threshold_bytes`）；stale rejection（Registry 版本号，LLM 轮次前捕获、执行时校验）；scoped registration（`push_scope`/`pop_scope`）；toModelOutput 投影层。对标 OpenCode V2 Tool Definition + Output Bounding 设计。 | `crates/core/src/tool.rs`, `dispatch.rs`, `truncate.rs` |
| ~~TUI/UX 全面重设计~~ | ✅ **已完成 2026-07-26**（commits `e4ca6cfd`/`e1198ea6`）：鼠标支持（点击标签页/面板/模式切换）；快捷键栏（VS Code 风格底部状态栏）；语法高亮（syntect，100+ 语言）；可折叠文件树（↑↓ Enter @搜索）；底部面板实时数据（Bash输出→Terminal，工具结果→Output/Problems）；浅/深色独立色板重映射；斜杠命令补齐（`/loop` `/app` `/usage`）；帮助面板更新。WebUI 重构（移除死编辑区、10个实际侧栏面板、底部面板、命令面板 Ctrl+P、引导空状态）。三端统一设计令牌。 | TUI: `app.rs` `ui.rs` `theme.rs` `markdown.rs` `event.rs` `widgets.rs` `state.rs`; WebUI: `App.tsx` `ChatPanel.tsx` `CommandPalette.tsx` `SidebarPanel.tsx` `BottomPanel.tsx` `StatusBar.tsx` `styles.css`; Design: `tokens.json` `globals.css` `tailwind.config.ts` |
| ~~企业微信集成~~ | ✅ **已完成 2026-07-26**（commit `9b8c0e32`）：`dtcode wecom` 子命令，复用 SessionManager 架构，企微群机器人消息→Agent处理→webhook回复，`WECOM_WEBHOOK_URL` 环境变量。 | `crates/cli/src/commands/wecom.rs` |

> **文档债纠正**：此前 README/ROADMAP/CHANGELOG 三处称 `list_symbols` 是 "tree-sitter AST" 实现——当时**不实**（全为 regex/文本匹配，`repo_map` 是首个真实 tree-sitter 使用点）。**已兑现（2026-09-03，Batch 3 C1）**：list_symbols/read_symbol/find_references/trace_callers/trace_callees/trace_chain 全部升级为 tree-sitter AST 精确提取（共享 `ast.rs` 层），README/CHANGELOG 文案同步修正，至此文档与实现一致。

### 🔴 分级安全模型（对标 Codex v3 源码核对 + ZCode）

> **核对说明（2026-07-02）**：已直接读 `openai/codex` 源码核对（非凭文档/记忆）。结论：我们的三档×三档**只对齐了 CLI 入口 flag**，Codex 引擎层远比这复杂。下面分两层记账——已对齐项 vs 真实差距。

#### ✅ 已对齐 CLI 入口（与 Codex 源码枚举一致）

| 项 | Codex 源码出处 | 我们的实现 |
|----|---------------|-----------|
| `SandboxMode::{ReadOnly, WorkspaceWrite, DangerFullAccess}` | `utils/cli/src/sandbox_mode_cli_arg.rs` → `protocol::config_types::SandboxMode` | `permission/src/modes.rs`（变体名/kebab-case 完全一致）|
| `--approval-mode {Untrusted, OnRequest, Never}` | `utils/cli/src/approval_mode_cli_arg.rs` → `AskForApproval::{UnlessTrusted, OnRequest, Never}` | `permission/src/modes.rs`（Codex 首变体叫 `UnlessTrusted`，语义=命令在受信集内才免问；我们叫 `Untrusted`，命名需对齐）|
| `.git` 等受保护元数据 | `protocol/src/permissions.rs` `PROTECTED_METADATA_PATH_NAMES = [".git",".agents",".codex"]` | `sandbox.rs` `PROTECTED_BASENAMES = [".git",".hg",".svn",".dtcloud-code"]`（覆盖更广，但缺 `.agents`）|

#### 🔴 真实差距（Codex 引擎层，我之前严重低估）

| Codex 能力 | 源码 | 我们现状 | 优先级 |
|-----------|------|---------|--------|
| ✅ **`NetworkSandboxPolicy`（Restricted/Enabled）** — 独立的网络轴，按 host+协议拦截出站流量 | `permissions.rs` + `NetworkApprovalContext{host,protocol}` | **已完成 `ea62280`（2026-07-04）**。`permission/src/network.rs`：`NetworkSandbox` trait（core）+ `NetworkPolicy`（permission）双方法 `check_url`/`check_command`；`NetworkMode::{Enabled,Restricted,Disabled}`，Restricted 按 scheme allow-list + host glob allow/deny；bash 嗅探 curl/wget/ssh/scp/git clone/pip/npm/cargo 等；4 处接线 + `[network]` config；30 个 unit test | ✅ P1 |
| ✅ **`FileSystemSandboxPolicy`（per-path ACL）** — `FileSystemAccessMode::{Read,Write,Deny}` + `WritableRoot` + `default_read_only_subpaths_for_writable_root`，工作区内可设子路径只读 | `permissions.rs` | **已完成（2026-08-01）**：`Sandbox.read_only_paths` + 元数据保护之外，补齐 `FileSystemAccessMode::{Read,Write,Deny}` + `WritableRoot` per-root ACL（`sandbox.rs`：`deny_paths` 全模式（含 DangerFullAccess）读写双拒、`writable_roots` per-root 只读子路径 ACL；config `[sandbox].deny_paths` / `[[sandbox.writable_roots]]` 已接线） | ✅ P2 |
| ✅ **`GuardianAssessment`（LLM 审查器）** — 执行前由模型对命令评 `RiskLevel{Low,Medium,High,Critical}`，再决定 allow/deny | `approvals.rs` `GuardianAssessmentOutcome` | **已完成（2026-08-02）**：`core/src/guardian.rs`（RiskLevel 四档 + 一词 prompt + 15s 超时 + fail-open）；`[guardian] enabled/block_at` 配置（默认关，每个 bash 一次 LLM 往返的成本由用户显式开启）；接线于 `execute_tool`（permission/network/sandbox 之后执行之前），子代理继承配置 | ✅ P3 |
| ✅ **`ExecPolicyAmendment`（命令前缀策略引擎）** — `prefix_rule(..., decision="allow")` 真正的命令策略，独立于文件沙箱 | `approvals.rs` | **已完成（2026-08-01）**：静态 `Bash(prefix:*)` 规则引擎早已在 `policy.rs`；本轮补齐运行时 amendment——批准"会话允许/始终允许"按**命令前缀**授权（边界匹配 `npm test` → `npm test --watch` 放行、`npm testify` 拒），不再放开整个 family；`AllowAlways` 经 `Gate::with_persist_hook` 持久化到用户配置 `[permissions].allow`（`config::append_permission_allow_rule`），chat REPL + TUI 已接线 | ✅ P2 |
| ✅ **`PermissionProfile` + `EscalationPermissions`** — profile 可在 turn 中途**升级/替换** | `approvals.rs` `EscalationPermissions` | **已完成（2026-08-01）**：`/mode <preset>` 运行时重建 Gate+Sandbox+Network 早已在；本轮补齐 **Shift+Tab 循环**（plan→build→auto→yolo，crossterm BackTab），与 `/mode` 共用同一重建路径（`tui/app.rs`）| ✅ P0 |
| **`CollaborationMode` / `MultiAgentMode`** — 多代理协作原语 | `protocol/src/protocol.rs` imports | 无（我以为只在 ZCode，Codex v3 也有）| 🔵 P3 |
| ✅ **`Untrusted` 命名对齐** — Codex 叫 `UnlessTrusted`（语义更准：受信集内才免问） | `approval_mode_cli_arg.rs` | 我们叫 `Untrusted`（variant 名保留，未盲改：实现无受信集概念，纯改名会引入语义债）。已加 doc 对照说明（`modes.rs` Untrusted variant）：当 trusted-set / `ExecPolicyAmendment` 引擎落地后再重命名 `UnlessTrusted` | ✅ 易修（doc 已加，改名延后到 trusted-set 落地）|

#### ZCode 补充（GLM-5.2 御用 ADE，对照同模型产品）

| 项 | 说明 | 优先级 |
|----|------|--------|
| ✅ 编辑/命令双轴审批（Auto Edit = 编辑自动+命令仍问） | 已完成 2026-07-03（第7档，见下排期） | 🔴 P0 |
| ✅ 运行时 Shift+Tab 热切换（2026-08-01：plan→build→auto→yolo 循环，与 /mode 同路径） | ~~模式启动时固定~~ | ✅ P0 |
| ✅ 双层 `AGENTS.md`（全局+工作区） | 已完成 2026-07-03（第6档，见下排期） | 🟡 P1 |
| ✅ Goal Mode（长任务 resume） | 已完成 `a0b497e`（2026-07-03）：goal+checkpoint 持久化，跨多轮 resume（**缺 Goal/Stop judge 模型验证，见下一档**） | ✅ P1 |

> **修正前述论断**：上一轮我称"安全模型已落地"——**言过其实**。准确表述：我们只对齐了 Codex 的 CLI flag 枚举名，**引擎层（网络 ACL / per-path ACL / Guardian LLM 审查 / 命令策略引擎 / 运行时升级）全部缺失**。下一步最高 ROI 是 Codex 的 `EscalationPermissions` + ZCode 双轴（两者指向同一件事：运行时可变权限），其次是 `FileSystemSandboxPolicy` per-path ACL（比 Guardian LLM 成本低）。

### 🟡 P1 — slash 命令体验

| 项 | 说明 |
|----|------|
| ✅ `/model` | **已完成（2026-07-04）**：`provider-openai::build_body` 尊重 `Request.model` override；`Agent::model_override` + `set_model_override` + agent 循环传递；chat REPL `/model [name]` slash 列 `provider_entry.models` 菜单 / `/model default` 恢复。无需重建 provider，热切换保留 session。2 个 provider-openai 测试。~~TUI 接线待补~~ **TUI 已接线**（`tui/app.rs` `/model` slash + 菜单 + `/model auto` 自动路由，含 2026-08-02 核实） |
| ✅ `/add-dir` | **已完成**：chat REPL `commands/chat/mod.rs` + TUI `tui/app.rs` + helper `commands/mod.rs::build_sandbox_with_extras` 三处，canonicalise + dedupe + rebuild sandbox；`sandbox.rs::write_in_extra_allow_write_dir_allowed` 回归测试 |
| ✅ `/diff` | **已完成**：git-centric 工作流落地后 `/diff`=`git diff --cached HEAD` + `/changes`=`git log` + `/undo`=`git reset`（见 Phase 6a 第 2 档 commit `xxx`）|

### 🟢 P2 — Phase 6b/6c 已规划项（沿用原 ROADMAP）

- [x] ~~6.5 文件变更追踪 + diff 可视化（TUI diff 面板）~~ — **已实现（2026-07-04）**：变更追踪后端早已 git-centric（`git_workflow.rs` auto-commit + `/undo`=`git reset` + `/diff`），本档补 TUI 前端。Ctrl+O 打开 0.85×0.80 大尺寸面板，unified diff 按 marker 着色（品红/黄/青/绿/红/灰）；Tab 切 Diff↔Log（切回 Diff 重拉快照保鲜）；↑↓/PgUp/PgDn/Home/End 滚动（scroll 按行高 clamp），Esc/q 关闭；面板打开期间导航键独占不回灌 chat。`ChangesView` 枚举 + `diff_text`/`diff_scroll` 字段，无新依赖。cargo check + clippy（cli --all-targets）零 warning
- [x] ~~6.6 `AGENTS.md` 自动生成~~ — **已实现（2026-07-04）**：`init` 重写为生成生态标准 `AGENTS.md`（被 `project_instructions.rs` 工作区层首选，与 Codex/Cursor/Cline/ZCode/OpenCode 互通）。深化静态分析：新增 Workspace Structure 段（解析 Cargo.toml `[workspace] members` / package.json `workspaces`，regex-free，多行+glob+子表过滤）+ Entry Points 段（按语言探测 src/main.rs / index.ts / main.py 等）。检测函数全部重构为纯函数（取 `&[String]`），磁盘 I/O 收敛到 `list_files` + `read_root_text` + `detect_entry_points`。补 Python/Go/Java/CMake 的 build/test/lint/style + node `.eslintrc.*` 多变体。legacy `.dtcloud-code.md` 共存时提示迁移（不删用户文件）。37 个 unit test（语言检测 6 / 命令检测 8 / 风格+保护 6 / Cargo members 6 / Node workspaces 3 / collect_quoted 2 / entry_points 3 / analyze 端到端 3）。
- [x] ~~6.7 外部编辑器集成~~ — **已实现**（`commands/editor.rs` + chat 内 `\e` 触发，见 `chat/mod.rs`）
- [x] ~~6.9 LSP 集成~~ — **已实现**：`tool-codegraph/src/lsp_query.rs`,手写 stdio JSON-RPC 客户端(非 tower-lsp),4 类查询 definition/hover/references/call_hierarchy(incoming+outgoing),`detect_lsp` 按扩展名派发 rust-analyzer/ts-langserver/pyright/gopls。第 21 个内置工具
- [x] ~~6.10 子代理系统~~ — **已实现**：`subagent::Subagent` 工具（第 20 个内置工具），主代理 spawn 子任务共享 sandbox/gate/registry，结果回灌
- [x] ~~6.11 SQLite 持久化~~ — **已实现**：`core/session_store.rs`(sessions.db:sessions+messages 表) + `core/memory.rs`(memory.db + FTS5 BM25),均 rusqlite bundled;JSONL 仅 compaction archive 保留(冷数据)

### 🔵 ZCode 综合对照（GLM-5.2 御用 ADE，纳入长期视野）

ZCode 是 Z.ai 为 GLM-5.2 打造的 Agentic Development Environment，与我们同一模型血统，设计参考价值最高。除上面已落地的安全模型外，下列为 ZCode 特有而我们仍缺失的设计点：

| 能力 | ZCode | 我们现状 | 优先级 |
|------|-------|---------|--------|
| ✅ **双层项目指令** | 已完成 2026-07-03（第6档，见下排期）：`project_instructions.rs` 支持全局 `~/.dtcloud-code/AGENTS.md` + 工作区 `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md` 向上查找双层合并，生态标准兼容 | ✅ P1 |
| ✅ **Goal Mode（长任务）** | 已完成 `a0b497e`（2026-07-03）：goal+checkpoint 持久化，跨多轮 resume；**Goal/Stop judge 模型验证已落地**（`goal_judge.rs`，独立 judge 模型评估停止条件，2026-07-04）| ✅ P1 |
| ✅ **Edit History（可视化回滚）** | 已完成（阶段 15，2026-07-05）：`git_workflow.rs::discard_file` 单文件 git checkout HEAD + TUI Files 视图逐文件列 + `d`/`a` 裁决键 + `/discard [path]` slash | ✅ P1 |
| ✅ **Remote Workspace** | 已完成 档A+B（阶段 8/9，2026-07-05）：`--remote ssh://[user@]host[:port]` flag + `core/src/remote.rs` + bash + 7 FileSystem 工具 SSH proxy。档C（Codex exec-server Noise+WebSocket）ROI 存疑留后续 | ✅ P3（档A+B）|

> **结论**：安全模型双轴+热切换（🔴 P0）、AGENTS.md 双层（🟡 P1）、Goal Mode 演进（🟡 P1）是与 ZCode 最有 ROI 的对照项。Bot Channel / Remote / 多 Agent 后端属生态扩展，P3 视野，不阻塞核心。

### 🟢 OpenCode 综合对照（anomalyco/opencode，TS，164K stars，默认分支 dev）

> **核对说明（2026-07-02）**：已直接读 `anomalyco/opencode` 源码（非凭文档/记忆）。源码出处：`packages/opencode/src/{permission,session,agent}/*.ts`。

#### 权限模型（OpenCode 最值得抄的设计）

OpenCode 的权限是**规则三元组 + 双通配匹配**，比 Codex 正则黑名单和我们的 family 化枚举都更灵活：

| 机制 | 源码 | 我们现状 | 优先级 |
|------|------|---------|--------|
| **规则三元组 `{action, permission, pattern}`** — `action ∈ {allow, deny, ask}`，`permission` 通配匹配工具名，`pattern` 通配匹配 subject（路径/命令）| `permission/index.ts` `evaluate()` + `Wildcard.match` | 我们的 `Policy` 已有 `Rule{tool,specifier,decision}`，结构相近但匹配层是 glob，非 OpenCode 的双通配 | 🟢 现状可用，可后期统一通配语义 |
| ✅ **bash 命令 arity 规范化** — **已完成 2026-07-02**：`crates/permission/src/arity.rs` 移植 OpenCode `permission/arity.ts` ~140 条命令前缀表，`normalize_bash_command()` 在 `gate.rs::extract_subject` 接入，`npm run dev --force` → `npm run dev`，让 `Bash(npm run:*)` 前缀规则真正能匹配带 flag 命令。flags 不计 token，最长前缀优先。13 个 unit test | ✅ P0 |
| ✅ **Permission Service（Effect 异步）** | `Gate` + `SessionGrants` 同构（ask→prompt，always→grant_tool），已对齐 | ✅ |
| ✅ **agent 内嵌 Ruleset** — **已完成（阶段 17-19，2026-07-05/06）**：`permission/src/identity.rs` AgentIdentity + 5 native 预设（build/plan/general/explore/compaction）+ `/agent` slash 切整套 ruleset+prompt+model；per-agent provider 隔离真重建（`AgentIdentity.provider` + `set_provider`）；agent 即配置真文件加载（`.dtcloud-code/agents/*.md` + OwnedAgentIdentity）| ✅ P1 |

#### 会话与指令

| 机制 | 源码 | 我们现状 | 优先级 |
|------|------|---------|--------|
| ✅ **多层 AGENTS.md** — **已完成 2026-07-03**：全局 `~/.dtcloud-code/AGENTS.md` + 工作区 `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md` 向上查找双层合并，兼容 `CLAUDE.md`，废弃 `CONTEXT.md`。`project_instructions.rs` 322 行 | ✅ P1 |
| ✅ **instruction 按消息懒加载** | 启动时一次性注入 system prompt（未做懒加载，ROI 低留后续）| 🟢 P2 |
| ✅ **compaction 独立模块**（19KB `session/compaction.ts`）| `session/compaction.ts` | `core/src/compaction.rs` 已有，结构对齐 | ✅ |

#### 架构哲学差异（非具体缺口，记录用）

- **Effect-TS 全栈**：OpenCode 用 `effect` 库的 Layer/Service/Context 做依赖注入和并发，我们用 Rust trait + Arc。语言范式差异，非可移植项。
- **Agent 即配置**：`agent.ts` 里 agent 是纯数据结构（prompt + permission + model + options），可 `generate()` 用模型动态生成新 agent。我们的 agent 是编译期类型。🔵 P3。
- **Provider 无关**：README 明确"not coupled to any provider"，模型/供应商在 agent 级可选。我们单 provider，`/model` 仅切模型。与 ZCode 多后端同项。

#### OpenCode 对照小结

~~最高 ROI 是 bash arity 规范化和多层 AGENTS.md~~ — **两者均已完成**：bash arity 规范化已实现（`permission/src/arity.rs` 309 行，`npm run dev --force` → `npm run dev`，Gate 匹配前归一化 subject+specifier，含回归测试）；多层 AGENTS.md + CLAUDE.md 兼容已完成（2026-07-03，见下排期）。其余多与 Codex/ZCode 已记项重合（per-agent 权限≈执行模式热切换，provider 无关≈多后端）。

---

### 🟢 MiMo-Code 综合对照（XiaomiMiMo/MiMo-Code，TS，11.3K stars，OpenCode fork）

> **核对说明（2026-07-02）**：已直接读 README + `docs/harness/MiMo Token Efficient Mode.md` + 仓库 tree。MiMo-Code 是 **OpenCode 的 fork**（`packages/app`、`.mimocode/` 配置结构与 OpenCode 一致），slogan "Where Models and Agents Co-Evolve"（模型与智能体协同进化）。底层架构（权限 arity / permission Service / Effect-TS）继承自 OpenCode，不重复记账，下表只列 **MiMo 独有的差异化设计**。

#### MiMo 独有能力（OpenCode 没有的）

| 机制 | 源码出处 | 我们现状 | 优先级 |
|------|---------|---------|--------|
| ✅ **Token Efficient Mode（bash 输出清洗管线）** — **已完成 2026-07-02**：`crates/tool-builtin/src/output_clean.rs` 移植 MiMo 通用过滤管线（L0 ANSI/OSC/DCS + backspace + 控制字节 / L1 `\r` 进度条折叠 / L3 密钥脱敏 PEM+Bearer+JWT+AWS+GitHub+OpenAI+Anthropic+Slack+通用KV / L4 超长行压缩）+ never-worse 守门。分两层：强制 sanitize 层（redact+ANSI，不受 gate）+ 可选 compress 层（progress fold + long-line，受 gate）。17 个 unit test | ✅ P0 |
| **Goal / Stop Condition（judge 模型验证停止）** — `/goal` 设停止条件；agent 想停时，**独立 judge 模型**评估会话判定条件是否真满足，防自主任务中的"乐观提前停止" | README "Goal / Stop Condition" | **已完成（2026-07-04）**。`goal_judge.rs`（core）：`judge_goal_satisfied(provider, goal, checkpoints)` 调 `provider.complete` 请求严格 JSON `{satisfied,reason}`；lenient parser 容忍 code fence / leading prose / 字符串内大括号 / 多对象取最后一个，**字符串型 `satisfied` 或缺字段=硬错误**（防模型对冲）；`Coordinator::with_judge` + `run_goal` 末尾按 checkpoint 调 judge，satisfied=true 才标 Done；judge 失败非致命（fallback 信任 agent）；`[goal].judge_enabled` / `.judge_model` config，默认关闭保持旧行为；16 unit test | ✅ P1 |
| **`/distill` 自动技能提炼** — 扫描近期重复手工工作流，把高置信度候选打包成可复用 skill / subagent / command | README "Dream & Distill" | **已完成（2026-07-05，阶段 10，manual 档）**。`core/src/distill.rs`：`distill_prompt() -> &'static str` 静态 prompt 文本（对标 MiMo `agent/prompt/distill.txt`，适配本仓 `sessions.db` schema + `.dtcloud-code/skills/<name>/SKILL.md` 落盘 + 本仓无 subagent 配置文件概念故只 skill/command 两种形式）；`distill_task(focus) -> String` 拼 task body（对标 MiMo `command[index.DISTILL].template`）；`cli/commands/chat/handlers.rs` `/distill [focus]` slash 路由（`bg_manager.spawn` 跑 task，system prompt + task body 拼注入）；5 个 unit test；workspace 715/715。**范围取舍**：只做 manual `/distill`（对标 MiMo `command/index.ts Default.DISTILL`），不做 auto-distill（MiMo `auto-dream.ts` cron-bridge 橹时档，需 cron 调度器 + `distill.auto`/`interval_days` config，留后续）；不做自定义 subagent 资产文件（本仓子代理是运行时 spawn 非配置文件） | ✅ P1 |
| **Compose Mode（spec-driven 全生命周期）** — 内建 skill 编排：plan→execute→code review→TDD→debug→verify→merge，从 spec 到交付 | README "Compose Mode" + `docs/compose/plans`、`docs/compose/reports` | `coordinator.rs` 是单次 plan+exec，无 spec→ship 全流程 | 🔵 P2 — 依赖 skill 体系先成型 |
| **Max Mode（parallel best-of-N）** — 并行 N 路推理 + judge 选最优，`experimental.maxMode` 开启 | README | 无 | 🔵 P3 — N 倍推理成本，仅复杂决策值 |
| **Voice Input** — sox/pulseaudio 采集，ASR 模型(`mimo-v2.5-asr`)转文字，control model 走 OpenAI 兼容接口 | README "Voice Input" | 无 | 🔵 P3 — 生态项 |
| **多 agent 内建** — build（全权限）/ plan（只读+ask-bash）/ compose（spec 编排），继承 OpenCode 的 Tab 切换 + per-agent Ruleset | README "Multiple Agents" | 单 agent + coordinator | 同 OpenCode per-agent，🟡 P1 |

#### MiMo 对照小结

最高 ROI 是 **Token Efficient Mode**（🔴 P0）——这是"Co-Evolve"理念最具体落地：**模型为 agent 优化（清洗输出省 token + 防泄漏），agent 反哺模型（/distill 提炼工作流）**。14 条正则现成、纯逻辑、零依赖，且**安全侧收益（密钥脱敏）比成本侧收益（省 token）更重要**。其次 Goal/Stop judge（✅ P1）和 /distill（✅ P1 manual，阶段 10）是自主任务的差异化点。Compose/Max/Voice 属生态，P2/P3。

---

### 🟢 Qwen-Code 综合对照（QwenLM/qwen-code，TS，25.7K stars，Qwen 官方终端 agent）

> **核对说明（2026-07-02）**：已读仓库 tree。Qwen-Code 也是 **OpenCode fork**（`packages/cli`、`packages/acp-bridge`、`packages/channels` 同构），底层继承不重复记账。下表只列 **Qwen 独有差异化**，依据文件名证据（上下文吃紧未逐行读源码）。

| 机制 | 证据（文件名） | 我们现状 | 优先级 |
|------|--------------|---------|--------|
| **ACP（Agent Client Protocol）桥** — 标准化协议让 agent 可作为服务被外部消费，含 `permissionMediator` 权限中介 | `packages/acp-bridge/src/{permission,permissionMediator,compactionEngine}.ts` | 无，agent 是进程内调用 | 🔵 P3 |
| ✅ **Git worktree 隔离** — 会话级独立 worktree，改动**物理隔离** | `acpAgent.worktree.test.ts` | **已完成**：`core/src/worktree.rs`（Worktree::create/discard_on_drop/kept_notice，7 测试）+ CLI `--worktree` / `--worktree-discard` 旗标（启动建 worktree+chdir，退出保留并提示 merge/discard 或自动清除）。注：per-task（/bg）隔离受限于工具走进程全局 cwd，需 per-agent 工作目录线程化，暂以会话级落地 | ✅ P1 |
| **Channels（多 IM 渠道 + 会话路由）** — `GroupGate`/`SenderGate`/`SessionRouter` | `packages/channels/base/src/` | 无 | 🔵 P3 ≈ ZCode Bot Channel |
| **subagents 扩展** | `subagents.test.ts` | `coordinator.rs` 单次 | 🟡 P1（同前述）|

#### Qwen 对照小结

最高 ROI 是 **Git worktree 隔离**（🟡 P1）——git 原生、零依赖、安全收益直接：agent 跑炸了 `git worktree remove` 一键回干净。唯一纯工程、无生态依赖的差异化项。

> **关于 microsoft/edit**：本轮初判失误——它**不是 AI agent**，是微软重写的 EDIT.COM 终端编辑器（`gap_buffer`/`framebuffer`/`lsh`/`vt.rs`），无 agent/工具/权限组件。已剔除不记账。

---

### 🟢 Aider 综合对照（Aider-AI/aider，Python，47K stars，终端 agent 鼻祖）

> **核对说明（2026-07-02）**：已直接读源码 `aider/repo.py`、`aider/repomap.py`、`aider/coders/editblock_func_coder.py`。Aider 与前面五家范式不同——它**不是 tool-use agent，是"编辑格式"agent**（模型直接吐 diff/whole-file，非调工具）。所以它的价值在**纯设计借鉴**，不在架构迁移。

#### Aider 独有、补我们硬空白的设计

| 机制 | 源码 | 我们现状 | 优先级 |
|------|------|---------|--------|
| ✅ **git-centric 工作流（auto-commit + 归属）** — **已完成 2026-07-03**：`crates/core/src/git_workflow.rs`（`GitWorkflow`：`open`/`commit_auto`/`undo`/`diff`/`log`），通过系统 `git` 二进制执行。每次写工具成功后按路径精准 `git add` + 自动提交，commit message 形如 `write_file: src/foo.rs`，body 带 Aider 式 `Co-Authored-By` 归属。仓库不存在则 `git init` + 配置本地 identity。**废弃** `undo.rs` 自建文件级 undo/redo 快照栈全删；斜杠命令重定向：`/undo`=`git reset`、`/diff`=`git diff`、`/changes`=`git log` | ✅ P0 |
| ✅ **Repo Map（tree-sitter + PageRank ranked tags）** — **已完成 2026-07-03**：`crates/tool-codegraph/src/repo_map.rs`（725 行）walk 仓库 → 每文件 tree-sitter + grammar 自带 `TAGS_QUERY` 提取 `Tag{rel_fname,line,name,kind,is_def}` → 文件级引用图（跨文件引用建边，同文件自引用不计）→ PageRank 幂迭代（damping=0.85，dangling mass 重分配，收敛阈值 1e-6）→ 按 PageRank 分数塞 `max_tokens`（默认 1024，~4 char/token）token 预算，按文件分组渲染 outline。进程级 `RwLock<HashMap<PathBuf, CachedFile{mtime,tags}>>` 缓存（非 sqlite，零新依赖）。11 个 unit test | ✅ P0 |
| **编辑格式工厂（~15 种）** — `wholefile`/`editblock`/`udiff`/`patch`/`editblock_func`/`editor_diff_fenced`…每种一个 Coder 子类 + prompt。有工业级实测对比（whole 最稳但贵，diff 最省但易错）。**指导我们 `edit_file` 的 prompt 设计和"何时用 whole vs diff"的取舍** | `coders/{wholefile,editblock,udiff,patch,...}_coder.py` 各带 `_prompts.py` | 单一 `edit_file`（old→new 精确替换）+ `write_file`（整文件） | 🟡 P1 — 优化项，非缺口 |

#### Aider 对照小结

Aider 的价值是**范式提醒**：它把 git 当唯一状态源（auto-commit + `/undo`=`git reset` + `/diff`=`git diff`），省掉了我们 `undo.rs` 自建栈的全部复杂度——这是**架构层面的简化**，远比"加个 diff 面板"更深刻。Repo Map 则直接给了我们 P0 待办 `ast_grep` 的工程蓝图（tree-sitter + PageRank + 缓存）。这两项加起来，Aider 是六家里**填硬空白**最强的参考。

---

### 🟢 Plandex 综合对照（plandex-ai/plandex，Go，15.5K stars，长任务流式 agent）

> **核对说明（2026-07-02）**：已直接读源码 `app/cli/lib/{rewind,apply}.go` + 仓库 tree。Plandex 与 Aider 走**相反路线**：plan 是第一公民，git 是 apply 的副产物（自建 plan 版本系统，而非外包给 git）。

#### Plandex 独有、六家都没的设计

| 机制 | 源码 | 我们现状 | 优先级 |
|------|------|---------|--------|
| **Plan 版本树 + 三态 rewind** — plan 像 git 一样有分支/提交；`rewind` 做**三态分析**（磁盘 / 当前 plan / 目标 plan）：计算 `RequiredChanges`（到达目标需改的文件）+ `Conflicts`（用户在 build 后手改过、会冲突的文件）。`PlanApply` 记录每次 apply 的 `PlanFileResultIds`，rewind 按 `CreatedAt` 时间戳倒序 undo。比 Aider 的 `git reset` 精细得多——能感知"模型改完、用户又手改"的冲突 | `cli/lib/rewind.go` `AnalyzeRewind` + `GetUndonePlanApplies` + `GetAffectedFilePaths` | `undo.rs` 文件级栈，无版本概念，无冲突检测 | 🔵 **P3**（注意：与我们已倾向的 Aider 路线**相反**——Aider 简化、外包给 git；Plandex 重型、自建。二选一，建议 Aider 路线，此处仅记录备选） |
| **Build→Apply 提案生命周期（proposal-only）** — 模型改动先生成"plan files"（提案，不落盘），`build` 后 `apply` 才真正写文件。apply 前 `CheckOutdatedContext`（检测磁盘是否在 build 后被动过，动了就 abort）。带 `ApplyRollbackPlan` 失败回滚。比 read-only sandbox 更细的执行边界——**模型只产提案，提案经审核才落地** | `cli/lib/apply.go` `MustApplyPlan` + `_apply.sh` 执行脚本 + `autoCommit`/`noCommit`/`noExec` 开关 | agent 改动直接落盘，经 sandbox/permission gate，无"提案缓冲层" | 🟡 **P1**（可作 read-only 模式的进阶形态：read-only 产出 plan → 用户审 → apply 落盘）|
| **plan branches** — `plandex branches`/`new-branch`/`delete-branch`，多个方案并行试错 | `cli/cmd/branches.go` | 无 | 🔵 P2（与 Qwen worktree 重合，Qwen 用 git 原生更轻）|

#### Plandex 对照小结

Plandex 是七家里**唯一在 plan 层自建版本系统**的，设计最重型。它的价值是给了一个**与 Aider 对立的范式**让我们二选一：
- **Aider 路线**（轻）：外包给 git，auto-commit + `/undo`=`git reset`，简单但无冲突感知
- **Plandex 路线**（重）：自建 plan 版本树 + 三态 rewind，能感知"用户手改覆盖"冲突，但复杂度高

**建议走 Aider 路线**（已在 P0 排期），Plandex 的三态冲突分析作为**未来若发现 Aider 路线不够用时的升级方向**记录，不立即采纳。Build→Apply 提案层（P1）倒是独立可取——read-only 模式天然产出"提案"，加个 apply 审核闸口成本不高。

---

> **七家对照汇总（Codex v3 / ZCode / OpenCode / MiMo-Code / Qwen-Code / Aider / Plandex）**：
> - 🔴 **P0 最高 ROI**（全 ✅ 落地）：bash 输出清洗（MiMo）、bash arity 规范化（OpenCode）、运行时权限可变+编辑/命令双轴（四家共识）、**git-centric 工作流（Aider，废弃自建 undo 栈）**、**Repo Map: tree-sitter+PageRank（Aider，补 ast_grep 待办）**、Git worktree 隔离（Qwen）、per-path 文件 ACL（Codex）
> - 🟡 **P1 共识项**（全 ✅ 落地）：多层 AGENTS.md+CLAUDE.md、Goal/Stop judge（MiMo）、subagents（OpenCode/Qwen）、Build→Apply 提案层（Plandex，read-only 进阶——本仓走 Plan/Build 双主代理路线对标 OpenCode 落地）、`/distill`（MiMo manual+auto）、Edit History 逐文件裁决（ZCode）、per-agent identity（OpenCode）、Hook 引擎轩量（AtomCode）、Cross-batch loop guard（AtomCode）、Skill expand 协议+frontmatter+namespace（AtomCode）、per-skill tool ACL（AtomCode）、reasoning_content streaming（AtomCode）、agent self-verify（AtomCode）、`/skill` 菜单 UI（AtomCode）、tool output truncation（AtomCode）
> - 🔵 **P3 剩余**（重型 ROI 存疑，开做前需与用户确认范围）：Guardian LLM（Codex）、Compose（MiMo）、ACP 协议化（Qwen）、Channels（Qwen≈ZCode）、Remote Workspace 档C（ZCode/Codex exec-server Noise+WebSocket）、Max Mode/Voice（MiMo）、**Plan 版本树+三态 rewind（Plandex，重型备选，与 Aider 路线对立）**、真双 agent 实例并存可热切换（OpenCode Effect-native 多 Tab IDE 形态）、Hook 引擎完整执行器（AtomCode）、`/skill` 菜单 UI TUI 面板（AtomCode）
>
> **去重后的实现排期建议**（纯逻辑→纯工程→架构→迁移）：
> 1. ✅ **bash 输出清洗 + arity 规范化**（MiMo/OpenCode，纯逻辑立竿见影）— **已完成 2026-07-02**
>    - `crates/permission/src/arity.rs`：移植 OpenCode `permission/arity.ts` ~140 条命令前缀表，`normalize_bash_command()` 在 `gate.rs::extract_subject` 接入，`npm run dev --force` → `npm run dev`，让 `Bash(npm run:*)` 这类前缀规则真正能匹配带 flag 的命令。flags 不计 token，最长前缀优先。
>    - `crates/tool-builtin/src/output_clean.rs`：移植 MiMo Token Efficient Mode 的通用过滤管线（L0 ANSI/OSC/DCS + backspace + 控制字节 / L1 `\r` 进度条折叠 / L3 密钥脱敏 PEM+Bearer+JWT+AWS+GitHub+OpenAI+Anthropic+Slack+通用KV / L4 超长行压缩）+ never-worse 守门。**关键设计修正**：分两层——强制 sanitize 层（redact+ANSI，不受 gate，防密钥因「脱敏变长」而回吐泄漏）+ 可选 compress 层（progress fold + long-line，受 gate）。
>    - 测试：arity 13 个 + output_clean 17 个 + gate 新增 1 个集成测试（验证归一化让前缀规则命中带 flag 命令）。源码核对：OpenCode `@dev`、MiMo `@main`，均为最新版。
> 2. ✅ **git-centric 工作流**（Aider）：auto-commit + 把 `/undo`/`/diff` 重定向到 git，废弃 `undo.rs` 栈 — **已完成 2026-07-03**
>    - 新增 `crates/core/src/git_workflow.rs`（`GitWorkflow`：`open`/`commit_auto`/`undo`/`diff`/`log`），通过系统 `git` 二进制执行（与 Aider 一致，零新依赖、与命令行行为完全一致）。每次写工具成功后在 `Agent::execute_tool` 末尾按工具触及的路径精准 `git add` + 自动提交，commit message 形如 `write_file: src/foo.rs`，body 带 Aider 式 `Co-Authored-By` 归属。仓库不存在则 `git init` + 配置本地 identity（`dtcloud-code` / `agent@dtcloud-code.local`，永不污染全局 config）。**演进（`f6f81c2`，2026-07-04）**：commit subject 现优先取模型生成——`Agent::execute_tool` 从 session 取最近一条 assistant 消息，经纯函数 `summarize_from()`（首行首句 + 保留终止标点 + 72 字符 char-boundary 截断）提取后作为 summary 传入 `commit_auto`；模型无可读文本时回退到 `tool: paths` 模板。Aider 风格的"模型写 commit message"至此对齐。8 个新 unit test 覆盖 summarize 边界 + commit 集成。
>    - **废弃** `crates/core/src/undo.rs`（自建文件级 undo/redo 快照栈，`MAX_SNAPSHOTS=50`、`~/.dtcloud-code/undo/<sid>/`、`VecDeque<(PathBuf, PathBuf)>` 双栈全删）；`Agent.undo_manager` 字段 → `git_workflow`，`with_undo_manager`/`set_undo_manager` → `with_git_workflow`/`set_git_workflow`。
>    - 斜杠命令重定向：`/undo`=`git reset --hard HEAD^`（根提交特判：`update-ref -d HEAD` + 清空 index + 删除该提交引入的文件）、新增 `/diff`=`git diff --cached HEAD`（含未跟踪文件、diff 后自动 `reset` 不留 stage）、`/changes`=`git log`；**移除** `/redo`（git-reset 无原生 redo）。chat CLI 与 TUI 两处接线点同步更新；TUI 的 changes 面板（Ctrl+O）数据源由 `recent_changes` 改为 `wf.log(20)`。
>    - 测试：`git_workflow` 7 个 unit test（open 初始化 / commit+undo 往返 / 重复提交报 Clean / diff 显示手改 / 空仓库 undo 返回 None / disabled 跳过 / log 截断 max），全过；cargo check --workspace + clippy（core+cli，--all-targets）零 warning。
> 3. ✅ **Git worktree 隔离**（Qwen，纯工程）：`--worktree` 把整个 agent 跑在隔离 worktree 里，改动落 `dtcloud/<id>` 分支不碰用户工作树 — **已完成 2026-07-03**
>    - 新增 `crates/core/src/worktree.rs`（`Worktree` RAII guard：`create(source, branch)` / `path()` / `branch()` / `discard_on_drop()`）。通过系统 `git worktree add -b <branch> <path> HEAD` 创建，worktree 起点是源仓库 `HEAD` 的干净快照——**源工作树里的未提交改动不进 worktree**（已写 test 验证）。worktree 物理路径放 `~/.dtcloud-code/worktrees/<basename>/`（不嵌套进源仓库，git 本就禁止）。`unique_branch_name()` 产出 `dtcloud/<secs>-<counter>`，与 `session_store::new_session_id` 同格式。
>    - **生命周期**：默认 Drop 时**保留** worktree + 分支（auto-commit 的提交在分支上，静默丢弃=丢活，参档2）；`kept_notice()` 在退出时打印 promote/discard 食谱（`git merge` / `git worktree remove --force`）。`--worktree-discard` opt-in 全清（CI/一次性）。
>    - **接入**：`main.rs` 加 `--worktree` + `--worktree-discard` 两个 global flag，dispatch 前 `Worktree::create` + `set_current_dir(wt.path())`——所有下游 `current_dir()` 调用（git_workflow / sandbox workspace_root / project_instructions 向上查找 / skills 加载）自然落到 worktree，零处需改 agent 层。
>    - **错误处理**：非 git 仓库 → `NotARepo`（与 `GitWorkflow` 的 auto-`git init` 不同，worktree 隔离必须有源仓库才有意义）；分支名冲突 → `BranchExists`（typed，让 caller 重试）；git 失败 → `Git{command,message}` 含 stderr。
>    - 测试：`worktree` 7 个 unit test（create+isolation / 非仓库报错 / 重复分支报错 / keep-on-drop 保留 / discard-on-drop 清除 / kept_notice 含 merge+discard 食谱 / unique_branch_name 唯一）全过；cargo check --workspace + clippy（core+cli，--all-targets）零 warning；实跑 `dtcloudcode --worktree init` 与 `--worktree-discard` 端到端验证隔离（源仓库无 `.dtcloud-code.md` 泄漏）+ 保留 + 清除。核心测试套件 102 全过（95 原有 + 7 新增）。
> 4. ✅ **Repo Map**（Aider，补 ast_grep）：`repo_map` 工具——tree-sitter 真 AST + PageRank + token 预算渲染 — **已完成 2026-07-03**
>    - 新增 `crates/tool-codegraph/src/repo_map.rs`（725 行）：walk 仓库 → 每文件 tree-sitter + grammar 自带 `TAGS_QUERY` 提取 `Tag{rel_fname,line,name,kind,is_def}` → 文件级引用图（跨文件引用建边，同文件自引用不计）→ PageRank 幂迭代（damping=0.85，dangling mass 重分配，收敛阈值 1e-6）→ 按 PageRank 分数塞 `max_tokens`（默认 1024，~4 char/token）token 预算，按文件分组渲染 outline。
>    - **新依赖**：`tree-sitter = "0.25"` + 5 个 grammar crate（`tree-sitter-rust = "0.24"` / `-python` / `-javascript` / `-typescript`（含 TSX 双导出）/ `-go` 均 `0.23`）+ `streaming-iterator`（0.25 的 `QueryMatches` 是 streaming iterator 非 `Iterator`）。每个 grammar 自带 `TAGS_QUERY`，capture 模式：`name`（符号名）+ `definition.{class,function,method,interface,module,macro}` + `reference.{call,implementation,...}`。
>    - **缓存设计取舍**：用进程级 `RwLock<HashMap<PathBuf, CachedFile{mtime,tags}>>` 而非 sqlite（Aider 用 diskcache）。理由：agent 是单进程长生命周期，内存缓存命中率等同，零新依赖（不把 rusqlite 拖进 codegraph crate）、零磁盘状态需失效。昂贵步骤是 tree-sitter 解析；PageRank 每次调用都跑（~ms 级，无需缓存）。提交说明记录此取舍。
>    - **工程坑修复**（4 个，均经探针 + 端到端验证暴露）：(1) `QueryMatches` 在 0.25 不是 Iterator，必须 `streaming_iterator::StreamingIterator::next()`；(2) `QueryCapture` 用 `index` + `capture_names()` 取名，无 `name` 字段；(3) `reference.*` 后缀与 `definition.*` 后缀不同（Rust 是 `definition.function` vs `reference.call`），`classify_capture` 需分别映射；(4) Rust TAGS_QUERY 对 impl 方法同时命中 `definition.function` + `definition.method`，需按 `(file,line,name)` 去重。
>    - **可用性修复**（端到端对本仓跑出的问题）：(a) 文件级 PageRank 下 Rust 的 `#[cfg(test)] mod tests` 会因与业务符号同文件而虚高得分，排挤出真正核心符号——加 `is_test_module` 过滤；(b) 同文件内自引用不建边（跨文件才算结构依赖）。
>    - **已知局限**（MVP 不处理）：同名方法（如每个 Tool impl 都有 `fn name()`）在跨文件 PageRank 下天然高分，对模型导航价值低。Aider 原算法固有行为，不属本轮 scope。
>    - 测试：`repo_map` 11 个 unit test（5 语言提取 Rust/Python/JS/TS/Go + PageRank 空/单/排序 + render budget + classify + lang_for_ext + collect_sources 忽略目录），全过；codegraph crate 80 全过；workspace 282 全过；clippy（--all-targets）零 warning。端到端：对 /opt/DeepSeek-Rust 跑通（104 文件 / 10017 tag / 80 符号 ~1024 token 输出）。
>    - **README/CHANGELOG 文案债**：三处文档称 list_symbols 是 "tree-sitter AST"——不实，实际是 regex。本轮未改 README/CHANGELOG（避免冲淡 commit），在本 ROADMAP "P0 工具能力短板" 节上方已标注纠正。
> 5. 🔶 **运行时权限热切换**（ZCode/Codex 共识，子项 B 完成）：`/mode` slash 命令运行时切换 sandbox+approval 预设，无需重启 — **子项 B 已完成 2026-07-03**
>    - 新增 `crates/permission/src/modes.rs` `ModePreset{name,sandbox,approval,desc}`（4 档：plan=read-only+untrusted / build=workspace-write+on-request / auto=workspace-write+never / yolo=full-access+never）+ `parse_mode_command()` 纯函数 + `help_text()` / `label()`。
>    - 新增 `Agent::set_sandbox(&mut self, Option<Arc<dyn FileSandbox>>)`（与既有 `set_permission_gate` 对称；此前只有 move 语义的 `with_sandbox`，无法热切换）。
>    - **两条路径接入**：chat REPL（`chat/mod.rs`，slash 分发前拦截 `/mode`，复用 module 内的 `build_permission_gate` + `super::build_sandbox`）+ TUI（`tui/app.rs`，主循环拦截，因 `commands::build_*` 私有而内联 `build_gate`/`build_sandbox` 辅助函数；`run_tui` 新增 `config + yolo` 参数）。两处共享同一个 `parse_mode_command` 纯函数保证语义一致。
>    - **设计取舍**：用命名预设（plan/build/auto/yolo）而非裸 axis 值，对齐 ZCode Shift+Tab / OpenCode per-agent Ruleset 的肌肉记忆；预设从最严到最宽排序。未做 Shift+Tab 键绑定（TUI 已有 Tab=Plan/Build 切换，键位冲突，留给后续）。
>    - **范围边界**：本档只做**热切换**（子项 B）。编辑/命令**双轴审批**（ZCode Auto Edit = 编辑自动+命令仍问）是子项 A，需改 `ApprovalPolicy` 枚举语义 + CLI flag + config schema，影响面大，单独立项。
>    - 测试：permission crate 67→68（+7 个：preset 四档顺序 / by_name 大小写 / parse 空/已知/未知 / label / help_text），workspace 289 全过，clippy（permission+cli+core，--all-targets）零 warning。
> 6. ✅ **多层 AGENTS.md + CLAUDE.md 兼容**（ZCode/OpenCode 共识）：全局 `~/.dtcloud-code/AGENTS.md` + 工作区 `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md` 向上查找双层合并 — **已完成 2026-07-03**
>    - 重写 `crates/core/src/project_instructions.rs`（37→322 行）：三层加载——`load_global_instructions()` 读 `~/.dtcloud-code/AGENTS.md`（用户级跨项目约定）；`load_workspace_instructions()` 从 cwd 向上查找，按 `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md` 优先级取**首个**命中（生态标准文件名优先于 legacy 名，与 OpenCode `instructionFiles` 行为一致，避免同名冲突）；`build_system_prompt()` 合并时 global 先注入、workspace 后注入（更具体者后读），按 body 精确去重（symlink `CLAUDE.md`→`AGENTS.md` 不双注入）。
>    - **设计对齐**：对照 OpenCode `session/instruction.ts`（`globalFiles` + 工作区 `instructionFiles` + `CLAUDE.md` 兼容）与 ZCode「用户 `~/.zcode/AGENTS.md` + 工作区 `AGENTS.md`」双层。空文件/纯空白跳过。新增 `existing_workspace_files()`（诊断/`/context` 用）。
>    - 测试：project_instructions 7 个 unit test（AGENTS 优先 CLAUDE+legacy / CLAUDE 兜底 / 向上查找 / global 从 ~/.dtcloud-code 读 / 合并顺序 global 先 workspace 后 / 精确去重 / 空文件跳过 + 无文件直返 base），全过；workspace 474 全过；clippy（--all-targets）零 warning。
> 7. ✅ **运行时编辑/命令双轴审批**（ZCode Auto Edit / Codex EscalationPermissions，子项 A）：`ApprovalPolicy::OnRequest` 升级为真双轴（edit auto + command ask），`[permissions].edit_mode`/`.command_mode` 可 pin 任一轴 — **已完成 2026-07-03**
>    - `crates/permission/src/policy.rs`：`Policy` 加 `edit_mode: Option<Decision>` / `bash_mode: Option<Decision>` 双轴 fallback（仅对 canonical family `edit`/`bash` 生效，未知 family 仍走通用 `mode`）；`decide()` 优先级 deny>ask>allow>read-only-auto>轴覆盖>通用 mode。新增 `policy_from_config_dual()` + `decision_from_mode_str()` 抽取；旧 `policy_from_config()` 保持单轴语义（axis 字段全 None，**不**静默改行为，旧调用点零回归）。
>    - `crates/permission/src/modes.rs`：`ApprovalPolicy::OnRequest` 文档重写为 ZCode「Auto Edit」（edit=allow + bash=ask）；新增 `dual_legacy_modes() -> (Option, Option)` 暴露双轴 legacy 字符串；新增 `resolve_dual_modes(approval, config_edit, config_bash)` 把 `[permissions].edit_mode`/`.command_mode` 合并进轴默认值（config 非空则覆盖该轴，未知值 fail-closed 回退轴默认，绝不静默放宽）。`/mode build` 预设 desc 更新为「Auto Edit: edits apply, commands still ask」。
>    - `crates/permission/src/gate.rs`：`canonical_family` 把 `apply_patch` 归入 `edit` 家族（与 edit_file/write_file/move_file/search_replace 一致，新补的写工具不被双轴漏掉）。
>    - `crates/config/src/types.rs`：`PermissionsConfig` 加 `edit_mode: String` / `command_mode: String`（空=继承 mode）；`Default` 设空串。loader 的 `merge_into` 已整块替换 `permissions`，新字段天然随层覆盖，无需改。
>    - **3 处接线点**（chat REPL `commands/mod.rs` + `chat/mod.rs` + TUI `tui/app.rs`）统一改用 `resolve_dual_modes` + `policy_from_config_dual`，删去三份重复的 `legacy_mode()` + `policy_from_config()`。CLI `--ask-for-approval` help 文案补双轴说明。
>    - 测试：permission 75 个（policy +5：single-axis 无 override / dual 设轴 / 轴只影响本家族 / deny 规则仍压过轴 allow；modes +2：resolve 配置覆盖轴 / 非法值 fail-closed；gate 无改动测试仍过），workspace 474 全过，clippy（--all-targets）零 warning。
>
>
> 七家对照已全部落账。第 4 档为本轮交付。

---

### 🔄 持续同步约定（对标升级跟踪）

**原则**：七家对标产品持续演进，本仓**同步对齐**，不一次性定格。建立以下跟踪机制：

#### 跟踪节奏

| 触发 | 动作 |
|------|------|
| 季度（或对标发大版本时） | 重读各仓 CHANGELOG / release notes，比对本文档已记账项，补增量差异 |
| 用户报告"某产品新增 X" | 即时拉该仓源码核对，确认真伪后落账 |
| 本仓实现某 P0/P1 项后 | 回头核对原对标仓是否已进一步演进，避免抄到旧版 |

#### 七家仓库锚点（拉源码核对用）

| 产品 | 仓库 | 默认分支 | 读源码首选通道 |
|------|------|---------|--------------|
| Codex v3 | `openai/codex` | `main` | `cdn.jsdelivr.net/gh/openai/codex@main/`（raw 直连慢）|
| ZCode | Z.ai 闭源 SaaS | — | 官方文档 `zcode.z.ai/en/docs/*` |
| OpenCode | `anomalyco/opencode` | **`dev`**（非 main）| jsDelivr `@dev` |
| MiMo-Code | `XiaomiMiMo/MiMo-Code` | `main` | jsDelivr `@main` |
| Qwen-Code | `QwenLM/qwen-code` | `main` | jsDelivr `@main` |
| Aider | `Aider-AI/aider` | `main` | jsDelivr `@main` |
| Plandex | `plandex-ai/plandex` | `main` | jsDelivr `@main` |

> 注意：OpenCode 默认分支是 `dev` 不是 `main`（README 在 main 上 404），`sst/opencode` 旧路径已 301 重定向到 `anomalyco/opencode`。

#### 已知演进方向（下次跟踪重点看）

- **Codex**：Guardian LLM 审查、`MultiAgentMode` 是否落地到稳定版
- **ZCode**：Bot Channel / Remote Workspace 是否开放、Compose skill 库扩充
- **OpenCode**：bash arity 规则表是否扩充、per-agent Ruleset 是否支持运行时热切换
- **MiMo**：Token Efficient Mode 正则表更新、/distill auto-distill（cron-bridge 橹档，manual 已 ✅ 阶段 10）成熟度
- **Qwen**：ACP 协议标准化进度、worktree 隔离是否成为默认
- **Aider**：Repo Map 算法迭代、编辑格式新成员
- **Plandex**：三态 rewind 是否简化、proposal-only 是否成为默认执行模式

> 此约定长期有效，直到本仓功能全面对标或对标产品停更。

## dt_frame base support (✅ 2026-11-23, branch `feat/dtframe-support`)

The second first-class base after DTCloud. dt_frame is a Rust re-implementation of
GoFrame plus the `dtadmin` admin console; business code lives inside a workspace
checkout (`crates/dtadmin`), so detection keys on the **current workspace** instead of
DTCloud's global managed clone.

| Layer | Contents |
|---|---|
| Runtime | `crates/core/src/dtframe/`: workspace detection, prompt context, post-edit verify hints, module/crate index, scaffolding generator |
| Skills | `dtframe-module`, `dtframe-server`, `dtframe-setup` |
| Tools | `dtframe_modules`, `dtframe_scaffold`, `dtframe_validate`, `dtframe_server` |
| CLI | `dtcode init dtframe`, `dtcode new dtframe <name>`, `dtcode update dtframe` |
| Desktop | `DtFramePanel` and five Tauri commands |

### Follow-up candidates

- ~~**Register base tools conditionally per workspace**~~ ✅ Done: `all_builtins_scoped`
  (CLI assembly only; the Desktop registry survives project switches and stays full).
- ~~**Built-in skill visibility in the WebUI**~~ ✅ Done: `/api/skills` lists embedded skills
  (description + `builtin` marker); the WebUI panel shows them with a Built-in badge.
- ~~**Upstream (dt_frame repo) fix needed**~~ ✅ Fixed on dt_frame master (`3557fd9`, unreleased):
  the 9 tables added after the "seed data" marker in `sql/init*.sql` moved into the DDL
  section before the marker, guarded by `crates/dtadmin/tests/init_sql.rs` invariants
  (all DDL before the marker, marker word unique per file). This repo's scaffold snippet
  comments now avoid the marker word accordingly.
