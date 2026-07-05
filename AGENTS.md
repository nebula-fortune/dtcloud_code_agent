# AGENTS.md — DeepSeek-Rust / dtcloud-code

> **本项目的工作记忆。** 每次新窗口启动时自动注入 system prompt,无需重复说明。
> 维护原则:每次完成一个里程碑后更新「最近进度」和「下一步」;发现 ROADMAP 记账过时立即修正。

---

## 项目身份

- **名**:DeepSeek-Rust(仓库名)/ dtcloud-code(产品名,二进制叫 `dtcode`)
- **形**:Rust Cargo workspace,11 crate,~28000 行 + 653 测试
- **魂**:对标七家 AI Coding Agent 的终端 agent。模型血统 DeepSeek/GLM(Claude/OpenAI/Ollama 兼容)
- **Roadmap 主文件**:`ROADMAP.md`(七家对照 + Phase 1-6c,**记账可能过时,见下「文档债」**)

## 构建命令

```
cargo build --workspace        # 全量编译
cargo test --workspace         # 全量测试(当前 653)
cargo clippy --workspace --all-targets   # 必须 0 warning 才算完成
cargo fmt                      # 提交前必跑
```

## 代码风格

- Rust 2021 edition,库用 `thiserror`,应用用 `anyhow`
- `map_err` + `?` 优于 `.unwrap()`/`.expect()`(测试除外)
- 公开项必须有 `///` 文档注释
- 用户输入触发的错误**绝不 panic**(用 `eprintln!` + return);`unreachable!()`/`todo!()` 视为代码债

## 受保护文件

未经用户明确同意不要改:`Cargo.lock`、`Cargo.toml`(workspace 根)

---

## 参考仓库(对标源,必读)

**位置**:`/persistent/home/nebula/code-references/`(与项目平级,**不**在本仓内)
**同步**:`cd ~/code-references && ./update.sh` —— 一键 pull 全部 7 仓到最新
**清单**:`~/code-references/SOURCES.md`(8 个对标项目地址 + 关键设计点速查)

| 目录 | 项目 | 用途 |
|---|---|---|
| `atomcode/` | AtomCode(Rust) | **主参考**,架构原型 |
| `opencode/` | OpenCode(`dev` 分支) | Plan/Build、bash arity、多层 AGENTS.md |
| `mimo-code/` | MiMo-Code | Token Efficient Mode、Goal judge |
| `qwen-code/` | Qwen-Code | worktree 隔离、ACP |
| `aider/` | Aider | git-centric、Repo Map |
| `codex-d1box/` | Codex v3 | 沙箱三档、Guardian LLM |
| `plandex/` | Plandex | Plan 版本树(重型备选) |

**每次开新窗口做对标工作前**:先跑 `update.sh` 拉最新,再读对应仓源码交叉验证。

---

## 最近进度(2026-07-05)

### 阶段 4:嵌套子代理 + depth 配置 ✅ 刚完成

- **core `agent/types.rs`**:`AgentConfig` 加 `max_subagent_depth: u32`(默认 1,0=禁用,1=单层历史行为,N≥2=嵌套 N 层);`Agent` 加运行时 `subagent_depth` 字段(顶层=0,子代理=parent+1)
- **core `agent/mod.rs`** `execute_subagent`:① 调用前做深度检查(`child_depth > max` 或 `max==0` 即拒);② **关键修复**:把 `with_subagent_capability` 传给子代理(此前遗漏,导致子代理无法再 spawn —— 即"仅单层"的根因);③ 子代理继承 `max_subagent_depth` 预算;④ 返回标识加 `depth=N` 便于调试
- **config `types.rs`**:`AgentConfig` 加 `[agent] max_subagent_depth` 字段(serde default=1)
- **CLI 4 处构造点** 接通 `config.agent.max_subagent_depth`:`commands/mod.rs`(主 agent + planner + executor)、`chat/mod.rs` ×2、`serve.rs`
- **测试**:core 新增 5 个 `agent::tests`(禁用/单层允许/单层拒嵌套/双层允许嵌套/缺 task 拒绝),workspace 全量 657/657 全过;本档 crate clippy 0 warning(预存 tui/app.rs 3 warning 与本次无关)

### 阶段 3:`/effort` reasoning 强度控制 ✅

- **核心层** `core/src/provider.rs`:`Request` 加 `reasoning_effort: Option<ReasoningEffort>` + `ReasoningEffort` 枚举(Low/Medium/High,含 `parse()`/`as_str()`/`anthropic_budget()`)
- **Agent** `agent/mod.rs` + `types.rs`:`reasoning_effort` 字段 + `set_reasoning_effort()`/`reasoning_effort()` + run loop 透传到 Request
- **provider-openai** `build_body`:设了 `reasoning_effort` → body 加 `"reasoning_effort": "low|medium|high"`(DeepSeek-R1/OpenAI o-series/Qwen/GLM 共识字段)
- **provider-claude** `build_body`:设了 → body 加 `"thinking": {"type":"enabled","budget_tokens": N}`,Low=2000/Medium=4000/High=6000(均 < 默认 max_tokens 8192,Anthropic 硬约束)
- **chat REPL** `/effort [level]` slash:参照 `/model` 模式,无参显示当前 + 可选值,`low|medium|high|l|m|h|min|max` 别名,`default`/`reset` 清除
- **测试**:core 4 个 + provider-openai 2 个 + provider-claude 2 个,workspace 全量 653/653 全过,clippy 本档 crate 零 warning

### 阶段 2:Provider 补齐 Claude/Ollama ✅ 刚完成

- **新建** `crates/provider-claude/`(776 行):Anthropic Messages API 真实现
  - `x-api-key` + `anthropic-version` header(非 Bearer)
  - `system` 顶级字段(非消息角色)、`input_schema` tools(非 `function.parameters`)
  - `tool_use`/`tool_result` content blocks、typed SSE 事件(`message_start`/`content_block_delta`/`message_stop`)
  - 21 个测试(16 unit + 5 wiremock 集成)全过
- **修** `provider_presets.rs`:Claude `kind: "openai"` → `"claude"`(此前是假 URL,真发必 422);Ollama 补 dummy key `"ollama"`(空 key 会让 secrets 链报错)
- **4 处注册点** 接通:`commands/mod.rs`、`serve.rs`、`chat/mod.rs` ×2

### 更早的已完成项(防重复劳动)

| ROADMAP 标注 | 真实状态 | 落地位置 |
|---|---|---|
| bash arity 规范化 🔴P0 | ✅ | `permission/src/arity.rs`(13 测试) |
| Token Efficient Mode 🔴P0 | ✅ | `tool-builtin/src/output_clean.rs`(17 测试) |
| 多层 AGENTS.md + CLAUDE.md 🟡P1 | ✅ | `core/src/project_instructions.rs`(322 行,7 测试) |
| 编辑/命令双轴审批 🔴P0 | ✅ | `permission/src/policy.rs` dual-axis |
| 运行时 `/mode` 热切换 🔴P0 | ✅ | `permission/src/modes.rs` |
| Goal Mode + judge 🟡P1 | ✅ | `core/src/goal.rs` + `goal_judge.rs` |
| git-centric 工作流 | ✅ | `core/src/git_workflow.rs`(auto-commit + `/undo`=`git reset`) |
| Repo Map(tree-sitter+PageRank) | ✅ | `tool-codegraph/src/repo_map.rs` |
| Git worktree 隔离 | ✅ | `core/src/worktree.rs`(`--worktree` flag) |

---

## 下一步候选(按 ROI 排序,开新窗口后从这里选)

| # | 项 | 工作量 | 价值 |
|---|---|---|---|
| 🔴 1 | **LSP 集成**(ROADMAP 6.9) | ~12h | `list_symbols`/`find_references` 当前是 regex,大库精度不足 |
| 🟢 2 | ~~per-path 文件 ACL~~(Codex) | — | ✅ **已落地**(此前记账过时):`sandbox.rs` 的 `read_only_paths`+`forbid_read`+`allow_write` 三原语 + 13 测试 + config/CLI 三层全通 |
| 🟡 3 | **SQLite 持久化**(6.11) | ~6h | JSONL → SQLite,memory 已有 FTS5 基础可复用 |
| 🟡 4 | ~~嵌套子代理~~(qwen 新,depth 配置) | — | ✅ 已完成(阶段 4) |
| 🟡 5 | ~~`/effort` reasoning 控制~~ | — | ✅ 已完成(阶段 3) |
| 🟡 6 | **vision_model 自动选择**(mimo 新) | ~2h | 国产 VL 一等公民 |

**小活优先**:剩 #6(~2h)。大活单立项:LSP / SQLite。

> **下次开窗口前先验证**:上轮发现「下一步候选」#2 per-path ACL 标为待办但实际已落地(记账过时)。开新窗口做对标/补全前,先 grep 验证目标项是否已存在,别又当待办重做。

---

## 关键约定(避免重复踩坑)

### 架构

- Provider 是 trait(`core/src/provider.rs`),factory 注册制:`register_factory("kind", ...)`
- **新增 provider crate 后**:① 加进 `Cargo.toml` workspace members + dependencies;② 在 4 处注册点(`commands/mod.rs`、`serve.rs`、`chat/mod.rs` ×2)加 `register()` 调用
- OpenAI 兼容端点(DeepSeek/GLM/Qwen/Ollama/SiliconFlow)复用 `provider-openai`,只需改 preset
- 非 OpenAI 协议(Claude/Anthropic)必须独立 crate

### 工具

- 内置工具 18 个,在 `tool-builtin/src/`,每个一个文件 + 单元测试
- 写工具受双轴审批(edit_mode/command_mode)+ git auto-commit 约束
- `provider_presets.rs` 里 `kind` 字段决定走哪个 provider,**不能瞎填**

### 测试

- `cargo test --workspace` 全跑(当前 653 测试)
- `cargo clippy --workspace --all-targets` 必须 0 warning 才算完成
- 新 provider 用 `wiremock` 跑真实 SSE 路径集成测试(参考 `provider-openai/tests/sse_integration.rs`)

### Provider 协议差异速查(做新 provider 必读)

| 维度 | OpenAI 兼容 | Anthropic |
|---|---|---|
| Auth | `Authorization: Bearer` | `x-api-key` + `anthropic-version` |
| System | 消息角色 | 顶级 `system` 字段 |
| Tools | `function.parameters` | `input_schema` |
| Tool calls | `tool_calls` 数组 | `tool_use` block + `tool_result` 回灌 user turn |
| 必填 | — | `max_tokens` |
| SSE | `choices[].delta` | typed events |

---

## 文档债(开新窗口优先修)

ROADMAP.md 里以下项**标着 🔴/🟡 但实际已 ✅**,下次读 ROADMAP 时先把这些改对,别又当待办重做:
- bash arity、Token Efficient Mode、多层 AGENTS.md、双轴审批、`/mode` 热切换、Goal Mode、**per-path 文件 ACL**(`read_only_paths`/`forbid_read`/`allow_write` 三原语已全落地,见 sandbox.rs 13 测试)、**嵌套子代理**(阶段 4,`max_subagent_depth` 配置)
- 另:`provider-claude` crate、`~/code-references/` 体系**尚未记入 ROADMAP**,需补

---

## 与用户协作偏好

- 用户用中文,回复用中文
- 用户给的"阶段 N"计划**不在任何文档里**,每次必须问清范围或要求用户贴出处
- 用户重视:① 文档与代码同步 ② 参考仓持续对标 ③ 不重复劳动
- 完成里程碑后:**先更新本文件「最近进度」+「下一步」,再回报告**
