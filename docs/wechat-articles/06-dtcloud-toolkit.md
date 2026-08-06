> **备选标题 1**：从想法到可运行的企业模块——DTCloud 全栈开发加速
> **备选标题 2**：ERP 模块开发的一半是样板代码？这条命令帮你砍掉它
> **备选标题 3**：需求进来，模块上线：dtcode 的 DTCloud 开发工具链实战

*本文是《DTCloud Code Agent 实战手记》系列第 6 篇。这篇面向企业用户，业务价值讲得多一些，代码贴得少一些。*

## 做企业模块开发的人，都懂这种重复

如果你做过 ERP 或业务系统的二次开发，下面这套动作一定不陌生：

新需求来了——比如给客户系统加一个"设备维保管理"模块。于是你开始：

建模型文件，写字段定义；写视图 XML，form、list 各来一份；配 `ir.model.access.csv` 权限；补 `__manifest__.py` 清单；挂菜单；写测试骨架；准备 i18n 目录……

真正涉及业务逻辑的代码，可能只占三成。剩下七成是样板——每个模块都长得差不多的目录结构、每个项目都要重复一遍的环境搭建：克隆框架、建 Python 虚拟环境、装依赖、配数据库、调 addons-path。

一个熟练工程师把这些做完，半天没了。换个新人，可能两天。

DTCloud Code Agent（命令行名 `dtcode`）针对 DTCloud 生态做的第一件事，就是把这"半天"压缩成一条命令。

## 一条命令：`dtcode new dtcloud`

```bash
dtcode new dtcloud my-erp-project
```

这条命令按 README 的描述会做完四件事：

1. **自动从 Gitee 克隆 DTCloud 框架**——不用自己找仓库地址、选版本；
2. **建 Python venv 并装好依赖**——虚拟环境隔离是 DTCloud 的硬性约定，不用新人踩"系统 Python 依赖冲突"的坑；
3. **生成符合 DTCloud 约定的 `AGENTS.md`**——这份文件会成为后续所有 AI 会话的"项目宪法"：模型导入必须用 `dtcloud` 而不是 `odoo`、XML 根标签必须是 `<dtcloud>`、列表视图用 `<list>` 而不是 `<tree>`，全都写死在里面；
4. **生成完整的 addon 模块骨架**——`__manifest__.py`、models、views、security、tests、i18n、static，目录结构一次到位。

如果框架已经存在，只想在当前目录补齐环境，用 `dtcode init dtcloud`。

对企业团队来说，这一步的意义不只是省时间，更是**把"项目初始化"从个人经验变成了标准流程**。谁来做初始化，出来的结构都一样。

## 四个专用工具，覆盖模块全生命周期

项目起来之后，真正日常打交道的是 4 个 DTCloud 专用工具（它们计入 dtcode 的 39 个内置工具）：

```
search → scaffold → start → install → edit → update → test → logs → stop
```

这是官方给出的完整开发流程，对应到工具上：

**`dtcloud_modules`——先搜，别急着造轮子。** 企业系统开发里最大的浪费不是写样板，是重复实现别人写过的功能。这个工具支持 list / detail / models / search 四种查询，动手前先看看官方模块和已有模块里有没有可复用的模型。只读，随时可跑。

**`dtcloud_scaffold`——一次生成完整骨架。** 不只是 Python 模型和 XML 视图，Controller 也一并生成。两个参数值得企业用户注意：

- `generate_vue=true`：如果你用 DTCloud-Plus 的 Vue3 + Element Plus 前端方案，页面和 API 模块一起生成；
- `generate_mobile_api=true`：如果要做移动端，Flutter 的 Dart API client 和实体模型也一起出来。

三端 URL 统一为 `/api/<模块>/<模型>/<操作>` 的规范——后端接口、Web 前端调用、移动端调用，从生成那一刻起就是对齐的，不用后期再收拾"三端各写各的"的烂摊子。

**`dtcloud_validate`——安装、更新、测试一条龙。** 它是对 `odoo-bin` 的封装：`action="install"` 装模块、`action="update"` 更新、`action="test"` 跑测试。AI 生成的模块最怕"看着像、跑不了"，这一步直接把它装进真实数据库里验证——装不上、测试挂，当场暴露，不用等到交付。

**`dtcloud_server`——常驻开发服务器。** 启动带热重载的开发服务器（`--dev=reload,qweb,xml`），start / stop / restart 管理。改完代码不用手动重启，保存即生效，这是日常调试节奏的核心。

## 两个容易被忽略、但企业很在意的设计

**`addons_ai/` 目录隔离。** AI 生成的模块统一放在 `addons_ai/`，与官方 `addons/` 物理隔离。这是个朴素但关键的治理设计：哪些代码是 AI 产物、哪些是官方基线，一眼可分。代码审查、安全审计、出问题时回滚，都有明确的边界。AI 可以写得快，但不能写得"混"。

**PostgreSQL 生命周期自动化。** dtcode 会自动检测 PostgreSQL 是否存在，没有就自动安装（apt/yum/brew 三条路线都支持），并自动建库、建用户。更妙的是：**数据库状态会被注入系统提示**——AI 在写代码时就知道数据库处于什么状态，不会对着一个不存在的数据库生成安装命令。新人入职搭环境这件事，基本被消掉了。

## 企业 AI 规则层：让 AI 守你公司的规矩

通用 AI 编程工具最大的落地障碍，是"它不懂我们公司的规范"。dtcode 的答案是一个三层系统提示结构：

```
Global → Enterprise AI → Workspace
```

其中 `~/.dtcloud-code/company-ai-rules/` 是**企业 AI 规则层**——公司级的编码规范放在这里，会作为系统提示自动加载到每一次会话。字段命名规范、必须继承的 mixin、禁止使用的写法、审批流约定……写一次，全团队的 AI 都遵守。

这件事的价值在于：AI 生成代码的"方差"被公司规范收敛了。以前代码审查要反复打回的"不符合公司写法"问题，在生成阶段就少了一大半。

## 一个典型工作流：从需求到跑起来

把上面的零件串起来，一个"设备维保管理"模块的开发流程是这样的：

**需求评审完**，跟 dtcode 说一句"我要做个设备维保模块"。它会先用 `dtcloud_modules` 搜一遍——发现框架里有可复用的 `mail.thread` 消息追踪模式，决定继承而不是重造。

**然后** `dtcloud_scaffold` 生成骨架：Python 模型、XML 视图、Controller、权限 CSV，需要 Web 端就带上 `generate_vue=true`，需要巡检人员手机打卡就带上 `generate_mobile_api=true`。生成的模块落在 `addons_ai/`，不碰官方目录。

**写完业务逻辑后** `dtcloud_validate(action="install")` 把模块装进开发库，再 `action="test"` 跑一遍测试——装不上、测试挂，当场修。

**接着** `dtcloud_server` 起热重载服务器，改代码、浏览器里看效果，改完保存即刷新——这就是流程里 `edit → update → verify` 的循环。

**最后**跑测试、看日志、收工。整个过程中 PostgreSQL 是自动备好的，公司规范是 AI 自动遵守的，三端接口是生成时就对齐的。

人做的事只剩下：想清楚需求、审关键代码、拍板验收。样板和体力活，全在工具链里。

## 这套工具链是怎么被"磨"出来的

顺带说两个 CHANGELOG 里的真实故事，能看出这套工具链的打磨方向。

**一个是"生成的模块开箱即坏"的修复**（2026-08-06）：`dtcloud_create_module` 模板之前生成的 XML 用的是 `<odoo>` 根标签和 `<tree>` 列表标签——都是 Odoo 写法，在 DTCloud 5.x 的 RelaxNG 验证下直接失败。修复后统一为 `<dtcloud>` / `<list>`，模块类名转 PascalCase。这种"生成物本身要合规"的坑，只有真拿去跑过才会发现。

**另一个是 `AGENTS.md` 瘦身 83%**（37.5KB → 6.3KB）：原来完整的 DTCloud 开发速查表（字段/视图/Widget/Controller 全部规范）每轮对话都塞进 prompt，现在只留关键约定常驻，速查表下沉到内置 `dtcloud-module` skill，按需加载——每轮省约 8k token。对企业用户来说，这是实打实的 API 成本下降。

工程细节还包括：之前零测试的 `dtcloud_modules`（343 行）和 `dtcloud_server`（365 行）都补齐了测试，整个工作区 1800+ 测试保持全绿。工具链不是 demo 级别的玩具，是按生产标准在维护的。

## 结语

企业模块开发的成本结构里，"写业务逻辑"从来不是大头，"把环境搭好、把样板写对、让生成的代码守规矩"才是。dtcode 的 DTCloud 工具链做的事，就是把后者全部收进一条命令和四个工具里，让人回到需求和质量这两个真正需要人判断的地方。

下一篇是系列收官：同一个 Rust 引擎如何同时撑起终端 TUI、WebUI 和 Tauri 桌面端——三端协同的架构取舍，以及多会话并发、流式性能优化背后的真实故事。

项目地址：<https://gitee.com/dtcloud360/dtcloud_code_agent>，MIT 协议，欢迎体验。如果觉得有用，欢迎 Star。
