# 终端里的 AI 编程搭子——DTCloud Code Agent 全景介绍

> **备选标题 1**：终端里的 AI 编程搭子——DTCloud Code Agent 全景介绍
> **备选标题 2**：一个月订阅费都不用：用 Rust 写的开源 AI 编程 Agent 长什么样
> **备选标题 3**：不绑厂商、不开黑盒：dtcode，一个可以拆开看的 AI 编程搭子

> 本文是《DTCloud Code Agent 实战手记》系列第 1 篇。这一系列共 7 篇，会从全景介绍开始，逐篇深入终端 TUI、权限安全、多模型路由、Skills 生态、企业实战和三端架构，把这个开源 AI 编程 Agent 从"装上"讲到"用熟"。本篇先把读者领进门。

## 一、AI 编程工具的"老三样"烦恼

过去一年，AI 编程助手几乎成了开发者的标配。但用得久了，几个槽点总会冒出来：

**贵。** 按月订阅，轻度使用觉得亏，重度使用账单更心疼。更微妙的是，你往往说不清钱花在了哪——模型调了多少次、烧了多少 token，全靠厂商面板上的一个总数。

**黑盒。** 工具在背后怎么读你的代码、把什么内容发给了模型、执行命令前有没有拦一道，多数产品不告诉你，你也改不了。它默认全开，你只能信任。

**绑厂商。** 工具内置哪家模型，你就只能用哪家。想换 DeepSeek？想接公司内网部署的开源模型？大概率没门，或者要等官方"适配"。

我们团队做 DTCloud Code Agent（命令行叫 `dtcode`）的初衷，就是把这三件事反过来做：**开源、配置驱动、模型随便换**。这篇文章是这个系列的第一篇，先把全貌讲清楚。

## 二、dtcode 是什么

一句话：**一个用 Rust 从零实现的、DeepSeek 原生的开源 AI 编程 Agent**。

几个关键事实：

- **Rust 写的，单静态二进制。** `cargo build --release` 产出一个自包含的可执行文件（约 7MB），没有任何运行时依赖——不用装 Python，不用装 Node，扔到 `~/.local/bin/` 就能跑。
- **DeepSeek 原生。** 围绕 DeepSeek 的前缀缓存（prefix cache）做了优化，长会话下 token 成本压得更低——这对动辄几十轮工具调用的 Agent 场景很关键。
- **MIT 协议开源。** 仓库在 AtomGit 上，代码、配置、CHANGELOG 全部公开，你可以逐行看它把你的数据发去了哪里。
- **规模可观。** 工作区里 1800+ 个测试全过（最近一次 CI 验证是 1835 个），39 个内置工具（`tool-builtin` 27 个 + `tool-codegraph` 12 个，配了配额追踪的运行时还会注册第 40 个 `check_quota`）。

它不是一个"AI 聊天框"，而是一个**会动手的 Agent**：你给它一句话，它能自己读文件、改代码、跑命令、看报错、再修，直到任务完成。

## 三、三种形态：终端、浏览器、桌面

同一份 Agent 内核，三种打开方式，按你的习惯选：

**1. 终端 TUI（默认）**

`dtcode --chat` 进入基于 ratatui 的富终端界面：代码块语法高亮（syntect，支持 100+ 语言）、可折叠文件树、鼠标点击、浅色/深色主题切换（Ctrl+T）、底部状态栏实时显示模型/目录/token/当前 git 分支。习惯 VS Code 快捷键的人会发现 `Ctrl+B` 开文件树、`Ctrl+O` 看变更面板这些映射都在。

**2. Web 界面**

```bash
dtcode serve
```

本地起一个 Web 前端（默认 `http://127.0.0.1:8787`），SSE 流式输出，浏览器里对话、看工具调用过程。另有 `dtcode webui` 变体，带一次性 token 认证并自动打开浏览器。适合不喜欢纯终端、或者想给同事演示的场景。

**3. Tauri 桌面端**

`desktop/` 目录下是一个 Tauri v2 + React 的桌面应用，VS Code 风格布局：TitleBar 显示当前 Provider/Model，左侧 ActivityBar 挂着文件树、Git、Skills、记忆、设置等面板，编辑器用 Monaco，终端用 xterm.js。想要完整 GUI 体验的，`cd desktop && cargo tauri dev` 就能跑起来。

三种形态背后是同一个 `crates/core` 里的 Agent 逻辑，行为完全一致。

## 四、核心理念：配置驱动，模型可换

dtcode 最重要的设计决策只有一条：**不硬编码任何模型**。

所有的 Provider、启用的工具、插件、权限策略，都声明在一个 `dtcloud-code.toml` 里。最小配置长这样：

```toml
default_model = "deepseek-flash"

[[providers]]
name        = "deepseek-flash"
kind        = "openai"
base_url    = "https://api.deepseek.com"
model       = "deepseek-chat"
api_key_env = "DEEPSEEK_API_KEY"

[tools]
enabled = []                  # 留空 = 启用全部内置工具

[permissions]
mode  = "ask"
deny  = ["Bash(rm:*)", "Bash(git push:*)"]
```

这意味着三件事：

- **DeepSeek 是预设，不是绑定。** 开箱即用，但只是配置里的一行。
- **任何 OpenAI 兼容端点，加一段配置就能用。** 智谱 GLM、通义 Qwen、公司内网部署的 vLLM——只要是 OpenAI 兼容协议，复制粘贴改三个字段的事，不用写一行代码。
- **Claude 有原生支持。** 专门的 `provider-claude` crate 实现了 Anthropic Messages API 的原生流式调用，不是套兼容层。

配置解析顺序也很直白：**命令行 flag > 当前目录 `./dtcloud-code.toml` > 用户级 `~/.dtcloud-code/config.toml` > 内置默认值**。项目级的配置跟随仓库走，个人偏好放用户目录，互不打架。

## 五、三分钟上手

从零到第一句话，真的只要三步半：

```bash
# 1. 一行安装（Linux / macOS）
git clone --depth 1 https://atomgit.com/zyfsz/dtcloud_code_agent.git
bash dtcloud_code_agent/install.sh

# 2. 交互式初始化（3 步向导：语言 + Provider + 确认，生成 dtcloud-code.toml）
dtcode setup

# 3. 设置 API Key
export DEEPSEEK_API_KEY=sk-...

# 3.5 开始用
dtcode "解释 main.rs 这个文件"     # 一次性任务
dtcode --chat                      # 交互式多轮对话（TUI）
```

`dtcode "prompt"` 是 AtomCode 风格的用法：直接给个任务，Agent 跑完自己退出。`dtcode --chat` 则是常驻会话，里面有 `/help` 可查的几十个斜杠命令（`/model` 换模型、`/undo` 回滚、`/cost` 看 token 消耗……），后续文章会逐个展开。

## 六、能力速览：它还会这些

装完先别急着深挖，知道有这几个能力就够了——每一项都够写一篇文章，这里各给一句话：

- **Skills 技能系统**：把团队的工作流沉淀成 `SKILL.md`（放在 `~/.dtcloud-code/skills/` 或项目 `.dtcloud-code/skills/`），用 `/skill` 或 `use_skill` 工具按需加载，项目自带 DTCloud 模块开发、代码审查等内置技能。
- **权限沙箱**：每次工具调用都过一道门控（`deny > ask > allow`），危险命令（`rm -rf`、fork bomb、`curl | sh` 等 15 类）内置黑名单，即使用户配置了 allow 也会强制降级为人工确认——防 prompt injection 提权。
- **git 工作流**：每次写文件后自动 commit，`/undo` 就是 `git reset`，`/diff` 看改动，`/changes` 看历史，AI 改坏了随时回滚；`--worktree` 还能在隔离分支里跑完再决定要不要合并。
- **后台会话**：`/bg <任务>` 把耗时的活儿丢到独立后台会话去跑，前台对话不阻塞、上下文不污染，`/bg list` 随时查看进度。
- **持久记忆**：`remember`/`recall`/`forget` 三个工具基于 SQLite + FTS5 全文检索，跨会话记住你的偏好和项目约定，不用每次重新交代背景。

另外值得一提的是，CHANGELOG 里记录着这个项目真实的安全演进：比如 MCP 插件子进程默认 `env_clear()`，拿不到父进程的 `*_API_KEY`；Bash 工具同样默认隔离敏感环境变量。这些不是 PPT 上的"安全承诺"，是写死在代码里、带着测试的默认行为。

## 七、系列预告：接下来 6 篇讲什么

这个系列一共 7 篇，接下来的安排：

1. **第 1 篇（本文）**：全景介绍——dtcode 是什么，怎么装，能干什么
2. **第 2 篇**：把 IDE 搬进终端——ratatui TUI 深度拆解，终端里的完整工作台
3. **第 3 篇**：权限与沙箱——门控规则、危险命令黑名单、让 AI 干活又不出事的正确姿势
4. **第 4 篇**：智能模型选择——能力漏斗路由、失败降级链，让工具自己挑性价比最高的模型
5. **第 5 篇**：Skills 技能系统与插件生态——把团队经验沉淀成 AI 可调用的技能
6. **第 6 篇**：DTCloud 全栈开发加速——一条命令生成企业级模块（业务向，讲给做 ERP/业务系统的人）
7. **第 7 篇**：一套引擎三端协同——CLI、WebUI 与桌面版的架构取舍（系列收官）

---

## 写在最后

AI 编程工具不该是个按月收费的黑盒。dtcode 想证明的是：开源、单二进制、配置驱动的方案，体验上完全可以站得住——1800+ 个测试和每周还在更新的 CHANGELOG 是它的底气。

项目地址（MIT 协议）：

**https://atomgit.com/zyfsz/dtcloud_code_agent**

下一篇我们把镜头转向终端界面本身：ratatui 打造的 TUI 工作台，鼠标、语法高亮、文件树一个不少——终端不等于简陋。如果觉得有用，欢迎到 AtomGit 点个 Star，也欢迎在评论区聊聊你现在的 AI 编程工具用得顺不顺心。
