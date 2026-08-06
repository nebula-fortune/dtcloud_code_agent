> 备选标题一：《把经验沉淀成资产——dtcode 的 Skills 系统、/distill 蒸馏与插件生态》
>
> 备选标题二：《别再每次从零教 AI 了：用 SKILL.md 把团队规矩一次写清》
>
> 备选标题三：《从一次性提示词到可复用资产：dtcode 的技能、蒸馏与插件三板斧》

**本文是《DTCloud Code Agent 实战手记》系列第 5 篇（技术向）。**

# 把经验沉淀成资产——Skills 系统、/distill 蒸馏与插件生态

## 一个每天都在浪费 token 的场景

用 AI 编程助手一段时间后，你可能发现自己每天都在重复同一件事：

"我们项目用 `<dtcloud>` 标签不用 `<odoo>`、列表视图用 `<list>` 不用 `<tree>`、导入路径是 `from dtcloud import ...`、模型命名用单数、每个模块必须有 `ir.model.access.csv`……"

这段话你上周敲过，昨天敲过，今天新开会话还得再敲一遍。每次会话都是从零开始教 AI 你项目的规矩——这既烧 token，也烧耐心。

团队层面的问题更严重：张三教会了 AI 一套审查套路，李四不知道，又得自己摸索一遍。**经验躺在每个人的脑子里和聊天记录里，没有变成团队的资产。**

这一篇就讲 dtcode（DTCloud Code Agent 的命令行名）给出的答案：Skills 系统、`/distill` 蒸馏、多层项目指令，以及 MCP 插件生态。核心思想一句话：**凡是值得说第二遍的话，都应该写成文件。**

## Skills 系统：一个 SKILL.md 就是一份可执行的经验

dtcode 的技能（Skill）朴素得有点出乎意料：它就是一个带 frontmatter 的 Markdown 文件，放在 `SKILL.md` 里。比如仓库内置的 `code-review` 技能长这样：

```markdown
---
name: code-review
description: 代码审查 — 检查代码质量、bug 和最佳实践
user-invocable: true
argument-hint: "[file-or-diff]"
---

你是一位资深代码审查工程师。请审查指定的代码或当前 diff。

## 审查维度
1. **正确性** — 逻辑是否正确？有无 bug？
2. **可读性** — 命名是否清晰？结构是否合理？
...
```

frontmatter 声明名字、描述、是否允许用户直接调用（`user-invocable`）、参数提示；正文就是注入给模型的指令。没有运行时、没有 DSL，会写 Markdown 就会写技能。

### 两级加载：个人的归个人，项目的归项目

技能从两个目录加载：

- `~/.dtcloud-code/skills/` — 用户级，跨所有项目可用，适合放你的个人习惯（比如提交信息风格）；
- `.dtcloud-code/skills/` — 项目级，跟着仓库走，`git clone` 下来全团队都有，适合放项目约定。

项目级技能提交进 git，新同事第一天就拥有全套团队经验——这比"入职培训口耳相传"靠谱得多。

### 两种触发方式：你叫，或者 AI 自己叫

技能有两条调用路径：

- **人主动调用**：在会话里敲 `/skill`，不带参数会弹出技能菜单（TUI 里也可以用 Ctrl+K 打开技能选择器）；`/skill code-review src/main.rs` 则直接带参调用。
- **AI 自主调用**：模型手里有一个 `use_skill` 工具，当它判断当前任务匹配某个技能的描述时，可以自己把技能内容加载进上下文。你只需要描述任务，它自己去找方法论。

### 6 段展开协议：让技能"活"起来

如果技能只是静态文本，那它和复制粘贴没区别。dtcode 给 SKILL.md 设计了一套 6 段展开协议（expand protocol），让技能在执行前动态展开：

- `$ARGUMENTS[N]` — 按位置取调用参数；
- `$N` — 单个参数的简写形式；
- `${CLAUDE_SESSION_ID}` — 当前会话 ID（写日志、关联会话时用）；
- `${CLAUDE_SKILL_DIR}` — 技能文件所在目录，技能可以引用自己目录里的附属脚本和模板；
- `` !`cmd` `` — 最实用的一条：**shell 预注入**。技能内容在交给模型之前，先执行反引号里的 shell 命令并把输出嵌进去。

最后这条意味着技能可以是"活文档"。比如一个发布技能可以在注入时先跑 `` !`git status` `` 和 `` !`git log --oneline -5` ``，模型拿到的不是"请检查当前仓库状态"这句空话，而是实实在在的最新状态输出。

### 按技能配工具白名单：信任要有边界

经验沉淀了，权限也要跟着沉淀。dtcode 支持**按技能的工具 ACL 白名单**：某个技能只允许用哪些工具，写在技能配置里。

这个设计的价值在企业场景很明显：一个只读的 `security-reviewer` 技能，就应该只有 `read_file`/`grep`/`glob` 这类只读工具，模型就算被提示注入诱导，也拿不到 `write_file` 和 `Bash` 去动你的代码。技能定义了"怎么做"，ACL 定义了"能做什么"，两层都在文件里，可审查、可版本化。

## /distill 蒸馏：让 AI 自己把经验提取出来

写技能还是要动手。dtcode 更进一步：它提供了 `/distill [focus]` 命令，**自动从最近的会话里提取高置信度的工作流模式，生成可复用的技能或命令**。

直觉上理解：你刚花两小时和 AI 一起完成了一次"新建 DTCloud 模块并跑通测试"的流程，其中有一段提示词组合拳特别好用。这时候敲一句：

```
/distill dtcloud 模块脚手架流程
```

后台就会起一个蒸馏任务，分析会话历史，把反复出现、被验证有效的模式固化成一个 SKILL.md。下次同类任务，直接 `/skill` 调用就行，不用再现场发挥。

蒸馏还可以配置成**会话启动时自动触发**（auto-distill），把"沉淀经验"从主动动作变成后台习惯。值得一提的是 2026-08-02 那轮修复里的一个细节：早期版本在 sessions.db 为空时手动 `/distill` 也会起后台任务，白烧一次 LLM 往返；现在的版本会先检查有没有会话记录，空的直接拒绝并提示。这类"守卫逻辑"在 distill 模块里有 23 个测试兜着——经验系统本身也在被经验打磨。

## 多层 AGENTS.md：项目指令的生态标准写法

Skills 是"按需调用的经验"，还有一层是"永远在场的规矩"——项目指令文件。

dtcode 采用多层 `AGENTS.md` 机制：

- 全局层：`~/.dtcloud-code/AGENTS.md`，你的个人通用偏好；
- 工作区层：项目根目录的 `AGENTS.md`，找不到时按序回退 `CLAUDE.md` → `.dtcloud-code.md`。

选择 `AGENTS.md` 这个文件名是有意为之：它是 Codex、Cursor、Cline、ZCode、OpenCode 等多家工具共同认可的生态标准。一份文件，多个工具通吃，不用为每个 AI 助手维护一套重复的配置。dtcode 的 `dtcode init` 命令还能分析项目结构后自动生成一份 `AGENTS.md` 草稿，你在此基础上改就行。

## 企业场景：company-ai-rules 作为系统提示层

个人有全局层，公司有公司层。dtcode 会把 `~/.dtcloud-code/company-ai-rules/` 目录自动加载为系统提示的一部分，优先级链是：

```
Global → Enterprise AI → Workspace
```

对做 DTCloud 开发的团队，这意味着公司的编码规范（比如"必须用 `from dtcloud import` 而非 `from odoo import`"、XML 根标签必须是 `<dtcloud>`"）可以统一放在 company-ai-rules 里，全公司所有人的每次会话都自动带上。规范升级时配合 `dtcode update` 一起拉取最新框架和规则，一处更新、全员生效。

到这里，提示词的层次就完整了：企业规矩在 company-ai-rules，项目规矩在 AGENTS.md，可调用的方法论在 Skills——三层各司其职，全部是纯文本文件，全部可以进 git。

## 插件生态：MCP 兼容，从 git 仓库一键安装

Skills 解决的是"教 AI 怎么做事"，插件解决的是"给 AI 新工具"。

dtcode 的插件走 **MCP 兼容的 stdio JSON-RPC 子进程**路线（也支持 streamable-http）：外部工具作为独立子进程运行，启动时完成 MCP 握手、`tools/list` 发现工具、注册为 `mcp__<server>__<tool>` 形式的适配器。配置长这样：

```toml
[[plugins]]
name    = "example"
command = "plugin-example"
type    = "stdio"              # or "http" with url = "..."
trusted_read_only_tools = ["echo", "wordcount"]
```

安装不需要手动写配置，直接从 git 仓库装：

```
/plugin install <git-url>
/plugin list
/plugin remove <name>
```

官方维护了一个插件市场：<https://atomgit.com/atomgit_atomcode/atomcode-plugins-official>。

安全上有个值得一提的设计（2026-08-02 的关键修复）：**插件子进程默认 `env_clear()`**，只透传 PATH/HOME/LANG 等安全子集和你显式声明的变量——也就是说，第三方插件拿不到你父进程里的 `*_API_KEY` 和 OAuth token。生态要开放，凭据要隔离，这两件事不矛盾。

## 内置技能实例：拿来即用，也拿来当模板

仓库的 `builtin_skills/` 目录自带 5 个技能，开箱可用，也是写自己技能时最好的参考模板：

- `code-review` — 代码审查：正确性、可读性、性能、错误处理、测试覆盖五维度，输出分级问题列表；
- `security-reviewer` — 安全审查：权限绕过、沙箱逃逸等维度的检查清单；
- `dtcloud-module` — DTCloud 模块开发规范速查（字段/视图/Widget/Action/安全/测试/i18n/迁移）；
- `dtcloud-server` — DTCloud 服务运维相关；
- `dtcloud-setup` — DTCloud 环境初始化指引。

注意 `security-reviewer` 的内容：它检查的不是泛泛的"有没有 SQL 注入"，而是针对 dtcode 自身权限系统的具体问题——"deny 规则能否被 shell 注入绕过""符号链接能否绕过 forbid_read"。**好的技能就是把领域专家脑子里的检查清单逐条写下来**，内置技能是很好的示范。

## 写在最后

回顾这一篇的三板斧：

1. **Skills**——把方法论写成 `SKILL.md`，两级加载、6 段展开、工具白名单，经验从此可版本化、可分发；
2. **`/distill`**——让 AI 从实战会话里自动提取高置信度模式，沉淀从"主动整理"变成"顺手为之"；
3. **多层指令 + 插件**——AGENTS.md 对齐生态标准，company-ai-rules 承载企业规范，MCP 插件扩展工具边界。

工具会用旧，模型会换代，但沉淀下来的经验文件是你的——它们不依赖任何特定模型，换个后端照样生效。这大概是"把经验沉淀成资产"最实在的含义。

---

下一篇换个视角，面向做企业业务系统的读者：dtcode 内置的 DTCloud 工具链如何用一条命令从需求走到可运行的企业模块。

项目地址：<https://gitee.com/dtcloud360/dtcloud_code_agent>，如果觉得有用欢迎 Star。
