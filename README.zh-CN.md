# DTCloud Code Agent (Rust)

面向终端的 DeepSeek 原生 AI 编程代理 —— 用 Rust 重写。

> 灵感来自 [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent)（Go 版），
> 本项目是遵循相同配置驱动与插件驱动架构的 Rust 全新实现，
> 围绕 DeepSeek 前缀缓存优化，长会话 token 成本更低。

## 特性

- **配置驱动。** Provider、Agent、启用的工具和插件全部声明在 `dtcloud-code.toml`，无硬编码模型。
- **多模型可组合。** DeepSeek 作为预设；任何 OpenAI 兼容端点只需配置，无需改代码。
- **插件驱动。** 外部工具通过 stdio JSON-RPC（MCP 兼容）以子进程运行；内置工具通过显式数组自注册。
- **零摩擦分发。** 单一静态二进制；`cargo build --release` 产出无运行时依赖的可执行文件。
- **Rust 性能。** 内存安全、零成本抽象、tokio 异步 I/O、带背压的流式 SSE。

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
cp target/release/dtcloud-code ~/.local/bin/
```

### 配置与运行

```bash
# 初始化（创建 dtcloud-code.toml）
dtcloud-code setup

# 设置 API Key
export DEEPSEEK_API_KEY=sk-...

# AtomCode 风格：直接传 prompt
dtcloud-code "解释 main.rs 文件"

# 交互式聊天
dtcloud-code --chat

# Web 前端
dtcloud-code serve
```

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
enabled = []                  # 留空 = 全部内置工具
bash_timeout_seconds = 120

[permissions]
mode  = "ask"                 # ask|allow|deny
deny  = ["Bash(rm -rf*)", "Bash(git push*)"]
allow = []
```

解析顺序：**命令行标志 > `./dtcloud-code.toml` > `~/.dtcloud-code/config.toml` > 内置默认值**。

## 架构

```
crates/
├── core/                   # Provider/Tool trait, Session, Agent, Coordinator
├── config/                 # TOML 加载与解析
├── provider-openai/        # OpenAI 兼容流式实现
├── tool-builtin/           # 19 个内置工具
├── tool-codegraph/         # 11 个代码图谱工具
├── permission/             # per-call 策略：allow/ask/deny 规则
├── plugin/                 # MCP 客户端（stdio + streamable-http）
└── cli/                    # main.rs，子命令路由 + TUI
```

依赖方向（无环）：`cli → {core, plugin, config} → {tool, provider}`。

### 内置工具（19 个）

| 工具 | 描述 | 只读 |
|------|------|------|
| `read_file` | 读取文件内容（带行号） | ✅ |
| `write_file` | 写入/创建文件（自动建父目录） | ❌ |
| `edit_file` | 替换文件中的精确文本片段 | ❌ |
| `move_file` | 重命名/移动文件 | ❌ |
| `Bash` | 运行 shell 命令（带超时 / 后台模式） | ❌ |
| `ls` | 列出目录内容 | ✅ |
| `glob` | 按 glob 模式查找文件 | ✅ |
| `grep` | 按正则搜索文件内容 | ✅ |
| `search_replace` | 多文件批量正则替换 | ❌ |
| `change_dir` | 切换工作目录 | ❌ |
| `auto_fix` | Lint/类型检查 → 自动修复循环 | ❌ |
| `apply_patch` | 应用 unified diff 补丁 | ❌ |
| `read_image` | 读取图片（base64 + 元数据 + 尺寸） | ✅ |
| `remember` | 持久记忆：存储键值对 | ❌ |
| `recall` | 持久记忆：BM25 搜索检索 | ✅ |
| `forget` | 持久记忆：删除键 | ❌ |
| `use_skill` | 加载 SKILL.md 模板 | ❌ |
| `todowrite` | 任务列表管理 | ❌ |
| `subagent` | 生成子代理执行子任务 | ❌ |

### 代码图谱工具（11 个）

| 工具 | 描述 | 只读 |
|------|------|------|
| `list_symbols` | 列出源文件中的符号 | ✅ |
| `read_symbol` | 读取单个符号的完整源码 | ✅ |
| `find_references` | 查找符号的所有引用 | ✅ |
| `trace_callers` | 反向调用图（谁调用了这个函数） | ✅ |
| `trace_callees` | 正向调用图（这个函数调用了谁） | ✅ |
| `trace_chain` | 两符号间的最短调用链 | ✅ |
| `file_deps` | 文件的依赖和反向依赖 | ✅ |
| `blast_radius` | 变更影响范围分析 | ✅ |
| `web_search` | DuckDuckGo 网页搜索 | ✅ |
| `web_fetch` | HTTP 取网页 → 纯文本/Markdown | ✅ |
| `lsp_query` | LSP 代码智能（定义/悬停/引用） | ✅ |

### 权限规则

规则格式 `Tool(说明符)`：
- `Bash(go test:*)` — 允许任何以 `go test` 开头的命令
- `Edit(docs/**)` — 允许编辑 `docs/` 目录下的文件
- `Bash(rm -rf*)` — 拒绝危险命令

优先级：`deny > ask > allow > fallback`。只读工具默认 `Allow`。

## 工程质量

- **173 单元测试**，覆盖全部 8 个 crate
- **0 Clippy 警告**，生产代码零 unwrap
- **CI 流水线**：fmt → clippy → build → test → release → security audit
- **Dependabot** 自动依赖更新
- **CHANGELOG.md** 记录所有版本变更

## 开发

```bash
# 检查所有 crate
cargo check --workspace

# 运行测试
cargo test --workspace

# 构建发布二进制
cargo build --release

# 代码检查
cargo clippy --workspace

# 格式化
cargo fmt --all
```

## 许可证

MIT
