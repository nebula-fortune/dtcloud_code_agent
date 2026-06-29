# Reasonix Roadmap

> 基于 [DeepSeek-Reasonix](https://github.com/esengine/DeepSeek-Reasonix) (Go) 和 [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) (Rust) 的差距分析，规划后续补充方向。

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
| 12 | OAuth 登录 | AtomGit OAuth 一键 | ✅ `reasonix login/logout` 子命令，Authorization Code 流程（本地回调 server + 浏览器打开 + code 换 token），token 存 `~/.reasonix/auth.json`（chmod 600），多 issuer 支持 |
| 13 | 图片/VL 预处理 | Ctrl+V 粋试截图 + OCR | ✅ `read_image` 工具（base64+元数据+PNG/JPEG 尺寸解析），TUI Ctrl+V 剪贴板图片粘贴（xclip/wl-paste/pbpaste），chat `/image <path>` slash 命令 |
| 14 | Daemon 模式 | HTTP/SSE API server | ✅ serve 已接入 Agent（`/api/chat` 真实跑 agent，`/api/tools` 列工具） |
| 15 | Plugin 安装 | `/plugin install <git-repo>` | ✅ `reasonix plugin install|list|remove` 子命令 + chat 内 `/plugin` slash；clone 到 `~/.reasonix/plugins/`，surface skills/commands，读 `plugin.toml` MCP 配置 |
| 16 | 首次运行向导 | 3 步交互式 | ✅ 3 步向导（语言+Provider 预设+确认），幂等跳过，cwd 只读时回退 `~/.reasonix/config.toml` |
| 17 | Bash 后台任务 | `run_in_background: true` | ✅ detached spawn + `~/.reasonix/bg/<pid>.log` |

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

**预估工时**：4-6h

### Phase 2：Session 持久化 + search_replace + change_dir + auto_fix

| 功能 | 实现要点 |
|------|----------|
| Session 持久化 | `~/.reasonix/sessions/<project-hash>/<id>.jsonl`，每次 turn 追加写入 |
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
| Skills 系统 | `SKILL.md` + YAML frontmatter（name/description），加载自 `~/.reasonix/skills/` + `.reasonix/skills/`，`use_skill` 工具，`$` 菜单触发 |
| 项目指令 | `.reasonix.md` 文件，内容注入 system prompt，项目级约定（技术栈/代码风格/命令） |
| 永久记忆 | `~/.reasonix/memory/` 目录，`remember`/`forget`/`memory` 工具，BM25 检索 |
| Provider 预设 | 内置 Claude/GLM/Qwen/Ollama/SiliconFlow 配置模板，`/provider` 命令管理 |

**预估工时**：3-4h

### Phase 4：后台 Session + Bash 后台 + 首次向导 + Plugin 安装

| 功能 | 实现要点 |
|------|----------|
| `/bg` 后台 Session | 最多 16 槽位，tokio task 后台运行，`/bg list`/`/bg N`/`/bg drop N` |
| Bash 后台 | `run_in_background: true` → `tokio::process::Command` detached，返回 PID + log path |
| 首次向导 | 3 步交互：语言选择 → Provider 配置 → 完成 |
| `/plugin install` | git clone 到 `~/.reasonix/plugins/`，加载 skills/commands/hooks |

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

---

## 参考项目

- [DeepSeek-Reasonix](https://github.com/esengine/DeepSeek-Reasonix) — Go 版，config/plugin-driven 架构参考
- [AtomCode](https://atomgit.com/atomgit_atomcode/atomcode) — Rust 版，代码图谱/Skills/Session/多 Provider 参考
