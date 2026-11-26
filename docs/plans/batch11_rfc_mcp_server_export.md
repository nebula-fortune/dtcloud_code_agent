# Batch 11 RFC：MCP server 出口（dtcode 作为 MCP server）

> 状态：**提案（待拍板）**。目标：新增 `dtcode mcp serve`——把本仓的工具面以 MCP
> stdio server 形式暴露给上游 MCP 宿主（Claude Desktop / Cursor / 其他 MCP 客户端）。
>
> 对标证据：`_tmp-omp-notes/cli-mcp-ecosystem.md` §1（omp-toolkit-mcp：rmcp 宏驱动
> tool_router、12KB 内联预算、大产物走文件、路径安全、server instructions）；
> `reports/oss-bench-2026-10/` 的 MCP 生态笔记（batch7 已收编客户端侧）。

## 1. 背景与目的

本仓已有完整的 MCP **客户端**能力（`crates/plugin`：stdio/HTTP 传输 + OAuth 发现链
`core::mcp_oauth`，`[[mcp_servers]]` 配置接入外部 server）。**反向能力缺失**：本仓
自身不能作为 MCP server 被其他宿主调用。

价值：
1. **工具面复用**：registry 现有 49 个工具（`tool-builtin` 34 + `tool-codegraph` 15，
   实施时以 registry 实际注册数为准），其中只读工具约 20+（`Tool::read_only()`）。
   宿主（Claude Desktop/Cursor）可通过 MCP 直接获得 dtcloud 的代码检索、AST 查询、
   repo_map 等能力——与本仓 chat 内的工具面一致。
2. **只读优先的安全面**：缺省只暴露只读工具，写工具 opt-in——与 batch7 automation 的
   无人值守 posture（`mode_preset` 缺省 `plan`、ask 类自动拒绝）同源。
3. **对齐生态**：omp/OpenCode 均提供 `mcp serve`；本仓作为「代码智能体」缺少这个出口
   是能力面缺口。

## 2. 现状盘点（代码锚点）

| 组件 | 位置 | 与本 RFC 的关系 |
| --- | --- | --- |
| MCP 客户端 | `crates/plugin/src/{client.rs,transport/{stdio,http,mod}.rs,tool_adapter.rs}` | 协议信封 `make_request`/`make_notification`（JSON-RPC 2.0）可参考；**server 端需新写分派**（客户端路径不复用） |
| 工具注册面 | `tool-builtin::all_builtins_scoped`（`base_tool_active` 按工作区裁剪）+ `tool-codegraph::all_codegraph_tools` | `tools/list` 的唯一来源；schema 直接取 `Tool::schema()` |
| 工具契约 | `core::tool::Tool`：`name/description/schema/read_only/parallel_safe/execute` | `tools/call` 直接调 `execute`；`read_only()` 决定暴露面 |
| 权限 gate | `crates/permission`（plan/build + ask/allow/deny） | 写工具调用的门控（S2） |
| 无人值守范式 | `automation_api.rs`：`mode_preset` 缺省 `plan`，ask 类自动拒绝并记入执行历史 | MCP serve 的缺省 posture 照抄 |
| HTTP Router | `cli::commands::serve::build_app` | 首期不复用（stdio 独立进程）；HTTP 传输留待后续 |

## 3. 设计决策（含推荐）

- **D0 实现路径：手写 JSON-RPC stdio 分派（推荐）vs `rmcp` crate**。
  推荐手写：协议面仅 5 个方法（`initialize` / `notifications/initialized` /
  `tools/list` / `tools/call` / `ping`），逐行 JSON-RPC 分派约 200 行，**零新依赖**；
  omp 用 `rmcp` 是因为其工具全是子进程编排、宏能省路由样板。本仓工具是 Rust 原生
  `Tool` 对象，schema 直接搬，宏收益低而 rmcp 的依赖面（macros/schemars 等）与
  MSRV（workspace 1.89，grep-* 1.96 的教训）风险不成比例。若评审倾向 rmcp，
  按 §2 依赖实测（编译时间/体积/MSRV）再定。
- **D1 传输：stdio 首期（推荐）**。`dtcode mcp serve` 读 stdin 逐行 JSON-RPC、写
  stdout 响应；被宿主拉起（Claude Desktop `command` 配置）。HTTP/Streamable 传输
  后续可挂 `serve::build_app` 的 Router（与 daemon TCP 面同构），不在首期。
- **D2 暴露面：只读优先（推荐）**。`tools/list` 默认只含 `read_only() == true` 的
  工具；写工具需 `[mcp_server].allow_write = true` 显式开启（缺省 false）。
  `resources`/`prompts` 首期不实现（宿主侧工具能力已足够，避免协议面膨胀）。
- **D3 权限 posture：缺省 plan（推荐）**。`tools/call` 走既有 permission gate；
  缺省 `plan` 模式下写工具调用直接返回 permission denied（`isError: true` +
  明确文案），不阻塞等待（stdio 无交互确认通道）。`[mcp_server].mode = "yolo"`
  显式开启才放行写工具（与 automation 的 `mode_preset` 同构）。
- **D4 协议版本**：`2025-06-18`（实施时以 MCP 规范原文核对 `initialize` 的
  `protocolVersion` 协商与 `tools/call` 的 content 数组格式）；`capabilities.tools`
  声明 `listChanged: false`（工具集在进程生命周期内静态）；`initialize` 响应带
  `instructions`——写入工作流约束（照 omp 的做法：先读后写、写前预览、路径需在
  项目根内）。
- **D5 与 daemon 的关系：完全独立（推荐）**。`mcp serve` 是宿主拉起的短生命周期
  进程（stdin/stdout 即协议通道），不依赖 daemon、不隐式拉起（D6-1 红线同款）、
  不占用 IPC socket。需要 daemon 能力的工具（如 automation 管理）不在暴露面内。

### 3.1 出入参工程细节（照 omp 笔记 §1.3 的范式）

- **内联预算**：`tools/call` 结果超 12KB 时落盘临时文件（`.json`/`.txt`），响应只回
  路径 + 前 N 行预览（`[Preview clipped]` 标注）——避免挤爆宿主上下文。
- **路径安全**：工具执行的工作根 canonicalize；`repo_map`/`ast_find` 等带 path 参数
  的工具按既有 sandbox/permission gate 的路径校验走（不新增旁路）。
- **硬超时**：单次 `tools/call` 50s 上限（超时回 `isError` + 明确文案）。
- **工具名**：MCP 名称 = `Tool::name()`（与 chat 内一致，不另建映射表）。

## 4. 切片方案（拍板后开工；每片独立 commit）

- **S1 协议骨架 + tools/list**：新 `crates/cli/src/commands/mcp_serve.rs`（或独立小
  crate，按 D0 定）：stdin 逐行 JSON-RPC 分派、`initialize` 协商（含 instructions）、
  `notifications/initialized`、`ping`、`tools/list`（只读过滤 + schema 直搬）+ 未知
  方法 `-32601`、错误 `-32602/-32603`。单测：initialize 协商/未知方法/只读过滤/
  schema 形状。门禁：`quality:quick`。
- **S2 tools/call + 权限**：执行走 `Tool::execute` + gate（plan 缺省 deny 写、
  `[mcp_server]` 配置段解析）、12KB 内联预算、硬超时。单测：只读工具成功路径
  （如 `read_file`）、写工具被 plan 拒绝、超时/错误码映射。门禁：`quality:quick`。
- **S3 文档 + 冒烟**：README（宿主配置示例：Claude Desktop `mcpServers` 段）、
  `dtcode mcp serve` 帮助文本、手动冒烟脚本（`echo initialize | dtcode mcp serve`）。
  门禁：`quality:quick`。

顺序 S1 → S2 → S3；S1 单独 PR（协议骨架，评审面清晰），S2/S3 可合并。

## 5. 非目标

- `resources` / `prompts` 能力（首期只做 tools）。
- HTTP/Streamable 传输（后续可挂 serve Router，另行评估鉴权——参照 daemon TCP 面
  的 `require_session` 与 batch10 的 stop 鉴权教训）。
- 多客户端并发会话（stdio 天然单会话；并发由宿主各自起进程）。
- MCP 反向代理/桥接（本仓同时是 client 与 server 但互不转接）。
- 需要 daemon 运行态的工具（automation 管理、bg 队列）不暴露。

## 6. 拍板点

| # | 决策 | 推荐 |
| --- | --- | --- |
| D0 | 手写 JSON-RPC vs rmcp | **手写**（零依赖、schema 直搬） |
| D1 | 首期传输 | **stdio**（HTTP 后续） |
| D2 | 暴露面 | **只读默认**，写工具 `allow_write` opt-in |
| D3 | 权限 posture | **plan 缺省**（ask 自动拒绝，与 automation 同构） |
| D4 | resources | 后续（非目标） |

## 7. 待证项（实施时核对）

- MCP 规范 `2025-06-18` 的 `initialize` 协商细节与 `tools/call` content 数组格式
  （以规范原文为准；必要时降级到 `2025-03-26`——宿主兼容面更广）。
- 宿主兼容性冒烟：Claude Desktop / Cursor 的 stdio server 拉起方式差异
  （env、cwd、日志走 stderr 的约定）。
- `dtcode` 二进制的启动时间（宿主拉起是冷启动；`mcp serve` 需做最小装配——不
  装配 MCP 客户端连接、不做 gateway probe，避免拖慢宿主启动）。

## 8. 实施记录

### S1 协议骨架 + tools/list（2026-11-26）

- 新增 `crates/cli/src/commands/mcp_serve.rs`：stdin 逐行 JSON-RPC 2.0 分派
  （`initialize` / `notifications/initialized` / `ping` / `tools/list`；
  未知方法 `-32601`、解析错误 `-32700`、通知一律无响应）。`tools/list` 从
  registry 过滤 `read_only()` 直搬 schema；`initialize` 响应带
  `capabilities.tools.listChanged=false` + `serverInfo` + `instructions`
  （工作流约束：只读、path 限项目根、大结果落盘读文件）。
- 挂载：`dtcode mcp serve`（`McpAction::Serve`，与 `mcp login/status/logout`
  同组）。
- 最小装配：`all_builtins_scoped(None, false, None, false)` +
  `all_codegraph_tools()`——不连 MCP 客户端、不建 provider。**实测只读工具
  28 个**。
- 版本协商：支持 `2025-06-18` / `2025-03-26` / `2024-11-05`，未知回落
  `2024-11-05`（§7 待证项，宿主实测后再收紧）。
- 依赖：root tokio 加 `io-std` feature（异步 stdin/stdout）；无 lock 变更。
- 单测 6 个（版本回显/回落、只读过滤、`-32601`、通知无响应、ping）；冒烟
  实测：`initialize`/`notifications`/`ping`/`tools/list`/未知方法 五种
  输入响应全部正确，日志走 stderr。
- 遗留（S2）：`tools/call`、写工具 `allow_write` opt-in 配置、12KB 内联预算、
  50s 硬超时、plan 缺省权限 posture。

### S2 tools/call + 权限 + 预算（2026-11-26）

- `tools/call`：`registry.get(name)` → 未知工具 `-32602`；写工具（`read_only()==false`）在
  `server_allow_write=false` 时直接 `isError`（文案指明开启方式），**不暴露也不执行**；
  执行走 `Tool::execute` + 50s 硬超时（`tokio::time::timeout`），失败/超时按 MCP 语义回
  `result.isError=true`（非 JSON-RPC error）。
- **12KB 内联预算**：结果超 `INLINE_BYTES` 落盘到临时目录（`dtcode-mcp/<tool>-<ts>.txt`，
  `spawn_blocking` 写盘），响应回 `Full output: <path>` + 60 行预览；
  落盘失败退化为截断内联，绝不丢结果。
- **配置字段名调整**：RFC 原文写 `[mcp_server].allow_write`，实施改为
  `[mcp].server_allow_write`——避免新造顶层段，与 `on_demand` 等同段管理；
  缺省 `false`（`serde(default)` 向后兼容，旧配置零影响）。
- 单测 13 个（新增：写工具默认拒/opt-in 放行、`tools/list` 写工具可见性随开关、
  大输出落盘内容完整、超时错误文案、未知工具 `-32602`）。
- 冒烟实测：`read_file` 成功（含 content-tag 标注）、`write_file` 被拒、29KB
  输出落盘回路径 + 预览。
- 遗留（S3）：README（宿主配置示例）、`dtcode mcp serve --help` 文案、冒烟脚本。

### S3 文档 + 冒烟（2026-11-26）

- README 新增 `### MCP Server (outbound)` 章节：宿主配置示例（Claude Desktop
  `mcpServers` 段）、只读缺省 posture 与 `[mcp].server_allow_write` opt-in、
  50s 超时/12KB 落盘/stderr 日志行为。
- `dtcode mcp` 命令组说明更新（原只提 OAuth，现含 outbound serve）。
- 新增 `scripts/mcp-serve-smoke.mjs`：spawn 真二进制按 MCP stdio 协议逐条断言
  （initialize 协商 / 通知无响应 / tools/list 28 工具 / read_file 成功 /
  write_file 缺省拒 / 未知方法 -32601），退出码 0/1；本机实跑 ALL PASS。
- 至此 batch11 S1–S3 全部落地。
