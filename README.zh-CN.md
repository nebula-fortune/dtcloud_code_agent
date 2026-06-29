# DtcloudCode (Rust)

面向终端的 DeepSeek 原生 AI 编程代理 —— 用 Rust 重写。

> 灵感来自 [DeepSeek-DtcloudCode](https://github.com/esengine/DeepSeek-DtcloudCode)（Go 版），
> 本项目是遵循相同配置驱动与插件驱动架构的 Rust 全新实现，
> 围绕 DeepSeek 前缀缓存优化，长会话 token 成本更低。

## 特性

- **配置驱动。** Provider、Agent、启用的工具和插件全部声明在 `dtcloud-code.toml`，无硬编码模型。
- **多模型可组合。** DeepSeek 作为预设；任何 OpenAI 兼容端点只需配置，无需改代码。
- **插件驱动。** 外部工具通过 stdio JSON-RPC（MCP 兼容）以子进程运行；内置工具通过显式数组自注册。
- **零摩擦分发。** 单一静态二进制；`cargo build --release` 产出无运行时依赖的可执行文件。
- **Rust 性能。** 内存安全、零成本抽象、tokio 异步 I/O、带背压的流式 SSE。

## 快速开始

```bash
# 构建
cargo build --release

# 初始化（创建 dtcloud-code.toml）
./target/release/dtcloud-code setup

# 设置 API Key
export DEEPSEEK_API_KEY=sk-...

# 运行
./target/release/dtcloud-code run "解释 main.rs 文件"
./target/release/dtcloud-code run --model deepseek-pro "为这个函数添加单元测试"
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
├── tool-builtin/           # read/write/edit/move/bash/ls/glob/grep
├── permission/             # per-call 策略：allow/ask/deny 规则
├── plugin/                 # MCP 客户端（stdio + streamable-http）
└── cli/                    # main.rs，子命令路由
```

依赖方向（无环）：`cli → {core, plugin, config} → {tool, provider}`。

### 内置工具

| 工具 | 描述 | 只读 |
|------|------|------|
| `read_file` | 读取文件内容（带行号） | ✅ |
| `write_file` | 写入/创建文件（自动建父目录） | ❌ |
| `edit_file` | 替换文件中的精确文本片段 | ❌ |
| `move_file` | 重命名/移动文件 | ❌ |
| `Bash` | 运行 shell 命令（带超时） | ❌ |
| `ls` | 列出目录内容 | ✅ |
| `glob` | 按 glob 模式查找文件 | ✅ |
| `grep` | 按正则搜索文件内容 | ✅ |

### 权限规则

规则格式 `Tool(说明符)`：
- `Bash(go test:*)` — 允许任何以 `go test` 开头的命令
- `Edit(docs/**)` — 允许编辑 `docs/` 目录下的文件
- `Bash(rm -rf*)` — 拒绝危险命令

优先级：`deny > ask > allow > fallback`。只读工具默认 `Allow`。

## 路线图

| 里程碑 | 状态 | 描述 |
|--------|------|------|
| M1 | ✅ | 骨架、配置、Provider trait、CLI |
| M2 | 🔜 | 流式 SSE、Agent 主循环、tool-use 循环 |
| M3 | ✅ | 内置工具集 |
| M4 | 🔜 | 权限门控、沙箱、交互式审批 |
| M5 | 🔜 | MCP 插件客户端（stdio + streamable-http） |
| M6 | 🔜 | 上下文压缩、双模型协作、斜杠命令、TUI、serve |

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
```

## 许可证

MIT
