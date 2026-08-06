# 备选标题

> 1. 《让对的模型干对的活——能力漏斗路由、失败降级与成本控制》
> 2. 《贵模型浪费、便宜模型翻车、429 误杀模型？我写了一套模型调度体系来解决》
> 3. 《2700 行代码 + 99 个单测：一个终端 Agent 的多模型路由与节流实践》

---

# 让对的模型干对的活——能力漏斗路由、失败降级与成本控制

> 本文是《DTCloud Code Agent 实战手记》系列第 4 篇，聊的是多模型时代绕不开的问题：模型调度与成本控制。

## 开头：三个真实的烦恼

配了多个模型 provider 之后，我很快遇到三个烦恼。

第一个：**贵的模型在干便宜活**。让 `git commit 并 push` 这种一句话任务也走旗舰模型，token 账单肉眼可见地涨。

第二个：**便宜的模型在翻车**。反过来，把"重构整个认证模块"丢给 flash 类模型，产出质量不行，返工成本更高。

第三个最隐蔽：**429/额度问题误杀模型**。很多 Agent 工具会把"限流了""余额不足"当成"这个模型不行"，记入黑名单，从此再也不用——哪怕只是厂商的 5 小时配额窗口到了。一个本来好好的模型，就这样被自己的调度系统误杀了。

DTCloud Code Agent（命令行名 `dtcode`）的答案是：一套"能力漏斗路由 + 失败降级链 + 三层防误杀"的模型调度体系，外加围绕 DeepSeek prefix cache 的一整套成本节流设计。这篇聊聊我们是怎么做的。

## 能力漏斗：三步选一个模型

核心思路是一个**三步漏斗**，每个 turn 重新选一次模型：

1. **能力过滤（硬门控）**：先看任务的硬性要求。用户发了图片？只留支持 vision 的模型。上下文已经 200K？只留 long_context 模型。这一步是"能/不能"的问题，没有商量余地。
2. **擅长打分**：剩下的候选里，谁擅长这类任务？重构任务，`Refactor` 擅长的模型排前面。
3. **难度匹配**：任务分难度档位。`git commit` 是 trivial，选最便宜的 flash；"重构整个系统"是 hard，上 reasoner。

写在配置里就几行：

```toml
[capabilities]
router_enabled = true           # 能力漏斗：按 vision/tool/难度选模型
calibration_enabled = true      # 每 20 turn 自动校准能力卡

[fallback]
enabled = true                  # 失败自动降级到备选
circuit_threshold = 3           # 连续失败 3 次熔断
circuit_cooldown_secs = 60      # 熔断冷却（429 带 Retry-After 时动态延长）
```

效果可以用 `dtcode config` 里的"路由预览"直接看。几个典型场景：

| 输入 | 选中模型 | 原因 |
|------|---------|------|
| `git commit 并 push` | glm-4-flash | trivial 档 + 最便宜 |
| `重构整个认证模块` | deepseek-reasoner / kimi | hard 档 + Refactor 擅长 |
| （带图片）`/tmp/error.png` | glm-4v / claude | vision 硬门控 |
| 长会话（150K token） | 256K 窗口模型 | long_context 门控 |

REPL 里也能感知到路由发生：命中能力漏斗时会打出灰色提示 `🎯 路由: trivial → glm-4-flash`，不会闷声换模型。在 REPL 里粘贴本地图片路径（比如 `/tmp/error.png`）也会被自动识别，自动构造带附件的消息走 vision 路径；如果候选池里没有任何 vision 模型，会明确提示用户，而不是悄悄发给一个看不懂图的模型。

## ModelCapabilities：会自我进化的能力卡

每个模型背后是一张 `ModelCapabilities` 能力卡：`vision` / `tool_use` / `reasoning` / `long_context` 等能力位，加上 strengths、tier、cost。

但能力卡不是写死的静态配置——厂商会升级模型，昨天不支持 vision 的模型今天可能就支持了。所以能力卡带一个 **Evidence 机制**：

- **阈值翻转**：单次失败不会翻转能力位（默认阈值 3 次）——一次抖动不能让一个模型"被判死刑"。
- **成功回滚**：连续成功 3 次可以恢复被翻转的能力位——供应商升级后能力自动回来。
- **主动探测**：每 100 turn，对"被翻转成 false 且 evidence 显示 RuntimeVerified"的能力位重发探针。比如 glm-4 哪天突然支持 vision 了，系统会自己发现并更新能力卡。

另外每 20 turn 还有一次运行时校准：读 `capability_log.jsonl` → 重新校准 reliability/context_window/能力位 → 写 `preset_overrides.json`。能力卡也可以在 `dtcode config` 里从 URL 远程拉取热更新，不用改代码。

## 失败降级：16 种错误分类，三层防误杀

路由选完之后，真正的难点在失败处理。之前大多数实现的错误处理是把错误塌缩成一个字符串，没法区分"这个模型不行"和"这个模型现在不可用"。我们做了 `ProviderErrorTyped` 结构化错误，把 HTTP 状态码 + body 分类成 **16 种 `ProviderErrorKind`**，归成三大类：

- **瞬态类**：`RateLimited` / `Network` / `Timeout` / `ServerError` / `Overloaded` / `InsufficientBalance`
- **能力类**：`ContextTooLong` / `ModalityNotSupported` / `ToolUseNotSupported` 等
- **配置类**：`AuthFailed`、`ModelNotFound`、端点错误等

顺带一提，配额超限（`CoreError::QuotaExceeded`）不会单独立法，而是被映射成 `RateLimited` 走瞬态降级——额度问题和模型能力缺陷从一开始就被区分开。

分类是手段，目的是**三层防误杀**：

1. **错误分类层**：瞬态类的 `is_capability_issue()` 全部是 `false`——限流、断网、余额不足，绝不写入能力卡。
2. **降级决策层**：瞬态错误触发降级时不记能力卡；而且降级只在 provider 内层重试耗尽后才发生，避免外层再重试一遍的双重浪费。
3. **Evidence 层**：前面说的阈值翻转 + 成功回滚，防抖 + 可恢复。

降级链本身也很朴素：首选模型失败后自动切下一个候选 provider，连续失败 3 次熔断。两个细节值得一提：熔断器会读 429 响应里的 `Retry-After` 头动态延长冷却——商汤那种 1500 次/5 小时的窗口，Retry-After 是 18000 秒，熔断就真熔 5 小时，而不是默认 60 秒每分钟去白试一次（封顶 6 小时防恶意值）；熔断状态持久化在 `~/.dtcloud-code/provider_health.json`，重启也不会"忘了"这个 provider 还在冷却期。

降级发生时，REPL 会打印黄色提示"⚠️ {from} 失败（限流），已切换到 {to}"——我们特意把错误 kind 映射成 15 种中文原因，消除"静默降级"的困惑。

这套机制还配了一条数据采集链：每个 turn 结束写一条 `CapabilitySample`（模型 + 轮数 + 成败 + 错误分类）到 `capability_log.jsonl`，瞬态错误单独记 `transient_error` 不计能力统计。除了成败，还补了几个容易被忽略的校准信号：`failed_over_count`（这个 turn 是否发生过降级）、`user_overrode_model`（用户手动 `/model` 换模型——这是"分类器判错了"的强信号）、`user_followup`（用户紧接着重试同一问题，同样是选错模型的强信号）。校准不是拍脑袋，是基于这些真实分布做的。

前面这些设计都有单测场景兜底：`git commit` → trivial 档选最便宜的；`重构整个认证模块` → hard 档选 reasoner/claude；商汤 5 小时窗口耗尽 → 降级到备选但不记能力卡，窗口刷新后自动恢复——误杀这条路在设计层面就被堵死了。

## 成本侧：围绕 prefix cache 的节流

路由解决"用哪个模型"，成本侧解决"怎么少烧 token"。这部分是项目的立身之本之一——整个 dtcode 就是围绕 **DeepSeek prefix cache** 调优的：前缀缓存命中时 token 价格大幅下降，所以一切设计都要保证前缀稳定、输入精简。

**两模型协作保持前缀稳定。** `--planner` 模式下 planner 和 executor 跑在**独立会话**里——两个会话各自的 prompt 前缀不被对方污染，prefix cache 命中率才保得住。如果塞进同一会话，两边互相打断，缓存反复失效，协作省下的钱全赔进去了。

**Token Efficient Mode：bash 输出清洗管线。** bash 工具输出是最脏的输入源：ANSI 转义码、进度条刷屏、偶尔还混着密钥。清洗管线做四件事：ANSI/OSC 剥离、进度条折叠、密钥脱敏、长行压缩。关键设计是 **never-worse guard**：清洗完如果没变小，就保留原文——清洗不能帮倒忙。

**上下文自动压缩，用户消息逐字保留。** 上下文快满时自动摘要，但用户说的话一个字不动（用户输入是最值钱的上下文，模型自己产生的中间输出才是可压缩的）。配套还有 per-tool 输出截断（`read_file` 豁免、bash 通用上限、`web_fetch` 150 行）和 per-turn 预算。

**Managed output：大输出落盘。** 超大工具输出自动存到 `~/.dtcloud-code/outputs/<session>/<call_id>.txt`，模型只看到摘要 + 路径，需要细节自己再去读文件。阈值可配：`[output].retention_threshold_bytes`。

还有一个防失控的保险：`max_steps` 缺省上限 200 轮（显式设 0 才不限制），防止 auto 模式失控无限烧 token。

最后是**额度追踪**：可以给每个模型配滚动小时/自然周 token 预算（`[quota.<model>]`），每次 LLM 调用的用量追加到 `~/.dtcloud-code/usage.jsonl`；`/usage` 看剩余额度，`check_quota` 则是个模型自己可调用的工具——模型能主动查剩余预算，自己决定何时精简输出、压缩上下文或提前收尾。节流不只是系统的事，也让模型自己参与进来。

## 数据与上手

这套"能力漏斗路由 + 失败降级链 + 防误杀"体系，核心代码在 `crates/core/src/`（`capabilities.rs`、`capability_router.rs`、`provider_fallback.rs`、`provider_error_classify.rs`、`capability_probe.rs`、`capability_log.rs` 等），**约 2700 行 + 99 个单测**（CHANGELOG 2026-08-02 记录）。

上手很简单，所有功能默认关闭、向后兼容，单 provider 配置完全不受影响。配置 ≥2 个 provider 后：

```bash
dtcode config   # → "一键开关" → 全开
dtcode doctor   # 体检：开关/候选/覆盖文件/日志/一致性
dtcode models   # 列出全部 preset 能力卡
```

想加新模型也不用查文档填能力卡：`dtcode config` 的模型管理支持交互式添加——填基本信息（name/kind/base_url/model/api_key_env）→ 用已配置的 provider 查（`probe_via_llm`）→ 可选探针实测（`verify_with_probes`）→ 预览能力卡和"此模型会被用在什么场景"的路由预览 → 保存写回 `config.toml`。

下次想确认体系是否在正常工作时，`/status` 斜杠命令可以在 REPL 里直接看运行时面板：开关状态、当前模型、候选池各模型的能力卡摘要、本会话的轮数/token/降级计数，不用退出去跑 `dtcode doctor`。

## 写在最后

下一篇，我们聊聊怎么把团队的经验沉淀成 AI 可复用的资产——Skills 技能系统、`/distill` 蒸馏与插件生态。

项目地址：<https://gitee.com/dtcloud360/dtcloud_code_agent>。如果觉得有用，欢迎 Star。
