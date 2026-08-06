# 一套引擎，三端协同——CLI、WebUI 与桌面版的架构取舍

> **备选标题 1**：一套引擎，三端协同——CLI、WebUI 与桌面版的架构取舍
> **备选标题 2**：同一个 Rust 内核，我们如何让它同时驱动终端、浏览器和桌面应用
> **备选标题 3**：不做三份 Agent：dtcode 三端共用一套引擎的工程实践

> 本文是《DTCloud Code Agent 实战手记》系列第 7 篇，也是系列收官篇。前 6 篇分别从全景、TUI、安全、模型路由等角度切入，本篇把镜头拉到架构层：同一个 Rust core，如何同时撑起终端 TUI、WebUI 和 Tauri 桌面端三种形态，以及我们在多会话并发、流式性能、设置持久化上踩过的坑。

## 一、一个容易被低估的问题

做 AI 编程工具，做到"终端里能聊"其实只完成了三分之一。真实用户的习惯是分裂的：有人只认终端，有人想在浏览器里边看文档边聊，有人要完整的 GUI——文件树、编辑器、内置终端一个都不能少。

最省事的解法是写三份 Agent 逻辑，各自对接各自的前端。短期快，长期死：工具行为不一致、修一个 bug 改三个地方、某个端永远落后两个版本。

dtcode 的选择是另一条路：**Agent 只有一个，住在 `crates/core` 里，三个前端都是它的"壳"**。

## 二、一套引擎：`crates/core` 与 SessionManager

看仓库的架构分层就明白了：

```
crates/
├── core/          # Session、Agent、Coordinator、SessionManager（按会话池化）、memory、skills、git_workflow……
├── config/        # TOML 配置加载与解析
├── provider-openai/   # OpenAI 兼容流式实现（SSE）
├── provider-claude/   # Anthropic Messages API 原生实现
├── tool-builtin/      # 27 个内置工具
├── tool-codegraph/    # 12 个代码图谱工具
├── permission/        # 权限门控、沙箱、审批
└── cli/           # main.rs、各子命令、TUI、WebUI
```

依赖方向是单向的：`cli → {core, plugin, config, permission} → {tool, provider}`。这意味着 TUI、serve、webui、桌面端、甚至飞书/企微机器人，拿到的都是**同一个 `Agent`**——同样的 39 个内置工具、同样的权限门控、同样的上下文压缩逻辑。行为一致不是"努力保持"出来的，是结构上就不允许不一致。

三端协同的关键枢纽是 `SessionManager`。它的设计朴素得有点不起眼：**按 session id 路由，每个会话持有一把自己的 agent 锁**。不同会话的 turn 并行跑，同一会话的 turn 串行排队。值得一提的是 `Agent::run` 本身一行没改——解耦纯粹发生在锁的粒度上。这是整个多会话体系里我们最满意的一个取舍：核心引擎对"并发"这件事完全无感知。

单一引擎的红利在修 bug 时最直观。2026-08-06 那轮审查发现 webui 的 SSE 解析会丢行：同一条事件里有多行 `data:` 时只保留最后一行，模型输出的多行代码 delta 在浏览器端被截断变形。因为解析和落库走的是同一条链路，这个修复一次到位，TUI 和桌面端根本不用跟着动。如果三端各有一份 Agent，这种修复至少要核对三遍。

## 三、TUI：默认形态，一句话带过

TUI 是 `dtcode --chat` 的默认界面，基于 ratatui，支持鼠标点击、语法高亮、可折叠文件树、浅深色主题。这一端系列第 2 篇已经详细讲过，这里不再展开——只需要记住一点：TUI 是"亲儿子"，但它用的 `Agent` 和其他两端没有任何区别。

## 四、WebUI：`dtcode serve` 的多会话并发

```bash
dtcode serve   # 默认 http://127.0.0.1:8787
```

浏览器打开就能聊，SSE 流式输出。另有 `dtcode webui` 变体（默认 18787 端口），认证做得更讲究：服务端生成一次性 UUID token，浏览器带 token 访问，后端验证后种下 HttpOnly cookie 再重定向，后续请求凭 cookie 自动认证，`/webui stop` 时清除 token 并停服。也可以在 TUI 里用 `/webui` 随手起停。

WebUI 端最值得一提的就是 SessionManager 的实战应用。**浏览器开几个标签页，就是几个独立会话**：前端请求带 `X-Session-Id` 头，新会话走 `POST /api/session/new` 拿一个 session id，之后所有请求按这个 id 路由到各自的 agent 实例。两个标签页可以同时跑两个任务互不干扰，而同一个标签页里连续发消息会老老实实排队——这正是"每会话一把锁"的直接体现。源码里 serve 的会话池上限是 32 个。

交互上，WebUI 有一个 `Ctrl+P` 全局命令面板，支持键盘导航搜索命令——给不想记斜杠命令的人一条活路。

## 五、桌面端：Tauri 壳子里的两个真实故事

`desktop/` 目录是一个 Tauri v2 + React 18 的桌面应用，Monaco 做编辑器、xterm.js 做终端。它调用的后端依然是那套 `crates/core`。这一端我们重点讲两个故事，都在 CHANGELOG 2026-08-06 那轮深度审查里有完整记录。

### 故事一：流式渲染的 O(N²) 是怎么消灭的

桌面端早期的流式输出有个隐蔽的性能问题：模型每吐一个 delta，React 就重渲染一次，而渲染里包含 markdown 解析。随着回复变长，每一帧的工作量都在涨，整体接近 O(N²)，长回复时界面明显掉帧。

修复是三件事的组合拳：

- **rAF 合帧**：text/reasoning delta 不再来一条渲一条，而是攒到 `requestAnimationFrame` 里批量提交；
- **流式期间只渲染纯文本**：ChatPanel/Review/Figma/Solo 几个面板在流式进行中跳过 markdown 渲染，等流结束才一次性 `renderMarkdown`；
- **`MessageBubble` 加 `memo`**：配合自定义比较函数，历史消息气泡不再跟着流式更新做无用重渲染。

思路一句话：**流式期间用户只需要"看到字在变多"，不需要"看到字被排版"**。排版是终点动作，不是过程动作。

同一轮还顺手收拾了桌面端的两个"慢性失血"：CodeEditor 原来每次按键都会触发整个 App 重渲染，改成变更只标 `dirty`、内容留在 Monaco model 里，保存时才经 ref 取实时内容；全局搜索面板的 debounce 形同虚设——`debounce(...)` 每次渲染都新建实例，旧 timer 清不掉，改成 ref 固定实例再加请求序号，防止旧响应覆盖新结果。这些都不是架构级问题，但攒在一起就是"这个桌面端怎么有点卡"的全部原因。

### 故事二：保存设置为什么差点弄丢 API Key

另一个 bug 更典型。桌面端设置页显示 API Key 时用掩码 `"****"`，用户改别的设置项点保存，前端把 `"****"` 原样上送，后端拿它当真 key 写盘——Key 就这么丢了。

修复是一个往返设计：**前端把掩码归一为空字符串 `""` 上送**（表示"没改"），**后端 `set_model_config` 遇到空值就从磁盘现有配置回填真实 key**（`api_key_env` 走同样的回填逻辑）。一来一回，数据不丢，掩码也不会被误当真值。这类"前端展示态污染后端持久态"的坑，做过配置页面的都懂。

## 六、跨端统一：一套设计令牌喂三端

三个界面长得不打架，靠的不是审美自觉，是 `packages/design-tokens/`：

- `tokens.json`：完整的暗/亮色板、排版、间距、动效、z-index，以及 TUI 用的 RGB 值；
- `globals.css`：CSS 自定义属性，`[data-theme="dark"]` / `[data-theme="light"]` 双主题变量；
- `tailwind.config.ts`：brand/surface/border/content 色阶、排版 scale；
- `index.ts`：TS 导出 + `themeVar()` / `tuiRgb()` 辅助函数。

WebUI 和桌面端消费 CSS 变量和 Tailwind 配置，TUI 那边 `crates/cli/src/tui/theme.rs` 的 `Palette` 结构体消费同一份 RGB 调色板。改一处 tokens，三端一起换肤。

这件事的价值要到维护时才显出来：三端是三套界面栈（ratatui 终端 UI、React + Vite 的 WebUI、Tauri 壳里的 React 桌面端），如果没有这层抽离，"品牌色微调一下"这种需求就要在三个仓库、三种语言里各改一遍，还永远对不齐。设计令牌把"看起来是同一个产品"从一句口号变成了可执行的工程约束。

## 七、会话与协作：SessionManager 的另外两张面孔

会话体系不只为"多标签页"服务，它在终端里和机器人场景里是同一套逻辑的复用：

- **`/bg` 后台会话**：`/bg <任务>` 把耗时任务丢到一个**独立的 session** 上跑，前台 REPL 不阻塞，主对话上下文不被污染；`/bg list`、`/bg drop N` 管理。
- **`/sessions` + `/resume`**：列出所有历史会话（首次对话后自动生成会话标题），`/resume <id>` 随时恢复。会话历史存在 `sessions.db` 里。
- **飞书/企微机器人**：`dtcode wecom` 和飞书集成走的还是同一个 SessionManager 架构，只是路由键从 session id 换成了 `chat_id`——每个群聊一把锁，多群并行、同群串行。企微和飞书 webhook 都做了 ack-first（立即 200 再异步处理），杜绝平台超时重推导致同一消息被执行两遍。

一套并发原语，覆盖了浏览器标签页、后台任务、IM 群聊三种看似无关的场景——这就是把路由和锁做对抽象之后的红利。

## 八、git 工作流：三端共享的安全网

最后说一条三端用户都会踩到的设计：**每次写工具调用后自动 git 提交**。

这让 AI 的每一步改动都有快照，回滚成本几乎为零：

- `/undo` 就是 `git reset`，整个 turn 回滚；
- `/diff` 看当前改动，`/changes` 看提交历史；
- `/discard <path>` 单文件回滚到 HEAD；
- `--worktree` 更进一步：在从 HEAD 拉出的临时分支里跑 Agent，跑完再决定要不要合并，主分支全程零接触。

AI 写代码最缺的不是能力，是后悔药。git 原语就是那颗后悔药，而且三端通吃。

## 九、收官：回头看这个系列

系列写到第 7 篇，可以把 dtcode 的架构观收束成三句话：

1. **Agent 逻辑只允许有一份**，所有界面都是壳；
2. **并发问题用锁的粒度解决**，不动核心引擎；
3. **三端共享的不只是代码**，还有设计令牌、会话体系和 git 安全网。

这些决策没有一个是"先进"的，但每个都经得起 1800+ 个测试和 CHANGELOG 里一轮轮真实修复的检验——2026-08-06 那轮横跨 Rust crates、webui、desktop 三端的深度审查，修掉的 bug 个个有出处，这也是开源的底气：好与不好，代码都在那里。

---

## 写在最后

《DTCloud Code Agent 实战手记》到此收官，后续我们会以版本更新笔记和实战案例的形式不定期加餐。

项目地址（MIT 协议）：

**https://gitee.com/dtcloud360/dtcloud_code_agent**

如果觉得有用，欢迎到 Gitee 点个 Star，也欢迎提 issue——CHANGELOG 里那些修复故事，很多就是从 issue 开始的。
