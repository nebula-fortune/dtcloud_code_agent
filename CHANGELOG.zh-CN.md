# 更新日志

本文件记录了本项目所有值得注意的变更。

## [0.3.0] — 2026-07-11

### DTCloud 项目初始化

- **新增 `dtcloud` 模块**（`core/src/dtcloud.rs`，730 行，17 测试）：DTCloud 项目检测、从 Gitee 克隆框架、Python 虚拟环境搭建 + 依赖安装、企业级AI规范加载。
- **新增 CLI 子命令 `dtcode new dtcloud <name>`**：创建完整 DTCloud 项目，含模块骨架（`__manifest__.py`、models、views、security、tests、i18n、静态资源）。
- **增强 `dtcode init dtcloud`**：交互式 3 步向导，在当前目录初始化 DTCloud 环境。
- **企业级AI规范自动加载**：`~/.dtcloud-code/company-ai-rules/` 自动加载为系统提示层（Global → Enterprise AI → Workspace），提供来自 `https://gitee.com/open_product/company-ai-rules.git` 的企业级 AI 编码规范。

## [0.3.0] — 2026-07-02

### 架构

- **新增 crate `dtcloud-code-secrets`**：统一 `api_key` 获取链（配置直写 → 环境变量 → OS Keyring）。通过 `keyring` crate 支持 Linux libsecret / macOS Keychain / Windows Credential Manager，WASM 平台自动降级。
- **新增 crate `dtcloud-code-memory`**：从 `core` 拆分为独立 crate，支持 session 持久化与 BM25 检索。
- **`agent` 模块拆分**：拆分为 `agent/mod.rs`（impl，579行）+ `agent/types.rs`（类型定义）。
- **`chat` 命令拆分**：拆分为 `commands/chat/mod.rs`（主函数）+ `commands/chat/handlers.rs`（斜杠命令处理器）。
- **新增 `justfile`**：统一开发任务（`fmt`、`clippy`、`test`、`audit`、`spell`、`machete`、`check`）。

### CI / 质量

- **`cargo-deny`**：新增依赖审计，配置许可证白名单（MIT/Apache/BSD/ISC/Zlib/Unicode-3.0/CDLA-Permissive-2.0）。
- **`cargo-machete`**：新增未使用依赖检测（`--with-metadata` 模式，无 false positive）。
- **`codespell`**：新增拼写检查，忽略 `ratatui`/`serde` 误报。

### Bug 修复

- **provider merge 逻辑**：修复 `merge_into()` 对 `providers` 整体替换问题，改为按 name 匹配合并，`api_key` 配置直写现在正确生效。

## [0.2.0] — 2026-07-01

### 代码质量

- Clippy 警告从 ~40 条减少到 **0** 条（覆盖全部 8 个 crate）。
- 自动修复了 535 条 clippy::pedantic 警告（format! 内联、let…else、field_reassign_with_default、冗余闭包）。
- `cargo fmt --all` 应用于整个代码库（71 个文件，2000+ 行重新格式化）。
- 消除了 3 个 rustdoc HTML 警告。
- 移除了 33 行死代码（`parse_response`、`Event::Tick`、`ChatEntry::Tool`）。
- 所有 `.md` 文件加载器采用不区分大小写的文件扩展名比较（修复了潜在的 macOS 问题）。

### 可靠性

- **消除了所有生产环境的 `unwrap()` 调用** — 100+ 处替换为 `?` 错误传播（LSP JSON-RPC 序列化、子进程 IO、serde 反序列化）。
- `Cargo.lock` 被追踪以确保可重现构建。
- `/clear` 斜杠命令正确实现（会话重置，保留系统提示）。

### 性能

- 异步上下文中的同步 `std::fs` → `tokio::fs`（外部编辑器、消息归档）。
- 使用 `once_cell::sync::Lazy` 缓存了 3 个正则表达式集合（JS 导入解析、DDG HTML 解析）。

### 架构

- `agent.rs` 拆分：620→576 行，3 个工具函数提取到 `agent_utils.rs`。
- `chat.rs` 拆分：592→550 行，`edit_with_external_editor` 提取到 `commands/editor.rs`。
- `skills.rs` 重构：IO（文件读取）与解析（YAML frontmatter）分离，支持单元测试。

### 测试覆盖

- 测试从 47 个增加到 **173** 个（+126 个新测试，增长 268%）。
- 新增测试模块覆盖所有 crate 中的 20+ 模块。
- 涵盖 `agent_utils`、`editor`、`message`、`session`、`tool`、`provider`、`slash_command`、`bg_session`、`memory`、`skills`、`compaction`、`coordinator`、`policy`、`error` 中的纯函数。
- `tool-codegraph`（11 个工具）和 `tool-builtin`（19 个工具）的注册表测试。
- `session_store`（SQLite 往返）、`undo`（多步链）、`approver`（会话授权）的集成风格测试。

### CI

- GitHub Actions CI 工作流：fmt 检查 → clippy → 构建 → 测试 → 发布构建。

### 统计

- 8 个 crate，约 14,700 行 Rust 代码，30 个内置工具（19 个原生 + 11 个代码图谱），9 个 CLI 子命令。
- 发布二进制文件约 11 MB，零运行时依赖。
- 173 个单元测试，0 个 clippy 警告，0 个文档警告。

## [0.1.0] — 2026-06-29

### Phase 1 — 代码图谱 + Web 工具（P0）

- **8 个代码图谱工具**：`list_symbols`、`read_symbol`、`find_references`、`trace_callers`、`trace_callees`、`trace_chain`、`file_deps`、`blast_radius` — 正则/文本符号匹配、调用图 BFS、影响分析。（注：`repo_map` 是后来首个真实 tree-sitter AST 使用点。）
- **2 个 Web 工具**：`web_search`（SearXNG/DuckDuckGo）、`web_fetch`（HTTP→Markdown）。
- 新增 crate：`crates/tool-codegraph/`。

### Phase 2 — Session 持久化 + search_replace + auto_fix（P0）

- Session 持久化：`~/.dtcloud-code/sessions/<hash>/<id>.jsonl`，每次 turn 追加写入。
- 斜杠命令：`/resume`、`/undo`、`/clear`、`/compact`、`/cost`、`/session`。
- `search_replace`：多文件批量替换，支持正则 + 捕获组。
- `change_dir`：切换 agent 工作目录。
- `auto_fix`：lint/typecheck → 解析错误 → 迭代修复循环。

### Phase 3 — Skills + 项目指令 + 记忆 + 多 Provider（P1）

- Skills 系统：`SKILL.md` + YAML frontmatter，`use_skill` 工具，`~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`。
- 项目指令：`.dtcloud-code.md` 注入系统提示。
- 持久化记忆：`remember`/`recall`/`forget` 工具，`~/.dtcloud-code/memory/`。
- Provider 预设：内置 DeepSeek、GLM、Qwen、Claude、Ollama、SiliconFlow。

### Phase 4 — 后台 Session + Bash 后台 + 向导 + Plugin 安装（P2）

- 后台会话管理器：`BgManager`（16 槽位），tokio task 生成。
- 首次运行向导：3 步（语言 → Provider 预设 → 确认），幂等，cwd 只读回退。
- 插件安装：`dtcloud-code plugin install|list|remove` CLI + `/plugin` slash。Git clone → 加载 skills/commands/MCP。

### 低价值差距补齐（#12–#17）

- **#14 Daemon 模式**：`serve` 连接到真实 Agent（`/api/chat` 运行 agent，`/api/tools` 列出工具）。
- **#17 Bash 后台**：`run_in_background=true` → 分离生成（setsid）+ `~/.dtcloud-code/bg/<pid>.log`。
- **#16 首次运行向导**：3 步交互式，幂等跳过，只读 cwd 回退到 `~/.dtcloud-code/config.toml`。
- **#15 插件安装**：`dtcloud-code plugin install|list|remove` + chat 内 `/plugin` slash。
- **#12 OAuth 登录**：`dtcloud-code login/logout`，授权码流程（本地回调 server + 浏览器 + token 交换），`~/.dtcloud-code/auth.json`（chmod 600）。
- **#13 图片/VL**：`read_image` 工具（base64 + 元数据 + PNG/JPEG 尺寸解析），TUI Ctrl+V 剪贴板粘贴（xclip/wl-paste/pbpaste），`/image <path>` slash。

### Phase 5 — 体验优化（🔵）

- **5.1 SSE 流式 serve**：`POST /api/chat/stream` 返回 `text/event-stream`，包含 `text`/`tool_call`/`tool_result`/`done`/`error` 事件。前端 JS 重写以支持增量显示。
- **5.2 `/bg` chat 接入**：chat 循环中的 `/bg <prompt>`、`/bg list`、`/bg drop <N>` 斜杠命令。每个提示前刷新完成通知。
- **5.3 记忆 BM25**：`recall` 搜索从线性子串匹配升级为 BM25 评分（K1=1.2，B=0.75，top-5，键权重 2 倍）。空查询 → 按修改时间取最近 k 条。
- **5.4 Coordinator `--planner`**：`dtcloud-code run --planner` 启用双模型协作（planner → 计划 → executor）。独立会话，前缀缓存稳定。

### 质量

- 所有构建警告清零（未使用导入，TUI 变体上的 dead_code allow）。
- README 扩展：9 个 CLI 子命令，24 个内置工具表，斜杠命令表，Phase 5 路线图。
- ROADMAP 更新：Phase 1-4 + 全部 17 个差距标记 ✅；Phase 5 部分包含设计说明。
- 单元测试：核心、tool-builtin、cli（auth、bash、plugin_install、login、read_image、memory BM25）共 20+ 项。
- 端到端冒烟测试：安装向导（4 种路径），插件安装（6 种路径）。

### 统计

- 9 个 crate，约 9400 行 Rust 代码，25 个内置工具，9 个 CLI 子命令。
- 发布二进制文件约 7 MB，零运行时依赖。
