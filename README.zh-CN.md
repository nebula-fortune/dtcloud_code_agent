# DTCloud Code Agent (Rust)

面向终端的 DeepSeek 原生 AI 编程代理 —— 用 Rust 重写。

> 灵感来自 [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent)（Go 版），
> 本项目是遵循相同配置驱动与插件驱动架构的 Rust 全新实现，
> 围绕 DeepSeek 前缀缓存优化，长会话 token 成本更低。

## 特性

- **配置驱动。** Provider、Agent、启用的工具和插件全部声明在 `dtcloud-code.toml`，无硬编码模型。
- **多模型可组合。** DeepSeek 作为预设；任何 OpenAI 兼容端点只需配置，无需改代码。
- **插件驱动。** 外部工具通过 stdio JSON-RPC（MCP 兼容）以子进程运行；内置工具通过显式数组自注册。
- **零摩擦分发。** 单一静态二进制（7MB）；`cargo build --release` 产出无运行时依赖的可执行文件。
- **Rust 性能。** 内存安全、零成本抽象、tokio 异步 I/O、带背压的流式 SSE。
- **双模型协作。** Planner + executor 独立会话，前缀缓存稳定。
- **上下文压缩。** 上下文填满时自动摘要，用户对话原样保留。
- **权限与沙箱。** 每次调用门控：拒绝 > 询问 > 允许 > 回退。文件写入限制、禁止读取、Bash 安全。

## 快速开始

### 安装

```bash
# 方式一：一行命令安装（Linux / macOS）
curl -fsSL https://gitee.com/xingyun666666/dtcloud_code_agent/raw/master/install.sh | bash

# 方式二：克隆并用 Make
git clone https://gitee.com/xingyun666666/dtcloud_code_agent.git
cd dtcloud_code_agent
make install

# 方式三：手动构建
cargo build --release
cp target/release/dtcode ~/.local/bin/
```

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
| `dtcode new dtcloud <name>` | 创建完整 DTCloud 项目（含模块骨架） |
| `dtcode plugin list` | 列出已安装插件（含 skills/cmds/mcp 标记） |
| `dtcode plugin remove <name>` | 移除已安装的插件 |
| `dtcode login [--issuer atomgit]` | OAuth 授权码登录（浏览器 + 回调 server） |
| `dtcode logout [--issuer atomgit]` | 删除已存储的 OAuth token |

## 配置

最小 `dtcloud-code.toml`：

```toml
default_model = "deepseek-flash"

[[providers]]
name        = "deepseek-flash"
kind        = "openai"
base_url    = "https://api.deepseek.com"
model       = "deepseek-chat"
api_key_env = "DEEPSEEK_API_KEY"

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
├── core/                  # Agent、Coordinator、Provider/Tool trait、Session、Compaction、auth、bg_session
│   └── src/agent/         # agent/mod.rs（impl）+ agent/types.rs（类型定义）
├── memory/                 # 独立 Memory crate（session持久化、BM25检索）
├── permission/            # 策略、门控、沙箱、审批器、Bash安全
├── plugin/                 # MCP 客户端（stdio + streamable-http）
├── provider-openai/        # OpenAI 兼容流式实现（SSE）
├── secrets/               # api_key 统一获取（配置直写 → 环境变量 → OS Keyring）
├── tool-builtin/          # 19 个内置工具
└── tool-codegraph/        # 11 个代码智能工具（tree-sitter）
```

依赖方向（无环）：`cli → {core, plugin, config} → {tool, provider}`。

### 内置工具

跨两个 crate 共 24 个内置工具：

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
| `change_dir` | 切换 agent 工作目录 | ❌ |
| `auto_fix` | 运行 lint/typecheck → 解析错误 → 迭代修复 | ❌ |
| `read_image` | 读取图片 → base64 + 元数据（视觉模型） | ✅ |
| `remember`/`recall`/`forget` | 跨会话持久化记忆 | ❌ |
| `use_skill` | 调用命名技能模板 | ✅ |

**代码图谱 + Web 工具**（`tool-codegraph`）：

| 工具 | 描述 | 只读 |
|------|------|------|
| `list_symbols` | 列出源文件中的符号（正则/文本匹配；`repo_map` 使用真实 tree-sitter AST） | ✅ |
| `read_symbol` | 读取单个符号的完整源码 | ✅ |
| `find_references` | 查找符号的所有引用 | ✅ |
| `trace_callers` | 反向调用图 BFS | ✅ |
| `trace_callees` | 正向调用图 BFS | ✅ |
| `trace_chain` | 两符号间的最短调用链 | ✅ |
| `file_deps` | 文件依赖图（import/use 分析） | ✅ |
| `blast_radius` | 变更影响分析（传递闭包） | ✅ |
| `web_search` | 网页搜索 | ✅ |
| `web_fetch` | 获取 URL → Markdown | ✅ |

### 斜杠命令（`chat` 中）

| 命令 | 描述 |
|---------|------|
| `/help`, `/h` | 显示可用命令 |
| `/quit`, `/q` | 退出 |
| `/clear` | 清空对话历史 |
| `/image <path>` | 读取图片（元数据 + base64） |
| `/plugin install <git-url>` | 安装插件仓库 |
| `/plugin list` | 列出已安装插件 |
| `/plugin remove <name>` | 移除插件 |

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
command = "dtcloud-code-plugin-example"
type    = "stdio"              # 或 "http" 并添加 url = "..."

# [[plugins.env]]
# KEY = "value"
```

工具以 `mcp__<server>__<tool>` 形式暴露。`${VAR}` / `${VAR:-default}` 在 command/args/env/url/headers 中展开。

## 路线图

详见 [ROADMAP.zh-CN.md](./ROADMAP.zh-CN.md) 基于与 AtomCode 差距分析的完整计划。

| Phase | 优先级 | 描述 |
|-------|--------|------|
| Phase 1 | 🔴 P0 | 代码图谱工具（8 个）+ Web 工具（2 个） |
| Phase 2 | 🔴 P0 | Session 持久化、search_replace、auto_fix |
| Phase 3 | 🟡 P1 | Skills、项目指令、记忆、多 Provider |
| Phase 4 | 🟢 P2 | 后台会话、Bash 后台、向导、插件安装 |
| Phase 5 | 🔵 | SSE 流式 serve、`/bg` chat 接入、记忆 BM25、planner+executor |

## 开发

```bash
cargo check --workspace    # 类型检查所有 crate
cargo test --workspace     # 运行测试
cargo build --release      # 发布二进制（7MB）
cargo clippy --workspace   # 代码检查
```

## 许可证

MIT
