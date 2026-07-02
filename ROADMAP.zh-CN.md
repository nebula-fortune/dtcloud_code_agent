# DTCloud Code Agent 路线图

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

---

## 差距分析：AtomCode 有而我们缺的

### 🔴 高价值差距（核心能力缺失）

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 1 | **代码图谱工具 (8个)** | `list_symbols` `read_symbol` `find_references` `trace_callers` `trace_callees` `trace_chain` `file_deps` `blast_radius` | ❌ 无 | **最大差距**。让模型精准定位符号/调用链，不用全量扫描，大型代码库必备 |
| 2 | **Web 工具 (2个)** | `web_search` `web_fetch` | ❌ 无 | 查文档、查 API、读 issue，日常高频使用 |
| 3 | **Session 持久化** | `~/.atomcode/sessions/`，`/resume` `/undo` `/compact` `/clear` `/cost` `/session` | ❌ 仅内存 | 长任务中断恢复、上下文回退，生产必备 |
| 4 | **search_replace 工具** | 批量多行多站点替换 | ❌ 仅 edit_file 单点替换 | 重构/重命名场景刚需 |

### 🟡 中价值差距（体验与生态）

| # | 特性 | AtomCode | 我们 | 价值说明 |
|---|------|----------|------|----------|
| 5 | **Skills 系统** | `SKILL.md` + frontmatter，`~/.atomcode/skills/` + `.atomcode/skills/`，`use_skill` 工具 + `$` 菜单 | ❌ 仅基础 slash_command | 可复用工作流（发布、审阅、调试），生态扩展核心 |
| 6 | **change_dir 工具** | `cd` 切换工作目录 | ❌ 无 | 多项目工作流 |
| 7 | **auto_fix 工具** | 自动 lint/typecheck → 迭代修复 | ❌ 无 | 自动修错循环，减少人工干预 |
| 8 | **项目指令文件** | `.atomcode.md` 项目级约定 | ❌ 无 | 让 agent 遵循项目规范（技术栈、代码风格） |
| 9 | **永久记忆** | 跨 session 持久化记忆 | ❌ 无 | 长期偏好/决策保留 |
| 10 | **多 Provider 预设** | Claude/OpenAI/DeepSeek/GLM/Qwen/Ollama/SiliconFlow | 仅 OpenAI 兼容 | 国产模型一等公民支持 |
| 11 | **后台 Session** | `/bg` 多任务并行，16 槽位 | ❌ 无 | 多任务并行，不阻塞主对话 |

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

## Phase 5：体验深化与遗留联调（🔵 进行中）

Phase 4 落地后发现若干子系统已实现但未完全联调，或体验可进一步打磨。本阶段聚焦"接线 + 流式 + 检索质量"。

| # | 特性 | 现状 | 目标 |
|---|------|------|------|
| 5.1 | **serve SSE 流式输出** | `/api/chat` 阻塞整轮返回（agent 跑完才回 JSON） | 改为 SSE `text/event-stream`，逐 chunk 推送 text delta / 工具调用 / 完成 |
| 5.2 | **`/bg` 接入 chat slash** | `BgManager` 已实现（16 槽位）但 chat 循环未调用 | chat 内 `/bg <prompt>`、`/bg list`、`/bg N`、`/bg drop N`，完成后回灌主对话 |
| 5.3 | **memory BM25 检索** | `recall` 全量线性匹配 | 自建倒排索引 + BM25 评分，top-k 截断 |
| 5.4 | **coordinato r planner+executor 联调** | `Coordinator` + `planner_model` 配置存在但未端到端跑通 | 真实两模型协作：planner 出计划 → executor 执行 → 验证 |

**预估工时**：4-6 小时

### 5.1 serve SSE 流式

当前 `chat_handler` 持锁 agent 跑完整轮再返 JSON，前端体验是"卡住→一次性出全部"。改 SSE：

- 新增 `GET /api/chat/stream`（或 `POST` 返 `text/event-stream`），handler 内 `agent.run()` 期间把 chunk 经 mpsc 推给 SSE writer
- Agent 需暴露 chunk 订阅接口（当前 chunk 直接 `eprint!` 到 stderr）。改造 Agent：可选注入 `tx: mpsc::Sender<Chunk>`，stream 时转发
- 事件类型：`text` / `tool_call` / `tool_result` / `done` / `error`
- 保留 `/api/chat`（非流式）作为兼容回退

### 5.2 `/bg` chat 接入

- chat 循环持有 `Arc<Mutex<BgManager>>` + `mpsc::UnboundedReceiver<(usize, BgStatus)>`
- `/bg <prompt>` → `manager.spawn(prompt, agent_clone, tx)`，返回 slot id
- `/bg list` → 打印各 slot 状态
- `/bg N` → 等待 slot N 完成并打印结果（或非阻塞查询）
- `/bg drop N` → `manager.drop(N)`
- 后台 task 完成时经 mpsc 通知主循环，主循环在下次读输入前 flush 通知

### 5.3 memory BM25

- `MemoryStore` 维护倒排索引：`token → Vec<(memory_id, tf)>`
- 写入时增量更新索引；查询时 BM25 评分 + top-k（默认 5）
- IDF 按 `log((N - df + 0.5) / (df + 0.5) + 1)`
- 保留全量回退：查询为空时返最近 k 条

### 5.4 coordinator planner+executor

- `Coordinator::run(prompt)`：
  1. planner provider 跑一轮，产出结构化计划（步骤列表，每步是 prompt）
  2. executor agent 按计划逐步执行，每步结果回灌 planner 校验
  3. planner 判断完成或修正
- 端到端冒烟：mock planner 返回固定计划，验证 executor 执行 + 回灌
- CLI 加 `--planner` flag 启用 coordinator 路径

---

## 参考项目

- [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) — Go 版，config/plugin-driven 架构参考
- [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) — Rust 版，代码图谱/Skills/Session/多 Provider 参考

## Phase 6：对标 OpenCode 体验深化（🔵 规划中）

基于与 OpenCode 的差距分析，聚焦"体验核心 + 差异化 + 重投入"三梯队。

### Phase 6a — 体验核心（~6 小时，P0）

| # | 特性 | 实现要点 |
|---|------|----------|
| 6.1 | **Plan/Build 双模式 TUI 切换** | Tab 键切换：Plan 只读工具集 + 不写文件；Build 全工具。复用现有 permission_gate，运行时切换 |
| 6.2 | **`@文件引用`** | TUI 输入 `@` 触发 fuzzy 文件搜索（复用 glob），选中插入消息上下文 |
| 6.3 | **`todowrite` agent 工具** | 新工具：agent 自建任务清单（JSON 持久 `~/.dtcloud-code/todos/<session>.json`），多步任务跟踪 |
| 6.4 | **`/undo` `/redo` 文件回滚** | 每次 edit/write 前 git stash 快照到 `~/.dtcloud-code/undo/<session>/`，`/undo` 回滚、`/redo` 重做 |

### Phase 6b — 差异化（~5 小时，P1）

| # | 特性 | 实现要点 |
|---|------|----------|
| 6.5 | **文件变更追踪 + diff 可视化** | session 内记录所有 edit/write/move，TUI 加 diff 面板（unified diff 渲染） |
| 6.6 | **`AGENTS.md` 自动生成** | `dtcloud-code init` 命令：agent 分析项目结构（list_symbols + read 关键文件）生成 `.dtcloud-code.md` 约定文件 |
| 6.7 | **外部编辑器集成** | chat 内 `\e` 或 `/editor` 触发 `$EDITOR` 写长消息，临时文件回读 |
| 6.8 | **`apply_patch` 工具** | 新工具：应用 unified diff patch 文件，支持 hunk 定位 + 模糊匹配 |

### Phase 6c — 重投入（~12 小时，P2）

| # | 特性 | 实现要点 |
|---|------|----------|
| 6.9 | **LSP 集成** | 新 crate `dtcloud-code-lsp`：tower-lsp 客户端，goToDefinition/findReferences/hover/callHierarchy，自动检测项目语言启动对应 LSP |
| 6.10 | **子代理系统** | `@general`/`@explore`/`@scout` 子代理，主代理可 spawn 并行子任务，结果回灌 |
### 6.11 | **SQLite 持久化** | 迁移 JSONL → SQLite（session/消息/memory），结构化查询 + 索引 |

**Phase 6 总预估**：~23 小时，完成后对标 OpenCode 核心体验。

- [OpenCode](https://opencode.ai) — 体验对标参考（Plan/Build、@文件、LSP、子代理）
- [D1Box Codex](https://gitee.com/d1box/codex) — 参考项目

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
