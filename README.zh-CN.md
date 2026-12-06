# DTCode

面向终端与桌面的 AI 编程代理 —— Rust 后端 + React/TypeScript 前端。

> 灵感来自 [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent)（Go 版），
> 本项目是遵循相同配置驱动与插件驱动架构的 Rust 全新实现，
> 围绕 DeepSeek 前缀缓存优化，长会话 token 成本更低。

## 特性

- **配置驱动。** Provider、Agent、启用的工具和插件全部声明在 `dtcloud-code.toml`，无硬编码模型。
- **多模型可组合。** DeepSeek 作为预设；任何 OpenAI 兼容端点只需配置，无需改代码。
- **插件驱动。** 外部工具通过 stdio JSON-RPC（MCP 兼容）以子进程运行；内置工具通过显式数组自注册。
- **零摩擦分发。** 单一静态二进制（7MB）；`cargo build --release` 产出无运行时依赖的可执行文件。
- **Rust 性能。** 内存安全、零成本抽象、tokio 异步 I/O、带背压的流式 SSE。
- **双模型协作。** Planner + executor 独立会话，前缀缓存稳定。Goal Mode（`--goal`）跨轮次/重启持久检查点，独立 judge 验证停止条件；`[goal].budget_tokens` 封顶单目标累计消耗——耗尽软收尾 + handoff note + 自动暂停（`--budget-reset` 重算续跑）。
- **上下文压缩。** 上下文填满时自动摘要，用户对话原样保留。
- **Prompt 缓存断点(Anthropic)。** Claude 类 provider 在三个稳定边界注入 `cache_control: ephemeral` 断点——system、最后一个工具(工具只增不减)、最后一条消息——稳定前缀跨轮保活(写入 1.25×、命中 0.1×)。兼容代理不认该字段时:`[providers.<name>.extra] disable_cache_control = true`。
- **权限与沙箱。** 每次调用门控：拒绝 > 询问 > 允许 > 回退。文件写入限制、禁止读取、Bash 安全。
- **桌面 GUI。** Tauri v2 + React + Tailwind CSS，VSCode 风格界面（TitleBar/ActivityBar/面板系统）。
- **下一步建议（桌面/WebUI）。** turn 结束且输入为空时，聊天输入框占位灰显一条「可能想说的下一句」（本地规则从本轮结果推导——改动未验证推荐跑测试、命令失败推荐修复、任务被取消推荐继续），Tab 整句填入，打字即失效；建议仅在占位层，不会自动发送。
- **多 Provider 管理。** 同时管理多个模型提供商（DeepSeek/GLM/Qwen/Claude/通义等），per-provider 模型选择与切换。
- **内置技能。** 8 个预装技能（DTCloud 与 dt_frame 各三个：模块开发、开发服务器管理、环境搭建；另有代码审查、安全审查），Skills 引擎支持自定义扩展。
- **下一步建议。** TUI 输入框主动推荐：turn 结束且输入为空时，灰色显示一条「可能想说的下一句」（本地规则从本轮结果推导——改动未验证推荐跑测试、命令失败推荐修复、任务被取消推荐继续），Tab 整句填入，打字即失效。`[chat].prompt_suggestions` 可关（默认开）。
- **多行草稿与输入历史。** Shift+Enter / Ctrl+Enter 换行（输入框随草稿自动增高，上限 9 行），↑↓ 翻阅提交历史（进入浏览态自动保存草稿，↓ 回底恢复）；历史跨会话持久化（`~/.dtcloud-code/input_history.json`，上限 100 条）。
- **空闲缓存预热(Anthropic)。** `[agent] cache_warming = true`(默认关)后,turn 结束的空闲期每 4 分钟以同前缀 `max_tokens=1` 请求触碰缓存——每次约 0.1× 读价(TTL 过期后重建则要 1.25× 写价);新 turn 开始或空闲约 32 分钟后自动停止;extended thinking 开启时跳过。
- **Code Mode(实验)。** `[codemode].enabled = true` 后模型可写 JavaScript 在 QuickJS 沙箱里编排白名单只读工具(`tools.read_file(args)` 等):批量读、代码内过滤聚合,N 次往返收敛为 1 次;无 fs/网络/timer,嵌套调用逐个过权限闸,内存/超时/输出三重上限。
- **MCP 集成。** 自动加载 `.dtcloud-code/mcp.json` / `opencode.json` / `mcp.json` 插件（同名服务器项目级覆盖全局），MCP 工具注册到 Agent。
- **SSH 管理。** 密码/密钥双认证，多连接保存/切换/删除，支持 SSH 远程执行。
- **DTCloud 面板。** 独立模块管理面板，支持创建/删除/详情查看，chat 命令驱动。
- **dt_frame 底座支持。** 对 [dt_frame](https://gitee.com/xingyun666666/dt_frame)（GoFrame 的 Rust 复刻 + `dtadmin` 管理后台）的一等支持。dt_frame 的业务代码写在工作区检出的 `crates/dtadmin` 内，所以按**当前工作区**检测并注入约定（不像 DTCloud 那样全局生效）；配套 3 个内置技能（`dtframe-module` / `dtframe-server` / `dtframe-setup`）与 4 个工具（`dtframe_modules` / `dtframe_scaffold` / `dtframe_validate` / `dtframe_server`），命令 `dtcode init dtframe`、`dtcode new dtframe <name>`、`dtcode update dtframe` 与 DTCloud 的对等。
- **多会话并发。** 每个运行时按 session id 经 `SessionManager` 路由（每会话一把锁）：serve 多标签独立服务（`X-Session-Id` 头 + `POST /api/session/new`）、feishu 按 `chat_id` 路由（多群并发）、REPL 的 `/bg` 跑独立会话。不同会话的 turn 真并行，同会话内串行。`Agent::run` 全程未改——纯锁粒度解耦。

## 快速开始

### 安装

```bash
# 方式一：克隆后运行安装脚本（Linux / macOS）
git clone --depth 1 https://atomgit.com/zyfsz/dtcloud_code_agent.git
bash dtcloud_code_agent/install.sh

# 方式二：克隆并用 Make
git clone https://atomgit.com/zyfsz/dtcloud_code_agent.git
cd dtcloud_code_agent
make install

# 方式三：手动构建
cargo build --release
cp target/release/dtcode ~/.local/bin/
```

也可以直接下载发行版（免构建）——以下以 v0.10.1 为例，新版本替换 tag 即可：

- **桌面（Deepin/deb 系）**：[DTCode_0.10.1_amd64.deb](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/DTCode_0.10.1_amd64.deb)
- **CLI（Linux）**：[dtcode-v0.10.1-x86_64-unknown-linux-gnu.tar.gz](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/dtcode-v0.10.1-x86_64-unknown-linux-gnu.tar.gz)
- **CLI（Windows）**：[dtcode-v0.10.1-x86_64-pc-windows-gnu.zip](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/dtcode-v0.10.1-x86_64-pc-windows-gnu.zip)
- 全部资产见 [Releases](https://atomgit.com/zyfsz/dtcloud_code_agent/releases)。

已安装的 `dtcode` 启动时会静默检查更新并提示升级（企业镜像可用
`DTCODE_UPDATE_MANIFEST_URL` / `DTCODE_UPDATE_DOWNLOAD_BASE` 覆盖清单与下载地址）。

### 配置与运行

```bash
# 初始化（创建 dtcloud-code.toml）
dtcode setup

# 设置 API Key
export DEEPSEEK_API_KEY=sk-...

# AtomCode 风格：直接传 prompt
dtcode "解释 main.rs 文件"

# 交互式聊天
dtcode --chat

# Web 前端
dtcode serve
```

## 命令

| 命令 | 描述 |
|---------|------|
| `dtcode setup` | 交互式安装向导（3 步：语言 + Provider + 确认） |
| `dtcode run "prompt"` | 一次性 prompt 执行 |
| `dtcode chat` | 交互式多轮对话（默认 TUI；`--simple` 为行界面） |
| `dtcode serve` | 本地 Web 前端（默认 http://127.0.0.1:8787；真实 agent 已接入） |
| `dtcode init` | 分析项目并生成 `AGENTS.md` 约定文件 |
| `dtcode init dtcloud` | 在当前目录初始化 DTCloud 项目（克隆框架、Python 环境、生成 AGENTS.md） |
| `dtcode init dtframe` | 接入 dt_frame 工作区：检测工作区与 Rust 工具链，按需生成 AGENTS.md，可选克隆上游参考源码 |
| `dtcode new dtcloud <name>` | 创建完整 DTCloud 项目（含模块骨架） |
| `dtcode new dtframe <name>` | 把 dt_frame 工作区克隆到新项目目录 |
| `dtcode plugin list` | 列出已安装插件（含 skills/cmds/mcp 标记） |
| `dtcode plugin remove <name>` | 移除已安装的插件 |
| `dtcode login [--issuer atomgit]` | OAuth 授权码登录（浏览器 + 回调 server） |
| `dtcode logout [--issuer atomgit]` | 删除已存储的 OAuth token |

## Headless / CI 集成

`dtcode run` 支持结构化输出（对齐 `claude -p --output-format json` 与 `codex exec --json` 生态惯例）：

```bash
# json：结束后输出单个结果对象（stdout 纯 JSON，日志走 stderr）
dtcode run --output-format json "重构 foo() 为迭代实现"
#   → {"type":"result","subtype":"success","is_error":false,"result":"…",
#      "session_id":"…","usage":{…},"duration_ms":…,"tool_calls":…}

# stream-json：JSONL 事件流（system/reasoning/text/tool_call/tool_result/
# turn_summary/done），最后追加 result 对象；事件结构见
# dtcloud_code_core::agent::StreamEvent
dtcode run --output-format stream-json "修复单测 test_x"

# 会话链：headless 多轮接力（与 `dtcode chat --resume <id>` 共享存储）
SID=$(dtcode run --output-format json "启动评审" | jq -r '.session_id')
dtcode run --session "$SID" "继续上一步"
```

# 会话链（--continue 自动续最近一次会话；-o 把最终回复写入文件）
SID=$(dtcode run --output-format json "启动评审" | jq -r '.session_id')
dtcode run --session "$SID" "继续上一步"
dtcode run --continue --output-format json "上一步的结论是什么？"
dtcode run --output-format json -o /tmp/review-result.md "起草发布说明"
# stdin 传入任务（`-` 占位符）；--add-dir 给 workspace-write 沙箱追加可写目录
git log -5 --oneline | dtcode run - --output-format json "总结这些提交"
dtcode run --add-dir /var/www/app --yolo "部署脚本写入 /var/www/app/deploy.sh"

CI 要点（对齐开源阵营 headless 惯例）：
- **退出码**：成功 0；agent 错误非 0；`--max-steps` 耗尽为 **53**（结果对象 `subtype="max_turns"`）；Ctrl-C 取消为 0 但 `subtype="cancelled"`。
- **空 diff 防护**：退出码 0 不代表有产出，预期改文件的步骤请追加
  `git diff --quiet` 检查，防止"无操作的绿色构建"。
- **stdout 纯净**：json/stream-json 模式下 tracing 日志自动改道 stderr，
  stdout 可直接 `jq` 消费。
- **--add-dir 语义**
- **无 Runner 的本机替代**：`scripts/install-local-ci.sh` 将轮询 watcher
  装为 systemd user 常驻服务（master 新提交自动跑 quality:quick，状态落
  `~/.dtcloud-code/ci-watch/`，独立 worktree 隔离不影响开发工作区）。
  停止：`systemctl --user disable --now dtcode-ci`。
- **ask_user 非交互降级**：headless 运行（stdin 非 TTY）时 `ask_user`
  工具不阻塞等待输入，立即按 `Unanswered` 处理并在 stderr 留痕——CI
  管道不会因模型提问而挂死；交互 TTY 行为不变。：仅扩展 workspace-write 沙箱的可写集，须绝对路径；
  默认 approval（untrusted）下非工作区写仍会被 gate 拦（Ask fails closed），
  建议搭配 `--ask-for-approval on-request`（Auto Edit：编辑自动放行）。

## 更新 DTCloud

`dtcode update` 可使 DTCloud 框架（以及 company-ai-rules）保持最新。
默认行为：始终拉取最新版本。添加 `--check` 可报告当前与最新版本差异（会执行一次刷新式 pull 以计算差异），
使用 `--strict` 可进行 CI 严格检查，使用 `--pin <sha|tag>` 可按项目固定版本（写入 `./dtcloud.lock`）。

该工具**不会将 DTCloud 代码置入本仓库**——它会在您的机器上通过 `git pull` 更新
`~/.dtcloud-code/dtcloud/`，并遵循框架自身的 LGPL-3 许可证。本仓库仍采用 MIT 许可证。

dt_frame 的上游参考源码（`~/.dtcloud-code/dtframe/`，供查阅，并给 `dtcode new dtframe` 加速）按同样方式管理，
但**不在**默认更新目标里，需要显式指定：`dtcode update dtframe`。

## 桌面应用

Tauri v2 桌面 GUI，提供 VSCode 风格开发体验：

- **TitleBar** — 自定义标题栏，显示当前 Provider/Model，支持切换
- **ActivityBar** — 左侧活动栏分组面板：Files / Search / Git、Skills / Rules / Memories / DTCloud / dt_frame、MCP / Spec / Remote、Settings
- **ChatPanel** — AI 对话面板，支持 11 个斜杠命令（含 `/model`、`/create-module`、`/list-modules`）；内置离线 QA 库命中时本地直接回复
- **CodeEditor** — Monaco Editor（语法高亮 + Diff 视图）
- **TerminalPanel** — xterm.js 多终端
- **RemotePanel** — SSH 远程连接管理（测试连通性 / 保存配置，不持久化密码）
- **SpecPanel** — 需求描述流式生成结构化技术规格文档
- **FileExplorer** — 文件树浏览 + 搜索
- **SkillsPanel** — 技能管理（内置 + 自定义）
- **DTCloudPanel** — DTCloud 模块管理（创建/删除/详情）
- **DtFramePanel** — dt_frame 业务模块（工作区与工具链状态、新建模块、模块列表与详情）
- **SettingsPanel** — 分 Tab（外观/模型/关于）；多 Provider 配置 + per-provider 模型选择 + 上下文窗口/思考程度档位；支持环境变量 API Key 识别

```bash
# 启动桌面应用
cd desktop && cargo tauri dev
```

## 配置

最小 `dtcloud-code.toml`（支持多 Provider）：

```toml
default_model = "deepseek-chat"

[[providers]]
name        = "deepseek"
kind        = "openai"
base_url    = "https://api.deepseek.com"
models      = ["deepseek-chat", "deepseek-reasoner"]
api_key_env = "DEEPSEEK_API_KEY"

[[providers]]
name        = "zhipu"
kind        = "openai"
base_url    = "https://open.bigmodel.cn/api/paas/v4"
models      = ["glm-4-flash", "glm-4-plus"]
api_key_env = "ZHIPUAI_API_KEY"

[tools]
enabled = []                  # 留空/省略 = 全部内置工具
bash_timeout_seconds = 120
## 开发

```bash
just fmt         # 格式化所有代码（gitoxide, rustfmt）
just clippy      # clippy 代码检查
just test        # 运行所有测试
just audit       # cargo-deny 依赖审计
just spell       # codespell 拼写检查
just machete     # 检测未使用依赖
just check       # 全部检查（fmt + clippy + test）

cargo build --release  # 发布二进制
```

### 项目结构

```
crates/
├── cli/                    # main.rs，命令：setup/run/chat/serve/plugin/login/logout
├── config/                # TOML 加载与解析
├── core/                  # Agent、Coordinator、Provider/Tool trait、Session、Compaction、SessionManager（每会话池）、auth、bg_session
│   └── src/agent/         # agent/mod.rs（impl）+ agent/types.rs（类型定义）
├── memory/                 # 独立 Memory crate（session持久化、BM25检索）
├── permission/            # 策略、门控、沙箱、审批器、Bash安全
├── plugin/                 # MCP 客户端（stdio + streamable-http）
├── provider-openai/        # OpenAI 兼容流式实现（SSE）
├── secrets/               # api_key 统一获取（配置直写 → 环境变量 → OS Keyring）
├── tool-builtin/          # 32 个内置工具
└── tool-codegraph/        # 12 个代码智能工具（tree-sitter）

desktop/                    # Tauri v2 桌面应用
├── src-tauri/             # Rust 后端（Tauri 命令）
├── src/                   # React + TypeScript 前端
│   ├── components/        # UI 组件
│   │   ├── layout/        # TitleBar, ActivityBar, StatusBar
│   │   ├── panels/        # ChatPanel, CodeEditor, TerminalPanel, etc.
│   │   ├── common/        # Icons, ErrorBoundary, LoadingSkeleton, Toast
│   │   └── chat/          # InputArea, MessageList, MarkdownRenderer
│   ├── hooks/             # useChat, useTheme
│   ├── lib/               # tauri.ts (API), theme.ts
│   └── types/             # TypeScript 类型定义
├── builtin_skills/        # 编译时嵌入的技能（rust_embed）
└── static/                # 静态资源

webui/                      # React + Vite Web 前端
├── src/                   # 聊天面板（轻量 Web UI）
└── index.html
```

依赖方向（无环）：`cli → {core, plugin, config} → {tool, provider}`。
桌面应用：`desktop/src-tauri → {core, config} → cli`（复用 Agent 逻辑）。

### 内置工具

跨两个 crate 共 44 个内置工具（`tool-builtin` 32 + `tool-codegraph` 12），另有 `check_quota` 在 provider 装配时按配额配置注册（运行时合计 45 个）：

**核心文件/Shell 工具**（`tool-builtin`）：

| 工具 | 描述 | 只读 |
|------|------|------|
| `read_file` | 读取文件内容（带行号） | ✅ |
| `write_file` | 写入/创建文件（自动建父目录） | ❌ |
| `edit_file` | 替换文件中的精确文本片段 | ❌ |
| `move_file` | 重命名/移动文件 | ❌ |
| `Bash` | 运行 shell 命令；`run_in_background=true` 分离运行 | ❌ |
| `ls` | 列出目录内容 | ✅ |
| `glob` | 按 glob 模式查找文件 | ✅ |
| `grep` | 按正则搜索文件内容 | ✅ |
| `search_replace` | 多文件批量替换（正则 + 捕获组） | ❌ |
| `apply_patch` | 应用 unified diff patch（hunk 定位 + 模糊匹配） | ❌ |
| `change_dir` | 切换 agent 工作目录 | ❌ |
| `auto_fix` | 运行 lint/typecheck → 解析错误 → 迭代修复 | ❌ |
| `code_review` | 只读代码审查（git diff + 三优先级审查框架） | ✅ |
| `read_image` | 读取图片 → base64 + 元数据（视觉模型） | ✅ |
| `open_file` | 跨平台打开文件（xdg-open/open/wslview） | ❌ |
| `remember`/`recall`/`forget` | 跨会话持久化记忆 | ❌ |
| `use_skill` | 调用命名技能模板 | ✅ |
| `todowrite` | 任务清单管理（树形 id + 持久化） | ❌ |
| `subagent` | 派生子代理执行子任务（共享 sandbox/权限） | ❌ |
| `ask_user` | agent 主动向用户提问 | ✅ |
| `plan_exit` | Plan 模式退出信号（提交计划待批准） | ✅ |
| `check_quota` | 会话中查询剩余 token 配额（装配时按需注册） | ✅ |

**代码图谱 + Web 工具**（`tool-codegraph`）：

| 工具 | 描述 | 只读 |
|------|------|------|
| `list_symbols` | 列出源文件中的符号（tree-sitter AST；Java/C/C++ 回落正则） | ✅ |
| `read_symbol` | 读取单个符号的完整源码 | ✅ |
| `find_references` | 查找符号的所有引用 | ✅ |
| `trace_callers` | 反向调用图 BFS | ✅ |
| `trace_callees` | 正向调用图 BFS | ✅ |
| `trace_chain` | 两符号间的最短调用链 | ✅ |
| `file_deps` | 文件依赖图（import/use 分析） | ✅ |
| `blast_radius` | 变更影响分析（传递闭包） | ✅ |
| `web_search` | 网页搜索 | ✅ |
| `web_fetch` | 获取 URL → Markdown | ✅ |
| `lsp_query` | LSP 查询（definition/hover/references/call_hierarchy/diagnostic） | ✅ |
| `repo_map` | 仓库结构图（tree-sitter AST + PageRank + token 预算） | ✅ |

### 斜杠命令（`chat` 中）

| 命令 | 描述 |
|---------|------|
| `/help`, `/h` | 显示可用命令 |
| `/quit`, `/q` | 退出 |
| `/clear` | 清空对话历史 |
| `/model` | 切换当前模型（桌面端支持浏览 Provider） |
| `/image <path>` | 读取图片（元数据 + base64） |
| `/plugin install <git-url>` | 安装插件仓库 |
| `/plugin list` | 列出已安装插件 |
| `/plugin remove <name>` | 移除插件 |
| `/create-module <name>` | 创建 DTCloud 模块 |
| `/list-modules` | 列出 DTCloud 项目模块 |
| `/skill [name]` | 列出/调用技能 |

### 内置技能

8 个预装技能，随应用分发，用户目录同名技能可覆盖：

| 技能 | 描述 |
|------|------|
| `code-review` | 代码审查 — 检查代码质量、bug 和最佳实践 |
| `dtcloud-module` | 创建/开发 DTCloud 模块（骨架生成、模型/视图/权限/控制器/测试规范与完整速查表） |
| `dtcloud-server` | 管理 DTCloud 开发服务器（start/stop/restart/status/logs） |
| `dtcloud-setup` | 从零搭建 DTCloud 开发环境（自动安装 PostgreSQL） |
| `dtframe-module` | 在 dt_frame 工作区的 dtadmin crate 内开发业务模块（五处改动流程、三方言 SQL、测试写法与踩坑清单） |
| `dtframe-server` | 管理 dtadmin 联调服务（独立构建目录、必须重启的时机） |
| `dtframe-setup` | 从零搭建 dt_frame 开发环境（工具链、工作区、可选真库、回归） |
| `security-reviewer` | 安全审查 — 检查代码中的安全漏洞和风险 |

自定义技能放在 `~/.dtcloud-code/skills/` 目录，格式为 `SKILL.md` + YAML frontmatter。

### 权限规则

规则格式 `Tool(说明符)`：
- `Bash(go test:*)` — 允许任何以 `go test` 开头的命令
- `Edit(docs/**)` — 允许编辑 `docs/` 目录下的文件
- `Bash(rm -rf*)` — 拒绝危险命令

优先级：`deny > ask > allow > fallback`。只读工具默认 `Allow`。

### MCP 插件

```toml
[[plugins]]
name    = "example"
command = "plugin-example"
type    = "stdio"              # 或 "http" 并添加 url = "..."
trusted_read_only_tools = ["echo", "wordcount"]

# [[plugins.env]]
# KEY = "value"
```

CLI 会在启动时连接已配置的 stdio 与 streamable-HTTP MCP 服务，完成 MCP 握手，通过 `tools/list` 发现工具并注册可执行适配器。连接失败的服务会显示明确警告并跳过。工具以 `mcp__<server>__<tool>` 形式暴露。`${VAR}` / `${VAR:-default}` 会在 command/args/env/url/headers 中展开。

**按需披露（on-demand disclosure）。** MCP 工具较多时不再把全部 schema 注入每轮请求，而是折叠成一份轻量目录，由内置 `mcp_tools` 工具按需 `search` / `enable`，启用后的工具才进入后续请求的 tools 列表（未启用就被调用时返回引导错误）。由 `[mcp]` 段控制：

```toml
[mcp]
on_demand = "auto"          # auto（默认，超过阈值才折叠）| always | off
disclosure_threshold = 15   # auto 模式的折叠阈值（工具总数大于该值才折叠）
startup_timeout_seconds = 10  # 启动连接整体 deadline；超时的 server 后台续连并挂进目录（auto/always），off 模式跳过并告警
```

## 路线图

详见 [ROADMAP.zh-CN.md](./ROADMAP.zh-CN.md) 基于与 AtomCode 差距分析的完整计划。

| Phase | 优先级 | 描述 |
|-------|--------|------|
| Phase 1 | 🔴 P0 | 代码图谱工具（8 个）+ Web 工具（2 个） |
| Phase 2 | 🔴 P0 | Session 持久化、search_replace、auto_fix |
| Phase 3 | 🟡 P1 | Skills、项目指令、记忆、多 Provider |
| Phase 4 | 🟢 P2 | 后台会话、Bash 后台、向导、插件安装 |
| Phase 5 | 🔵 | SSE 流式 serve、`/bg` chat 接入、记忆 BM25、planner+executor |

## DTCloud 模块开发工具链

本智能体专门为 DTCloud 模块开发提供了 4 个专用工具（计入上述 44 个内置工具）：

| 工具 | 功能 |
|------|------|
| `dtcloud_modules` | 查询可复用模块（list/detail/models/search） |
| `dtcloud_scaffold` | 一次生成完整模块骨架（Python+XML+Controller+Vue3+Flutter） |
| `dtcloud_validate` | 安装/更新/测试模块（自动 venv/addons-path/数据库） |
| `dtcloud_server` | 常驻 dev server + 热重载（--dev=reload,qweb,xml） |

完整开发流程：
```
search → scaffold → start → install → edit → update → test → logs → stop
```

支持三端代码生成：后端 Controller + Vue3 Web 前端 + Flutter 移动端 API，URL 统一为 `/api/<模块>/<模型>/<操作>`。

## dt_frame 业务模块工具链

为 dt_frame 工作区同样提供了 4 个专用工具：

| 工具 | 功能 |
|------|------|
| `dtframe_modules` | 查看工作区：业务模块（list/detail/search）与 crate 索引（crates） |
| `dtframe_scaffold` | 生成业务模块骨架：写入 handler 新文件，另给出 lib.rs / app.rs / static/app.js / 三套 SQL 的待应用片段 |
| `dtframe_validate` | 对工作区跑 cargo check / clippy / test / fmt（限时，不与联调服务抢构建目录） |
| `dtframe_server` | 联调服务管理（独立 `target-ui` 构建目录；start/stop/restart/status/logs） |

一个业务模块 = 1 个新文件 + 4 处对现有文件的插入。脚手架只写新文件，其余四处由 agent 按内置技能
`dtframe-module` 里的步骤应用，再用 `dtframe_validate` 校验：

```
modules → scaffold → 应用片段 → validate → server → validate(test)
```

## 开发

```bash
cargo check --workspace    # 类型检查所有 crate
cargo test --workspace     # 运行测试
cargo build --release      # 发布二进制（7MB）
cargo clippy --workspace   # 代码检查
npm run smoke:tui          # TUI 冒烟（仅 Windows）：真实终端 IO + mock 模型
```

TUI 冒烟（`npm run smoke:tui`，仅 Windows）在伪终端与传统控制台里驱动真实的 `dtcode`
二进制——注入按键、读屏幕原文、审批浮层、用 mock 模型跑完整的自动驾驶 turn。改了按键
处理、输入框/浮层渲染或 `scripts/tui-smoke/` 之后要跑：单测里的事件是手工构造的，
按键重复、丢空格、花屏这类问题只有真实跑一遍才看得出来。场景与断言在
`scripts/tui-smoke.mjs` 的 `SCENARIOS`，详见 `scripts/tui-smoke/README.md`。

## 额度追踪（可选）

为每个模型配置小时/周 token 预算，让 agent 自助监控用量。

`dtcloud-code.toml`:

```toml
[quota.claude-3-5-sonnet]
window = "rolling"           # rolling | natural_hour | natural_week
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000
```

每次 LLM 调用的用量自动追加到 `~/.dtcloud-code/usage.jsonl`。

- `/usage`（斜杠命令）— 打印当前会话 + 所有已配置模型的剩余额度。
- `check_quota`（工具，模型可调用）— 模型自己调用，主动决定何时精简
  输出、压缩上下文或提前收尾。

未配置：[quota.*] = 零开销、不写日志。

## 智能模型选择（可选）

DTCloud Code Agent 能按任务自动选性价比最高的模型、失败时自动降级备选、并持续校准模型能力——全程无需手动 `/model` 切换。

### 一键启用

```bash
dtcode config   # → "一键开关" → 全开（需配置 ≥2 个 provider）
```

或编辑 `dtcloud-code.toml`：

```toml
[capabilities]
router_enabled = true           # 能力漏斗：按 vision/tool/难度选模型
calibration_enabled = true      # 每 20 turn 自动校准能力卡

[fallback]
enabled = true                  # 失败自动降级到备选
circuit_threshold = 3           # 连续失败 3 次熔断
circuit_cooldown_secs = 60      # 熔断冷却（429 带 Retry-After 时动态延长）
```

### 工作原理

**三步漏斗**为每个 turn 选模型：

1. **能力门控**（硬过滤）："用户发了图片" → 只留支持 vision 的模型；"上下文 200K" → 只留 long_context 模型。
2. **擅长打分**：重构任务 → 带 `Refactor` 擅长的模型优先。
3. **难度分档**：`git commit` → trivial（flash 类）；"重构整个系统" → hard（reasoner/kimi）。

**降级链**：首选失败（provider 内层已重试 3 次后）自动换下一个 provider。瞬态错误（限流/网络/配额窗口）**绝不**污染能力卡——只有真能力错误（ContextTooLong、ModalityNotSupported）才记录。

### 命令一览

| 命令 | 说明 |
|------|------|
| `dtcode config` | 交互式：模型管理、路由预览、校准报告、一键开关 |
| `dtcode models` | 列出全部 preset 能力卡（表格） |
| `dtcode models glm-4` | 查询单个模型的完整能力卡 |
| `dtcode models --json` | JSON 输出（供脚本/CI 程序化解析） |
| `dtcode doctor` | 体检（开关/候选/覆盖文件/日志/一致性） |

### 场景示例

| 输入 | 选中模型 | 原因 |
|------|---------|------|
| `git commit 并 push` | glm-4-flash | trivial 档 + 最便宜 |
| `重构整个认证模块` | deepseek-reasoner / kimi | hard 档 + Refactor 擅长 |
| （带图片）`/tmp/error.png` | glm-4v / claude | vision 硬门控 |
| 长会话（150K token） | 256K 窗口模型 | long_context 门控 |

### REPL 粘贴图片

在 `dtcode chat` 里，消息中粘贴本地图片路径会被自动识别并路由到 vision 模型：

```
> 描述这张报错截图 /tmp/error.png
📎 检测到 1 张图片，切换 vision 路径
```

### 自我进化的能力卡

- **运行时校准**：每 20 turn 读 `capability_log.jsonl` → 校准 reliability/context_window/能力位 → 写 `preset_overrides.json`。
- **升级探测**：每 100 turn 对被翻转成 false 的能力位重发探针（检测供应商模型升级，如 glm-4 突然支持 vision）。
- **远程覆盖**：`dtcode config` → "更新 preset 能力卡" → 从 URL 拉取热更新，无需改代码。
- **持久化熔断**：熔断状态跨重启保留（`provider_health.json`）——商汤 5 小时窗口不会因重启被遗忘。

所有功能**默认关闭**（向后兼容）。单 provider 配置不受影响。

## 许可证

MIT
