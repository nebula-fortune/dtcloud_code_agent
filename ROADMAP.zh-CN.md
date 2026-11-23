# DTCode 路线图

> 基于 [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) (Go) 和 [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) (Rust) 的差距分析，规划后续补充方向。

## 已完成里程碑

| 里程碑 | 提交 | 内容 |
|--------|------|------|
| M1 | `897ac6f` | 7 个 crate 工作空间，Provider/Tool trait，TOML 配置，CLI |
| M2 | `f09b6af` | 流式 SSE Agent 循环，Ctrl-C，权限门控，chat |
| M3 | *(含M1)* | 8 个内置工具 (read/write/edit/move/bash/ls/glob/grep) |
| M4 | `8ca2627` | 沙箱，交互式审批，Bash 安全检查 |
| M5 | `26aa1a1` | MCP stdio + HTTP 传输，工具适配器，参考插件 |
| M6 | `cda8219` | 压缩，协调器，斜杠命令，serve web |
| 联调 | `7b2054d` | 真实 DeepSeek API 端到端验证通过 |
| TUI | `181444a` | ratatui + crossterm 终端聊天界面 |
| **DTCloud 工具链** | `ea94e68` | DTCloud 模块开发工具链（4 工具）+ PostgreSQL + DTCloud-Plus + Flutter |
| **Agent 优化** | `0d5859a` | reject_tool 去重 / auto_mode 修复 / UTF-8 panic 修复 / session_store 连接复用与竞态修复 |
| **UI 重设计** | `5d002c5` | TUI 语义配色 + 桌面版 VS Code 风格布局 + 设计令牌系统 |
| **并发解耦** | `6521fb4..924c4b0` | 异步 IO 扫荡 + `/compact` 三阶段拆锁（summarize 不持锁）+ `SessionManager` 跨会话真并发（P1 core 池 / P2 serve / P3 feishu / P4 chat REPL）。`Agent::run(&mut self)` 全程未改 |

---

## 能力对照：AtomCode 差距已补齐

### 高价值能力

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 1 | **代码图谱工具 (8个)** | `list_symbols` `read_symbol` `find_references` `trace_callers` `trace_callees` `trace_chain` `file_deps` `blast_radius` | ✅ | `crates/tool-codegraph/`，8 工具全注册，另含 LSP 查询能力 |
| 2 | **Web 工具 (2个)** | `web_search` `web_fetch` | ✅ | `crates/tool-builtin/src/web_fetch.rs` + `web_search.rs` |
| 3 | **Session 持久化** | SQLite 持久化，`/resume` `/undo` `/compact` `/clear` `/cost` `/sessions` | ✅ | `crates/core/src/session_store.rs` + chat slash commands |
| 4 | **search_replace 工具** | 批量多行多站点替换 | ✅ | `crates/tool-builtin/src/search_replace.rs` |

### 体验与生态能力

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 5 | **Skills 系统** | `SKILL.md` + frontmatter，用户与项目技能目录，`use_skill` + `/skill` | ✅ | `crates/core/src/skills.rs` + `tool-builtin/src/use_skill.rs` |
| 6 | **change_dir 工具** | 切换 agent 工作目录并更新沙箱根目录 | ✅ | `tool-builtin/src/change_dir.rs` |
| 7 | **auto_fix 工具** | 自动 lint/typecheck 与迭代修复 | ✅ | `tool-builtin/src/auto_fix.rs` |
| 8 | **项目指令文件** | 多层 `AGENTS.md`，兼容 `CLAUDE.md` 与 `.dtcloud-code.md` | ✅ | `crates/core/src/project_instructions.rs` |
| 9 | **永久记忆** | SQLite + FTS5 BM25 跨 Session 检索 | ✅ | `crates/core/src/memory.rs` + `crates/memory/` |
| 10 | **多 Provider 预设** | Claude/DeepSeek/GLM/Qwen/Ollama/SiliconFlow | ✅ | `crates/core/src/provider_presets.rs` + `crates/provider-claude/` |
| 11 | **后台 Session** | `/bg` 多任务并行与任务管理 | ✅ | `crates/core/src/bg_session.rs` + chat handlers |

### 🟢 低价值差距（锦上添花）

| # | 特性 | AtomCode | 我们 |
|---|------|----------|------|
| 12 | OAuth 登录 | AtomGit OAuth 一键 | ✅ `dtcloud-code login/logout` 子命令，授权码流程（本地回调 server + 浏览器打开 + code 换 token），token 存 `~/.dtcloud-code/auth.json`（chmod 600），多 issuer 支持 |
| 13 | 图片/VL 预处理 | Ctrl+V 粘贴截图 + OCR | ✅ `read_image` 工具（base64+元数据+PNG/JPEG 尺寸解析），TUI Ctrl+V 剪贴板图片粘贴（xclip/wl-paste/pbpaste），chat `/image <path>` slash 命令 |
| 14 | Daemon 模式 | HTTP/SSE API server | ✅ serve 已接入 Agent（`/api/chat` 真实跑 agent，`/api/tools` 列工具） |
| 15 | Plugin 安装 | `/plugin install <git-repo>` | ✅ `dtcloud-code plugin install|list|remove` 子命令 + chat 内 `/plugin` slash；clone 到 `~/.dtcloud-code/plugins/`，加载 skills/commands，读 `plugin.toml` MCP 配置 |
| 16 | 首次运行向导 | 3 步交互式 | ✅ 3 步向导（语言+Provider 预设+确认），幂等跳过，cwd 只读时回退 `~/.dtcloud-code/config.toml` |
| 17 | Bash 后台任务 | `run_in_background: true` | ✅ detached spawn + `~/.dtcloud-code/bg/<pid>.log` |

---

## 补充计划（4 个 Phase）

### Phase 1：代码图谱 + Web 工具（最大价值提升）

**新增 10 个内置工具**，让 agent 真正能"读懂"代码库：

| 工具 | 功能 | 实现方式 | 依赖 |
|------|------|----------|------|
| `list_symbols` | 列出文件/目录中的符号（函数/类/常量） | `tree-sitter` 解析 AST | `tree-sitter` + 语言 grammar |
| `read_symbol` | 读取单个符号的完整定义 | 基于 `list_symbols` 行范围切片 | 复用 `read_file` |
| `find_references` | 查找符号的所有引用位置 | 全词匹配 + 上下文 | 复用 `grep` |
| `trace_callers` | 反向调用图 BFS | 自建调用图索引 | 调用图索引 |
| `trace_callees` | 正向调用图 BFS | 自建调用图索引 | 调用图索引 |
| `trace_chain` | 两点间最短调用链 | 双向 BFS | 复用调用图 |
| `file_deps` | 文件依赖图（import/use 分析） | 正则 + 语言规则 | 正则 |
| `blast_radius` | 变更影响面分析 | `find_references` 传递闭包 | 复用 |
| `web_search` | 网页搜索 | SearXNG / DuckDuckGo API | `reqwest` |
| `web_fetch` | 抓取网页转 Markdown | HTTP GET + HTML→Markdown | `reqwest` + `html2text` |

**新增 crate**：`crates/tool-codegraph/`（代码图谱工具集）

**预估工时**：4-6 小时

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
| `search_replace` | 多文件批量替换，支持正则 + `$1`/`$2` 捕获组 |
| `change_dir` | 切换 agent 工作目录，更新沙箱 workspace_root |
| `auto_fix` | 运行 lint/typecheck → 解析错误 → 逐个修复 → 重复直到干净 |

**预估工时**：3-4 小时

### Phase 3：Skills + 项目指令 + 永久记忆 + 多 Provider 预设

| 功能 | 实现要点 |
|------|----------|
| Skills 系统 | `SKILL.md` + YAML frontmatter（name/description），加载自 `~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`，`use_skill` 工具，`$` 菜单触发 |
| 项目指令 | `.dtcloud-code.md` 文件，内容注入 system prompt，项目级约定（技术栈/代码风格/命令） |
| 永久记忆 | `~/.dtcloud-code/memory/` 目录，`remember`/`forget`/`memory` 工具，BM25 检索 |
| Provider 预设 | 内置 Claude/GLM/Qwen/Ollama/SiliconFlow 配置模板，`/provider` 命令管理 |

**预估工时**：3-4 小时

### Phase 4：后台 Session + Bash 后台 + 首次向导 + Plugin 安装

| 功能 | 实现要点 |
|------|----------|
| `/bg` 后台 Session | 最多 16 槽位，tokio task 后台运行，`/bg list`/`/bg N`/`/bg drop N` |
| Bash 后台 | `run_in_background: true` → `tokio::process::Command` detached，返回 PID + 日志路径 |
| 首次向导 | 3 步交互：语言选择 → Provider 配置 → 完成 |
| `/plugin install` | git clone 到 `~/.dtcloud-code/plugins/`，加载 skills/commands/hooks |

**预估工时**：2-3 小时

---

## 优先级总结

| 优先级 | Phase | 核心交付 | 预估 |
|--------|-------|----------|------|
| 🔴 P0 | Phase 1 | 代码图谱 8 工具 + Web 2 工具 | 4-6 小时 |
| 🔴 P0 | Phase 2 | Session 持久化 + search_replace + auto_fix | 3-4 小时 |
| 🟡 P1 | Phase 3 | Skills + 项目指令 + 永久记忆 + 多 Provider | 3-4 小时 |
| 🟢 P2 | Phase 4 | 后台 Session + Bash 后台 + 向导 + Plugin 安装 | 2-3 小时 |

**总计**：~12-17 小时，新增约 15 个工具 + 6 个子系统，代码量预计从 4800 行增长到 ~10000 行。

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
| 6.4 | **`/undo` `/redo` 文件回滚** | ✅ 完成（已演进为 git-centric） | `crates/core/src/git_workflow.rs` | **原实现**：`undo.rs` 自建文件级快照栈（pre-write snapshot + `/undo` 还原 + `/redo` 重新应用）。**现实现**：废弃自建栈，git 当 single source of truth——每次写工具成功后 `commit_auto()` 自动提交（per-path stage + co-authorship trailer），`/undo` = `git reset --hard HEAD^`（root commit 特殊处理：删 HEAD ref + 清文件），`/diff` = `git diff`，`/changes` = `git log`。与 Aider 路线一致。chat + TUI 双路接通。注：`/redo` 在 git-centric 路线下不再单独实现（reset 后用 `git reflog` 可恢复，未做 UI）。配套 unit test 覆盖 commit/undo/diff/log/disabled 全路径。 |

**Phase 6a 期间同步落地的质量改进:**

| commit | 内容 |
|--------|------|
| `b54eb84` | 6.2 picker bug 修复 + 5 个 e2e test |
| `cd7829b` | 6.3 todowrite 谓词修复 + 10 个 unit test |

测试总数从 363 增长到 378（+15）。

### Phase 6b — 差异化（✅ 已完成，原估 ~5 小时）

| # | 特性 | 实现要点 |
|---|------|----------|
| ✅ 6.5 | **文件变更追踪 + diff 可视化** | **已实现**：commit `e499b6b`。session 内记录所有 edit/write/move，TUI 加 diff 面板（unified diff 渲染） |
| ✅ 6.6 | **`AGENTS.md` 自动生成** | **已实现（2026-07-04）**：`init` 重写为生成生态标准 `AGENTS.md`（被 `project_instructions.rs` 工作区层首选）。新增 Workspace Structure 段（Cargo.toml `[workspace] members` / package.json `workspaces`，regex-free，多行+glob+子表过滤）+ Entry Points 段。检测函数全部纯函数化便于单测，补 Python/Go/Java/CMake 命令。37 个 unit test |
| ✅ 6.7 | **外部编辑器集成** | **已实现**：`crates/cli/src/commands/editor.rs`（$EDITOR / VISUAL / vi 三级回退 + `#` 注释行清理 + trim）；chat 内 `\e` / `\e <initial>` 接通（`chat/mod.rs:191-196`），临时文件回读 |
| ✅ 6.8 | **`apply_patch` 工具** | **已实现**：应用 unified diff patch，支持 hunk 定位 + 模糊匹配；归入 `edit` 家族受双轴审批约束。第 19 个内置工具 |

### Phase 6c — 重投入（✅ 已完成，原估 ~12 小时）

| # | 特性 | 实现要点 |
|---|------|----------|
| ✅ 6.9 | **LSP 集成** | **已实现**：commit `52c1ca2`。`crates/lsp/`（client/detect/protocol/transport），持久化 LSP 客户端，goToDefinition/findReferences/hover/callHierarchy，自动检测项目语言启动对应 LSP；`tool-codegraph/lsp_query.rs` 接入查询 |
| ✅ 6.10 | **子代理系统** | **已实现**：`subagent::Subagent` 工具（第 20 个内置工具），主代理 spawn 子任务共享 sandbox/gate/registry，结果回灌 |
| ✅ 6.11 | **SQLite 持久化** | **已实现**：commit `52c1ca2`。`session_store` 迁移 JSONL → SQLite，resume / archive 结构化查询 + 索引 |

**Phase 6 总预估**：~23 小时，完成后对标 OpenCode 核心体验。

- [OpenCode](https://opencode.ai) — 体验对标参考（Plan/Build、@文件、LSP、子代理）
- [D1Box Codex](https://gitee.com/d1box/codex) — 参考项目

---

## Phase 8：生产化硬化与运行时增强（🔵 进行中）

Phase 7 工程实践落地后，针对生产部署与多轮交互体验的增量增强。本阶段特性均已交付，按主题归档如下。

### 8.1 运行时热配置（chat REPL + TUI 双通道）

| 特性 | commit | 实现要点 |
|------|--------|----------|
| **`/add-dir <path>`** | `a3691dc` | 运行时多 root 沙箱：canonicalise + dedupe 后并入 `allow_write`，`build_sandbox_with_extras` 重建沙箱，热生效无需重启；`/mode` 切换时保留累积的 extras；chat 与 TUI 均接通，`permission/sandbox.rs` 有回归测试 |
| **`/model [name]`** | `3ed80f5` `a0ff3cd` | 运行时模型热切换：`Agent::model_override` 注入 `Request.model`，provider 端点不变、不重建 handle、保留 session；`/model default` 恢复；chat 与 TUI 均接通 |

### 8.2 协调器智能化

| 特性 | commit | 实现要点 |
|------|--------|----------|
| **Goal Mode** | `a0b497e` | goal + checkpoint 持久化，跨多轮 resume，agent 围绕显式目标推进 |
| **Goal/Stop judge** | `4f1cab8` | 独立模型验证 goal 是否完成（MiMo 🔴→✅ P1 修复），避免主模型自评偏差；`judge_enabled` + `judge_model` 配置项，空时复用 executor provider |

### 8.3 权限与安全

| 特性 | commit | 实现要点 |
|------|--------|----------|
| **网络沙箱** | `ea62280` `741a72e` | Codex `NetworkSandboxPolicy` 对齐，agent 持有 `network_sandbox` 字段，`set_network_sandbox` 运行时替换（🔴 P1） |
| **Codex 元数据保护** | `008918c` | permission 元数据保护对齐 + Untrusted 命名 doc 对照 |

### 8.4 TUI 体验对齐

| 特性 | commit | 实现要点 |
|------|--------|----------|
| **TUI slash 补齐** | `b13dde5` | 与 chat REPL 对齐 9 个高频命令（/mode /model /add-dir /undo /diff /changes /cost /context /compact /clear /sessions /resume /drop） |

---

## Phase 7：参考 D1box Codex 优化工程实践（✅ 2026-07-02 完成）

参考 [D1box Codex](https://gitee.com/d1box/codex) 实施以下工程改进：

### 模块拆分（Codex <500 LOC 软规则 / <800 LOC 硬规则）

| 模块 | 拆分前 | 拆分后 |
|------|--------|--------|
| `agent.rs` (657行) | `agent/mod.rs` (impl) + `agent/types.rs` (types) | 579+94 行 |
| `chat.rs` (587行) | `chat/mod.rs` (主函数) + `chat/handlers.rs` (斜杠处理) | 300+299 行 |

### 统一开发任务（`justfile`）

```just
fmt     := "cargo fmt --all && gitoxide fmt"
clippy  := "cargo clippy --all-targets -- -D warnings"
test    := "cargo test --workspace"
audit   := "cargo deny check advisories licenses bans sources"
spell   := "pip install codespell && codespell -S '*.lock' -L 'ratatui,serde'"
machete := "cargo machete --with-metadata"
check   := "fmt && clippy && test"
```

### 依赖审计

- `cargo-deny`：许可证白名单 + 安全漏洞监控
- `cargo-machete`：`--with-metadata` 模式，消除 false positive
- `codespell`：拼写检查，ignore `ratatui`/`serde`

### 架构演进

- 新增 `dtcloud-code-secrets`：统一 secrets 获取（配置直写 → 环境变量 → OS Keyring）
- 新增 `dtcloud-code-memory`：独立 Memory crate

---

## Phase 8：桌面 GUI（✅ 2026-07-12 完成）

基于 Tauri v2 + React + Tailwind CSS 构建 VSCode 风格桌面应用。

### 8.1 — Web UI 核心重建（✅ 完成）

| # | 特性 | 状态 | 实现要点 |
|---|------|------|----------|
| 8.1.1 | **设计系统** | ✅ 完成 | `packages/design-tokens/` 共享设计令牌，DTCloud primary `#71639e`，暗色主题默认 |
| 8.1.2 | **Preact → React** | ✅ 完成 | WebUI 从 Preact 10 迁移到 React 18，统一组件模型 |
| 8.1.3 | **SVG 图标** | ✅ 完成 | 34+ 纯 SVG 图标（ActivityBar/面板/状态/主题） |
| 8.1.4 | **API 客户端 + Markdown** | ✅ 完成 | `apiClient.ts`（JSON-RPC）+ `MarkdownRenderer`（remark/rehype） |
| 8.1.5 | **TitleBar/ActivityBar/StatusBar** | ✅ 完成 | 自定义标题栏、活动栏、状态栏 |
| 8.1.6 | **ChatPanel + useChat** | ✅ 完成 | AI 对话面板、hook 状态管理 |
| 8.1.7 | **ErrorBoundary/LoadingSkeleton** | ✅ 完成 | 错误边界、加载骨架屏 |
| 8.1.8 | **App 组装** | ✅ 完成 | 主应用入口，路由/状态/主题整合 |

### 8.2 — 桌面 React 重建（✅ 完成）

| # | 特性 | 状态 | 实现要点 |
|---|------|------|----------|
| 8.2.1 | **Vue → React** | ✅ 完成 | 桌面应用从 Vue 3 迁移到 React 18 |
| 8.2.2 | **Tauri API** | ✅ 完成 | 55+ Tauri 命令封装（`tauri.ts`） |
| 8.2.3 | **Icons/ErrorBoundary/LoadingSkeleton** | ✅ 完成 | 共享组件 |
| 8.2.4 | **TitleBar** | ✅ 完成 | 自定义标题栏，Provider/Model 显示 |
| 8.2.5 | **ChatPanel** | ✅ 完成 | AI 对话面板 |
| 8.2.6 | **CodeEditor** | ✅ 完成 | Monaco Editor 集成 |
| 8.2.7 | **FileExplorer** | ✅ 完成 | 文件树浏览 |
| 8.2.8 | **TerminalPanel** | ✅ 完成 | xterm.js 多终端 |
| 8.2.9 | **GitPanel/SearchPanel/CommandPalette** | ✅ 完成 | Git/搜索/命令面板 |
| 8.2.10 | **App 组装** | ✅ 完成 | 主应用入口 |

### 8.3 — P2/P3 面板（✅ 完成）

16 个面板全部实现：Chat、Code、Terminal、FileExplorer、Git、Search、Skills、Tools、Settings、Mcp、DTCloud、Todo、Memory、Log、Help、CommandPalette。

### 8.4 — UI 优化（✅ 完成）

14 项优化：代码分割、面板拖拽、XSS 加固、Tab 告警、LoadingSkeleton、浅色主题、大列表防护、搜索高亮、多终端、ARIA 标签、CSS 动画、Toast 系统。

### 8.5 — 品牌重命名（✅ 完成）

"DTCloud Code Agent" → "DTCloud 编程智能体"，产品名统一。

### 8.6 — Skills + MCP 集成（✅ 完成）

| # | 特性 | 状态 | 实现要点 |
|---|------|------|----------|
| 8.6.1 | **配置类型** | ✅ 完成 | `McpPluginConfig`/`McpServerConfig`/`McpHeadersConfig` 类型定义 |
| 8.6.2 | **MCP 加载** | ✅ 完成 | `opencode.json` / `mcp.json` + `config.toml` 插件加载 |
| 8.6.3 | **兼容目录** | ✅ 完成 | `~/.config/opencode/skills/`、`~/.agents/skills/`、`~/.config/opencode/commands/` |
| 8.6.4 | **McpProcessManager** | ✅ 完成 | MCP 子进程管理器（start/stop/status） |
| 8.6.5 | **MCP 工具注册** | ✅ 完成 | MCP 工具注册到 Agent（`mcp__<server>__<tool>`） |
| 8.6.6 | **McpPanel** | ✅ 完成 | MCP 插件管理界面 |
| 8.6.7 | **`/skill` 命令** | ✅ 完成 | 聊天中列出/调用技能 |

### 8.7 — 内置技能（✅ 完成）

| # | 特性 | 状态 | 实现要点 |
|---|------|------|----------|
| 8.7.1 | **`rust_embed` 嵌入** | ✅ 完成 | 4 个 builtin skills 编译时嵌入 |
| 8.7.2 | **`load_builtin()`** | ✅ 完成 | `SkillRegistry` 从 builtin 加载 |
| 8.7.3 | **加载顺序** | ✅ 完成 | builtin → compat → user，同名覆盖 |
| 8.7.4 | **`builtin:` 命名空间** | ✅ 完成 | 显式命名空间前缀 |

### 8.8 — 多 Provider 管理（✅ 完成）

| # | 特性 | 状态 | 实现要点 |
|---|------|------|----------|
| 8.8.1 | **后端 `get_model_config`** | ✅ 完成 | 返回完整 Provider+Model 数据 |
| 8.8.2 | **后端 `set_model_config`** | ✅ 完成 | 保存多个 Provider 到 `config.toml` |
| 8.8.3 | **后端 `switch_model`** | ✅ 完成 | 持久化选择，支持 `provider/model` 格式 |
| 8.8.4 | **SettingsPanel** | ✅ 完成 | 多 Provider CRUD + per-provider 模型选择 |
| 8.8.5 | **TitleBar 模型显示** | ✅ 完成 | 显示 `provider/model` 格式 |
| 8.8.6 | **`/model` 命令** | ✅ 完成 | 聊天中浏览 Provider 并切换 |
| 8.8.7 | **类型定义** | ✅ 完成 | `ProviderConfig`/`ModelConfig` 统一 |

### 8.9 — 安全修复（✅ 完成）

- 路径遍历保护：`ssh_delete`、`dtcloud_delete_module` 验证路径不包含 `..`
- TOML 注入防护：`escape_toml_string` 转义特殊字符

### 统计

- 桌面应用：React + TypeScript，约 1108+ 测试通过
- Rust 后端：0 个 clippy 警告，0 个 tsc 错误
- 内置技能：8 个预装（DTCloud 与 dt_frame 各三个，加代码审查、安全审查）
- 多 Provider：支持 DeepSeek/GLM/Qwen/Claude/Ollama 等

## dt_frame 底座支持（✅ 2026-11-23，分支 `feat/dtframe-support`）

继 DTCloud 之后的第二个一等支持的底座。dt_frame 是 GoFrame 的 Rust 复刻加 `dtadmin`
管理后台，业务代码直接写在工作区检出的 `crates/dtadmin` 内，因此与 DTCloud 的“全局托管克隆”
不同，按**当前工作区**检测。

| 层 | 内容 |
|----|------|
| 运行时 | `crates/core/src/dtframe/`：工作区检测、上下文注入、编辑后校验提示、模块与 crate 索引、脚手架生成器 |
| 技能 | `dtframe-module`、`dtframe-server`、`dtframe-setup` |
| 工具 | `dtframe_modules`、`dtframe_scaffold`、`dtframe_validate`、`dtframe_server` |
| CLI | `dtcode init dtframe`、`dtcode new dtframe <name>`、`dtcode update dtframe` |
| Desktop | `DtFramePanel` 与 5 个 Tauri 命令 |

### 后续候选

- **按工作区条件注册底座工具**：目前 8 个底座工具对所有会话无条件注册，每个请求都带着
  它们的 schema；改成检测到对应底座才注册能省这部分 token，但要动两处装配点与工具数断言。
- **WebUI 里内置技能的可见性**：技能列表不进 system prompt，WebUI 技能面板只扫磁盘目录，
  内置技能在 WebUI 会话里只能靠模型自己发现（DTCloud 时代就如此，非 dt_frame 引入）。
- ~~**上游（dt_frame 仓库）待修**~~ ✅ 已在 dt_frame master 修复（`3557fd9`，未发版）：
  `sql/init*.sql` 的 9 张后加表已移入“种子数据”标记之前的 DDL 段，并由
  `crates/dtadmin/tests/init_sql.rs` 守护不变量（全部 DDL 在标记行之前、标记词全文件唯一）。
  本仓脚手架片段注释已同步避开标记词。
