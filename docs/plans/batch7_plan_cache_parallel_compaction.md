# Batch 7.3 / 7.4 / 7.5 合并实施计划：Prompt cache 保全 · 只读工具并行执行 · compaction 用量校准

- 分支：`feat/batch7-rfc`（本文档只做计划，不含生产代码改动）
- 日期：2026-10-21
- 对标证据：`reports/oss-bench-2026-10/popular-cli-agents.md`、`reports/oss-bench-2026-10/codex-opencode.md`、`reports/oss-bench-2026-10/popular-ide-agents.md`
- 阅读方式：所有 `file:line` 均为本轮在 feat/batch7-rfc 工作区实际读到的行号，不是推断。

---

## 7.3 Prompt cache 保全

**对标**：Pi 的 prompt cache 保全三件事——GPT-6 thinking level 变更不失效（#10853）、Kimi Code 中途加工具不失效（#10720）、`serializeConversation` 省略 thinking blocks（`reports/oss-bench-2026-10/popular-cli-agents.md:58`）；goose v1.46 的 cache-safe 请求组装（append-only turn context）（同文件 `:98`）。

### 现状盘点

请求组装链路：

- `crates/core/src/provider.rs:47-69`：`Request` 的 `messages`/`tools` 已是 `Arc<Vec<_>>`（零拷贝快照），`model: Option<String>`（`/model` 运行时覆盖）、`reasoning_effort: Option<ReasoningEffort>`（`/effort`，`provider.rs:59-64`）、`max_tokens`。
- `crates/provider-openai/src/lib.rs:111` `build_body`：messages 全量线性 `serialize_message`（`:166`），随后 `model`、`max_tokens`、`tools`、`reasoning_effort` 顶层字段。没有任何会打乱前缀的重排逻辑；也没有 cache 专用头（OpenAI 系自动前缀缓存）。
- `crates/provider-claude/src/lib.rs:117` `build_body`：system 提升到顶层 `system` 字段；`apply_cache_breakpoints`（`:177-219`）已注入 3 个 `cache_control` 断点（system / 最后一个 tool / 最后一条消息末 block），注释明确"tools 只增不减——MCP 按需披露——且顺序稳定"。
- `crates/core/src/agent/turn.rs:259-266`：每轮 `Request` 组装 = `tools_snapshot()` + `session.messages_arc()` + `model_override` + `reasoning_effort`。模型路由只在 `step == 1` 改 `model_override`（`turn.rs:156-241`），turn 内模型固定。
- 消息追加路径：`crates/core/src/session.rs:51 push`（追加）、`:64 messages_arc`、`:72 messages_mut`。turn 内落账点 `turn.rs:97/:310/:410/:478` 均为 `session.push`。
- **唯一原地改写点**：`turn.rs:527` `post_process_tool_results_with_artifacts(self.session.messages_mut(), …)`——工具结果截断会就地替换刚落账的消息内容。它只动本轮新落、尚未用于下一次请求的消息（即从未被上游缓存命中的尾部窗口），但代码层没有把这个例外写成受约束的契约。
- thinking/reasoning 存储：`crates/core/src/message.rs:96-113` `Message` 无 thinking 字段；`ReasoningDelta` 只经 `dispatch.rs:509-515` emit 到 UI，`complete()` 路径直接丢弃（`provider.rs:272-275`）。**当前历史天然不含 reasoning 内容**，但这是"恰好没有"，不是"serialize 层的保证"。
- 工具集中途增长：MCP 按需披露（`crates/core/src/mcp_disclosure.rs:1-19`：启动不进 Registry，经 `mcp_tools enable` 注入，`:406`），`tools_snapshot` = registry schemas + `disclosure.enabled_schemas()` 追加合并（`crates/core/src/agent/types.rs:573-584`）——正是 Kimi #10720 的"中途加工具"场景，现状顺序稳定、只增不减。
- 已有保活：`crates/core/src/agent/cache_warming.rs:30-33`（240s 间隔 / 8 轮 / ≥4096 token）、`:57-63` `build_warming_request` 同前缀且 `reasoning_effort: None`；thinking 用户整体跳过预热（`:14-15` 注释，"thinking 参数影响缓存键……待后续切片解决"）；挂接点 `crates/core/src/agent/mod.rs:365-395`，代数守卫 `mod.rs:343-344`。

### 设计

1. **append-only 组装合同**：session 消息序列除两个合法例外只追加——(a) `turn.rs:527` 截断仅允许改写"本轮新落账、尚未发出下一次请求"的尾部窗口；(b) compaction 折叠是唯一合法的历史重写点，digest 边界落定后不再变更。把这两条例外写成单元测试断言（见测试），而不是口头约定。
2. **变更项排尾部**：`tools_snapshot` 维持"registry 注册顺序 + MCP 启用顺序"的追加语义，禁止任何排序/去重重排；MCP enable 只追加（现状如此，用测试锁死）。`model`/`reasoning_effort`/`max_tokens` 是顶层参数，不进 messages 前缀；Anthropic 侧 `thinking.budget_tokens`（`provider-claude/src/lib.rs:143-153`）也不在 `cache_control` 前缀内——因此 `/effort`、`/model` 切换不需要也不允许重排消息序列（对标 Pi #10853"thinking level 变更不失效"的等价做法）。
3. **serialize 省略 thinking blocks**：在 provider 层立合同——未来任何 thinking/reasoning 内容进入 `Message` 时，`provider-openai serialize_message`（`lib.rs:166`）与 Claude `Turn::to_json` 必须跳过该字段。本轮先落合同测试：纯 `ReasoningDelta` 流产出的历史，`build_body` 输出不含任何 reasoning 字段（现状成立，测试防回归）。
4. **多 Provider 路由**：per-provider 前缀缓存互不影响；append-only 保证切回原 provider 时其旧前缀仍在 TTL 内可复用。维持"路由只在 step==1、turn 内模型固定"（`turn.rs:156`），避免 turn 内换模型造成同 provider 缓存反复 miss。
5. **warming 联动（可选切片）**：thinking 用户跳过预热的限制可评估放宽——Anthropic 的 thinking 参数不在 cache 前缀内，预热请求可带 thinking 预算；OpenAI 兼容端点逐个验证后再放。默认不动，列为 7.3 的后续项。

### 测试

- `provider-openai`：`build_body` 前缀稳定性测试——同一 session 两次组装，messages 段逐字节相等；`reasoning_effort` 变更只差顶层字段。
- `provider-openai`：MCP enable 前后 `tools` 数组只增不重排（新 schema 追加在尾部）。
- `core`：`tools_snapshot` 顺序稳定性（两次 enable 顺序保持）；截断契约测试——`post_process_tool_results_with_artifacts` 执行后，除本轮窗口外的前缀消息逐字节不变。
- `core`：合同测试——`ReasoningDelta` 流的历史序列化 + `build_body` 输出不含 reasoning 字段；Claude 侧同断言。
- 集成（可后置）：FallbackProvider/能力路由两轮请求 body diff，前缀不变。
- 既有回归：`provider-claude/src/lib.rs:494-686` 的 build_body 系列与 `cache_warming.rs` 测试必须保持绿。

### 工时

12–16h：合同测试 4h；tools_snapshot/截断契约 3h；serialize thinking 合同与实现位 3h；路由/warming 联动验证 2–4h；文档与评审 2h。

### 风险

- OpenAI 兼容端点对 tools 数组顺序与内容敏感，重排即全量 miss；合并时必须禁止"顺手排序"。
- 截断契约与 orphaned tool result 防御路径（`turn.rs:501-506` 的 fallback）有交互，测试需覆盖空配对场景。
- 未来给 `Message` 加 thinking 存储时若漏改某个 provider 的 serialize，合同测试是唯一防线——两个 provider 都要有断言。
- 预热放宽 thinking 限制涉及成本模型（1.25× 写入溢价），需实测后再定，不在本轮强制。

---

## 7.4 只读工具并行执行

**对标**：Codex 0.163 只读工具并行执行（skill/记忆/历史查找并行，#52245）（`reports/oss-bench-2026-10/codex-opencode.md:32`、`:41`）。

### 现状盘点

- `crates/core/src/agent/dispatch.rs:55` `handle_tool_calls`；`:65-83` 并行分批：**只收集连续且显式 opt-in（`parallel_safe`）的调用，≥2 才成批**；`:138` `dispatch_parallel_batch` 三阶段（pre_admit → join_all 并发 → 按原顺序 finalize）；`:262-280` `tool_is_parallel_safe`（registry 优先，MCP 披露回落，MCP 默认保守串行）；`:284-292` `tool_is_side_effecting`（`read_only()==false`，驱动 6.5 fail-fast 跳过）。
- `crates/core/src/tool.rs:24` `read_only` 默认 `false`；`:28-33` `parallel_safe` 默认 `false`（`:33`），注释明确"interactive（`ask_user`）、stateful（`browser_tool`、`use_skill`）、spawn-style（`subagent`）可 read_only 但必须串行"。
- 已 opt-in `parallel_safe` 的工具（grep 实测，本轮读到的行号）：
  - tool-builtin：`read_file.rs:76`、`read_image.rs:47`、`ls.rs:66`、`glob_tool.rs:70`、`grep_tool.rs:109`、`memory_tools.rs:90`（recall）、`check_quota.rs:68`、`code_review.rs:123`、`dtcloud_modules.rs:80`；
  - tool-codegraph：`ast_search.rs:69`、`blast_radius.rs:39`、`file_deps.rs:78`、`find_references.rs:51`、`list_symbols.rs:206`、`read_symbol.rs:179`、`repo_map.rs:544`、`trace_callees.rs:53`、`trace_callers.rs:55`、`trace_chain.rs:48`、`web_fetch.rs:45`、`web_search.rs:44`；
  - `mcp_disclosure.rs:491`（`mcp_tools` 元工具自身）。
- 未 opt-in 的候选盘点（`crates/tool-builtin/src/lib.rs:127-157` 共 28 个内置工具）：
  - `use_skill`（`use_skill.rs:35` `read_only()=true`，无 `parallel_safe` 覆盖）：`execute` 仅 `SkillRegistry::load_all()`（扫描 skills 目录）+ 模板渲染，返回文本 tool result，不改会话/文件状态。**注意**：`tool.rs:36-38` 注释把它归为 "stateful"——该注释反映的是旧分类，与当前实现不符（本轮读到的 execute 路径无副作用），本项设计需同步修订该注释（`tool.rs:29-32`）。
  - `ask_user`（交互，必须串行）、`subagent`（spawn 型）、`browser_tool`（有状态会话）、`todowrite`/`remember`/`forget`（写状态）、`open_file`（打开 GUI 窗口，用户可感知动作）——均不候选。
  - MCP 工具：`crates/core/src/mcp_disclosure.rs` 无 annotations 透传（本轮 grep `annotations|readOnly` 无命中），远端工具一律保守串行（`dispatch.rs:271` 注释）。
- 测试基建：`crates/core/src/agent/dispatch_parallel_tests.rs` 已有探针模式（并发确证不依赖计时）：`consecutive_parallel_tools_execute_concurrently`、`non_parallel_tool_breaks_the_batch`、`read_only_without_opt_in_stays_serialized`（`:258-276`，注释点名 ask_user/use_skill 形态）、`approval_prompts_serialize_under_parallel_batch`（`:352-385`）。

### 设计

1. **本轮改 parallel_safe 的清单**（每项只读论证）：
   - `use_skill` → `parallel_safe()=true`。论证：execute 是纯读（扫 skills 目录 + 渲染模板），输出注入下一轮 prompt 的素材，与其他只读工具同批无顺序依赖（finalize 按原序落账，`dispatch.rs:138` 语义保证）。条件：同步修订 `tool.rs:29-32` 注释；若未来 skill 执行引入 hooks/脚本等副作用，必须撤回 opt-in。
   - `mcp_tools` 已是 true，无需改动。
2. **二期候选（本轮不做，只立项）**：MCP 工具按上游 `annotations.readOnlyHint` 显式 opt-in——`McpToolEntry` 需先新增 annotations 透传（现状无此字段，见盘点），仅注解显式存在才并行，默认仍保守。远端注解不可证真，作为可配置项（默认关）。
3. **收益定位**：use_skill 展开通常轻（毫秒级），单点收益有限；真实收益是 use_skill 与 `recall`/`check_quota`/codegraph 查询同批（对标 Codex 的 skill/memory/历史查找并行组合），断批语义保持不变。
4. 不动 `dispatch.rs` 的三阶段结构——7.4 只扩分类面，不改执行框架。

### 测试

- 复用 `dispatch_parallel_tests.rs` 探针：`use_skill` 与 `read_file` 同批并发确证（`max_started==2`）；批次原序 finalize 保持。
- `read_only_without_opt_in_stays_serialized`（`:258`）回归：ask_user 等仍串行。
- `use_skill` 单测：execute 无文件写入/会话变更（临时 HOME 下跑，`lib.rs:56-62` 的 `TEST_HOME_LOCK` 约束沿用）。
- 二期落地时：`mcp_disclosure` 注解透传单测（扩展 `:830` 的 metadata 测试）+ 注解缺省仍串行的负例。

### 工时

6–8h：use_skill opt-in + 注释修订 2h；并行/回归测试 3h；文档与收尾 1–2h。二期 MCP annotations 透传另计 +4h（含注解负例与开关配置）。

### 风险

- `tool.rs` 注释把 use_skill 标为 stateful——若该分类有本轮未读到的历史依据（如 skill 曾支持执行脚本），opt-in 会放大风险；动手前需 `git log` 该注释的来历确认。
- skills 目录未来引入 hooks/生命周期脚本会让 use_skill 变成有副作用工具，届时必须撤回标记。
- MCP 注解是上游自报，错误注解=远端副作用并发，故二期且默认关。
- 并行批次内的交互审批已有 `approval_lock` 串行化（测试 `:352-385`），新增 opt-in 工具必须走同一 gate 路径，不得绕过。

---

## 7.5 compaction 用量校准

**对标**：Cline v4.1.19 compaction 触发修复——原字符估算（~3 字符/token）对高密度内容漏触发导致上下文打满，改为同时采用 provider 自报 token 数、并按估算偏差缩放保留历史（`reports/oss-bench-2026-10/popular-ide-agents.md:70`）；sdk v0.0.84 触发改用 provider 上报的 input tokens（`max(estimate, actual)`）（同文件 `:69`）。

### 现状盘点

- 触发侧：`crates/core/src/agent/dispatch.rs:527-532` `Chunk::Usage` → `last_prompt_tokens = prompt_tokens`（每轮 LLM 调用覆盖，不累加；`total_prompt_tokens` 累加用于统计，`:528`）；`:561-597` `maybe_compact` 用 `should_compact(self.last_prompt_tokens)` 判断（`:575`），注释明确不用终生累计值；触发后 `compact_with_session_id(..., Some(self.last_prompt_tokens), ...)`（`:586-588`），随后清零 `last_prompt_tokens`（`:595`）。
- `crates/core/src/compaction.rs:20-42` `CompactionConfig`（`compact_ratio` 0.8、`max_summary_tokens` 500、`keep_recent` 6）；`:56-58` `threshold = context_window × compact_ratio`；`:62-63` `should_compact(prompt_tokens)`。
- **字符估算位置**：`compaction.rs:424` 摘要输入每条消息 `content.chars().take(500)`；`:446-450` 摘要输出预算 = `max_summary_tokens × 4` 字符（4 字符 ≈ 1 token）。折叠分区逻辑在 `:204-215`（system/user/digest 保留 + 最近 `keep_recent` 条保留）。
- `tokens_before` 去向：仅写入 compaction journal（`:364-370`，失败 non-fatal warn），**不参与保留量或摘要预算计算**；手动 `/compact` 路径同源（`crates/core/src/agent/mod.rs:922`、`:959`）。
- **缺口（本轮实测）**：上游不回 `Usage` chunk 的端点（部分 OpenAI 兼容流式端点）`last_prompt_tokens` 恒为 0 → `should_compact(0)` 恒 false → **自动 compaction 永不触发，无字符估算兜底**（`dispatch.rs:474-558` `drain_stream` 无估算路径）。
- warming 侧依赖同一字段：`mod.rs:373` `last_prompt_tokens >= MIN_WARMABLE_PROMPT_TOKENS`——Usage 缺失时预热同样永不启动。

### 设计

1. **触发侧兜底**：`last_prompt_tokens == 0` 时降级为字符估算触发——按 session 未折叠消息的 `chars()/4` 估算当前上下文，取 `max(estimate, last_prompt_tokens)` 对齐 Cline `max(estimate, actual)` 口径（`popular-ide-agents.md:69`）。估算只在"本轮无 Usage"时启用，有真实值时以真实值为准。
2. **偏差校准**：维护滚动比率 `ratio = actual / estimate`（`last_prompt_tokens` vs 同轮字符估算，多窗口 EMA 平滑防抖动），随 Usage chunk 更新。折叠时用该比率把"字符口径"换算成"有效 token 口径"：摘要输出预算 = `max_summary_tokens × 4 × ratio`（`compaction.rs:448` 处接入），比率 < 1（内容比估算更稠密，对标 Cline 的高密度内容漏触发场景）时预算按偏差缩水，避免摘要挤占保留窗口。
3. **保留量校准**：`keep_recent`（条数）之上增加"保留 token 预算"上界，由 `threshold − last_prompt_tokens` 反推（真实 usage 缺失时用估算值）；两者取更紧者。`keep_recent: 6` 的语义保持为下限，不回归既有摘要质量。
4. **可观测**：journal 扩展记录 `tokens_before`（已有，`compaction.rs:364-370`）+ `estimate` + `ratio`，失败仍 non-fatal；日志脱敏沿用现有规范。

### 测试

- 无 Usage 流（mock provider 不发 `Chunk::Usage`）→ 字符估算兜底触发 compaction；有 Usage 时不启用估算。
- 高密度内容回归：单条大体积压缩 JS/反汇编消息场景，估算+比率缩放后不再漏触发（对标 Cline v4.1.19 修复场景）。
- 比率校准单测：构造 `estimate = 2 × actual`，断言摘要预算缩半、保留窗口不超预算。
- 既有回归：`compaction.rs:526-620` 的 keep_recent/fold 系列测试必须保持绿；`maybe_compact` 清零语义（`dispatch.rs:592-595`）不回归。
- schema/迁移：journal 新增字段向后兼容（旧记录缺字段按缺省读），补一条旧 journal 读取测试。

### 工时

10–14h：估算兜底 + max(estimate, actual) 3h；ratio 维护与摘要预算接入 3h；保留量预算上界 3h；测试（含旧 journal 兼容）3–4h；观测字段与文档 1h。

### 风险

- 端点间 usage 口径差异（prompt_tokens 是否含 cache 读、是否含工具定义）会让 ratio 有系统性偏移——EMA 平滑 + 只在方向性偏差超过阈值时收紧预算。
- 保留量从"固定条数"变"条数+预算双界"会改变摘要输入构成，摘要质量需人工抽查长会话样本。
- 估算兜底对超大单消息（附件/粘贴长文）可能高估触发过早——估算侧排除附件路径（附件本就不进 OpenAI content 文本，见 `provider-openai/src/lib.rs:182-203`）。

---

## 统一实施顺序建议

**7.5 → 7.4 → 7.3**，理由与依赖关系：

1. **7.5 先行**：改动面最独立（compaction + dispatch 的 usage 路径），不触碰任何协议面与工具分类；且它修复的"Usage 缺失永不触发"是正确性问题（上下文打满），优先级最高。同时它建立 `ratio` 观测，为 7.3 的缓存收益评估提供数据（compaction 后缓存全量重建的频率）。
2. **7.4 其次**：只扩 `parallel_safe` 分类面 + 测试，`dispatch.rs` 三阶段框架不动；测试基建（`dispatch_parallel_tests.rs`）现成。与 7.5 无耦合。
3. **7.3 最后**：跨两个 provider + core 组装链 + warming，交互面最大；且 7.3 的 append-only 合同测试先落（防回归的护栏先行），实现项随后。7.4 的并行化不影响 7.3 的前提（并行批次仍按原序 finalize 落账，消息序列 append-only 不变），但 7.3 落地后应复跑 7.4 的并行回归确认组合行为。
4. **门禁**：三项均非发布/依赖/跨端协议改动，常规 `npm run quality:quick`；7.3 动 provider 请求组装与 `Cargo.lock` 无关，但建议 7.3 合并前额外跑一次 `cargo clippy --workspace --all-targets --all-features -- -D warnings` 与 `cargo test --workspace`（Rust 侧全量）；7.5 涉及 journal 字段，随批跑一次完整门禁 `npm run quality:full` 稳妥。
5. 二期项单列不进本批：MCP `readOnlyHint` 透传（7.4）、warming 放宽 thinking 限制（7.3）。
