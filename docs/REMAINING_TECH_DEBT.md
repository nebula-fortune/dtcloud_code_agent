# 技术债：剩余架构性改进

> 本文件记录经多轮深度代码审查后的架构性改进。**三大架构项（§1 Mutex 解耦、
> §2 session_id 竞态、§3 同步阻塞 sweep）已全部完成**（§1/§3：2026-07-17；§2 残留于 2026-08-01 彻底清零）。
> 下面保留各项的完成记录 + 仍待处理的低优先级后续（多为人工验证项或需外部联调的增强）。
> 详见各节内的 ✅ 标记与「残留/后续」说明。
>
> 剩余大项（跨端能力对齐、e2e 补齐、巨型文件拆分等）已排期至
> [docs/plans/tech_debt_batch2_schedule.md](plans/tech_debt_batch2_schedule.md)
> 并全部完成（PR #40-#47）。下一轮（codegraph tree-sitter 化 / ast_search /
> lsp diagnostic）排期见
> [docs/plans/tool_capability_batch3_schedule.md](plans/tool_capability_batch3_schedule.md)。

## 1. ~~`tokio::Mutex<Agent>` 跨整轮持锁~~ — ✅ 全部解决（`/compact` 解冻 + SessionManager 全运行时接线 P1-P4）

`Agent` 以 `Arc<tokio::sync::Mutex<Agent>>` 共享，在多处锁跨越整个
`agent.run().await`（一次 turn 含多轮 LLM + 工具调用，可达数十秒~分钟），
导致后台 / 并发请求退化为排队串行。

**持锁点**：
- `crates/cli/src/commands/chat/mod.rs`（chat REPL 主循环 `run()`、`/plan`、`/skill`）
- `crates/cli/src/commands/serve.rs`（`/api/chat`、`/api/chat/stream`）
- `crates/cli/src/commands/feishu.rs`
- `crates/core/src/bg_session.rs`（每个 `/bg` 后台任务）
- ~~`crates/cli/src/commands/chat/handlers.rs`（`/compact`）~~ — ✅ 已解冻

**说明**：CLI 单用户 REPL 主循环持锁跨 `run()` 实际无并发损害（一次只跑一个）；
真正的损害在 **serve 多客户端**、**`/bg` 后台任务** 与 ~~**`/compact` 冻结**~~。

### 1-a. ~~`/compact` 解冻~~ — ✅ 已完成

把 `compaction` 拆为三阶段（`compaction.rs`）：`plan_and_archive`（持锁：分区+归档）
→ `summarize_folded`（**不持锁**：LLM 摘要）→ `apply_plan`（持锁：写回 digest）。
CLI `/compact` handler（`handlers.rs`）改为：持锁取 plan + clone provider Arc → drop 锁
做 summarize → 持锁 apply。`Agent` 暴露 `compact_plan`/`compact_apply`，`compact_session`
（TUI 用）与 run() 自动压缩走原子 `compact_with_session_id`（内部复用三阶段）。

**关键正确性**：`apply_plan` 用「捕获-重放」——partition 记 `partition_len`，apply 时把
`session.messages()[partition_len..]`（summarize 窗口期内 `/bg` 等并发写者追加的消息）
原样保留在 digest 之后，**绝不丢消息**。已加单测 `apply_plan_preserves_messages_appended_after_partition`
覆盖。并发行为本身需人工验证。

### 1-b. serve / `/bg` 的 run-lock 解耦 — P1(core 池)已完成；P2-P4(运行时接线)待办

**P1（core 共享池）— ✅ 已完成**（commits `5b1acc7..363f783`）：新增 `core::session_manager`
的 `SessionManager`（`HashMap<SessionId, Arc<Mutex<Agent>>>` + `AgentFactory`），
`get_or_create`/`create_new`/`ids`/`evict`/`delete` + 空闲 LRU 上限。每 session 一把锁 →
跨会话真并发，同会话内仍串行；`run(&mut self)` 未改。纯增量：净 diff 仅 `lib.rs(+1)` +
新 `session_manager.rs`，`session_store`/`agent` 未动。10 个确定性单测覆盖身份/竞态去重/
复活/create_new/驱逐空闲-忙/容量超限/跨会话不争用/同会话串行/turn 跨越 evict。
建+复活走 `spawn_blocking`（不在 async 线程做同步 SQLite）。

**P2（serve 接线）— ✅ 已完成**（commits `fe298d7..a04ae23`）：serve 的 `AppState` 切到
`SessionManager`；`ServeAgentFactory` 按 session_id 建 agent；全局 `webui::CURRENT_TURN` 换成
每 session `TURNS` 注册表（独立 cancel，跨会话并发 turn）；`X-Session-Id` 头协议（缺→400、
建会话失败→500）；`POST /api/session/new`。SPA（`api.ts`/`useSession`/`useChat(sessionId)`/
`ChatPanel` key-remount + 新建会话按钮）+ 内联 HTML 均线程化 session_id（localStorage）。
`webui_cmd.rs`/`tui/app.rs` 一并迁移（TUI `/webui` 的 web 会话改用非交互 gate，已注释说明）。
`cargo check --workspace` + cli 测试 + `npm run build` + vitest（12/12）全绿；多会话并发/cancel
为人工验证项。已知低优先后续：useSession 启动失败无自动重试、`new_session_handler` 失败仍 200。

**P3（feishu 接线）— ✅ 已完成**（commit `0b4eb48`）：feishu webhook 切到 `SessionManager`，
按飞书 `chat_id` 路由（`FeishuEvent.chat_id`，缺失/空回退 `"feishu-default"`）→ 跨群/跨 DM
并发 turn，同会话串行。`FeishuAgentFactory` 复刻 feishu 装配（含 webhooks）。顺手修了
`FeishuEvent::parse` 的 latent bug：真实飞书 payload 的 `content` 是 JSON 编码字符串，
旧 parser 只认 object 形式（取不到文本）。`cargo check --workspace` + cli 测试（81+9+5+7）全绿。
webhook 内联超时/重试为现存问题，留后续（需 tenant_token + messages API）。

**P4（chat REPL 接线）— ✅ 已完成**（commit `09f3f77`）：REPL 切到 `ReplState { manager,
current_sid }`；`ChatAgentFactory`（含 git_workflow）。**核心收益：`/bg`、auto-distill、
`/distill` 全部跑在 fresh session**（`manager.create_new()`）→ 解耦前台（不再冻结 REPL、不再
污染主会话）。`/clear` 建新前台会话；`/resume` 切前台 id（manager 复活历史）。Ctrl-C 用共享
可变 cancel-token 槽，主循环每轮刷新 → 跨 session 切换仍能打断当前 turn。32 处 setter 锁点
机械改 `fg_agent()`。`cargo check --workspace` + cli 测试（81+9+5+7）全绿。`/bg` 不阻塞/不污染、
Ctrl-C 跨切换为人工验证项。

---

**§1-b 全部完成**：P1（core 池）+ P2（serve）+ P3（feishu）+ P4（chat REPL）四个运行时均已从
全局 `Arc<Mutex<Agent>>` 切到 `SessionManager`（每 session 一把锁），`run(&mut self)` 全程未改。
原 §1-b 项（`tokio::Mutex<Agent>` 跨整轮持锁）在所有持锁点已解决。

**低优先后续也已清零（2026-08-01 核实）**：
- ✅ `new_session_handler` 建会话失败返回 500（`serve.rs::new_session_handler`）
- ✅ `useSession` 启动失败 3s 自动重试（`webui/src/hooks/useSession.ts`）
- ✅ REPL `/clear` 保留设置、pool 上限均已处理

~~**唯一残留**：feishu webhook 内联超时/重试~~ — **已解决（2026-08-02）**：message_handler 改 ack-first（立即 200，agent 后台执行，杜绝飞书超时重推导致的重复执行）；回复路径统一走 `post_json_with_retry`（单次 5s 超时 + 3 次尝试 + 300ms×n 退避，3 个 mock-server 集成测试）；无 response_url 时回退 tenant_token + messages API（`reply_via_messages_api`）。真实飞书应用联调仍需应用凭据，属部署验证项。

## 2. ~~`std::env::set_var("DTCLOUD_CODE_SESSION_ID")` 竞态~~ — ✅ 已彻底移除

**已修复**（commit `9e879e0`）：新增 `core::SESSION_ID` task_local，`Agent::run`
在作用域内执行；`todowrite` 与 `skills.resolve` 优先读 task_local、回退 env。
`resolve_async` 在离开作用域前捕获 task_local 再传 `spawn_blocking`（后者不继承）。

**残留已清零（2026-08-01）**：3 处 `/skill` handler（chat REPL / chat handlers / TUI app）
已全部纳入 `SESSION_ID.scope(...)`，`AgentFactory::build_agent` 与
`Agent::set_session_id` 中的 `set_var("DTCLOUD_CODE_SESSION_ID")` 已删除。
进程内不再有任何 session_id 的 env 写入点；`current_session_id()` 的 env 回退
仅作防御保留（无写入者，实际永远落空）。`DTCLOUD_CODE_PROJECT_ROOT` 的
`set_var` 保留（启动时写一次，无并发写者）。

## 3. `std::fs` / 同步阻塞 sweep（大 / 机械）— ✅ 已完成

`async fn execute` 内直接用 `std::fs` / `std::process::Command` 同步 IO 会阻塞
tokio worker。正确范式见 `bash.rs`(spawn_blocking)、`read_file.rs`/`write_file.rs`(tokio::fs)。

**已完成（本轮）**：
- ✅ `apply_patch.rs`：`std::fs::read_to_string` / `exists` → `tokio::fs`；
  `atomic_write_sync` → 异步 `atomic_write`。
- ✅ `read_image.rs`：`metadata` / `read` → `tokio::fs`；尺寸猜测改为「tokio 读
  有界前缀 → 内存解析」（`guess_dimensions_from_bytes`），不再路径读。
- ✅ `todowrite.rs`：`TaskList::load/save` 改异步（`tokio::fs` + 异步 `atomic_write`）。
- ✅ `memory_tools.rs`（remember/recall/forget）：`Memory::load`（rusqlite，`Connection`
  非 Send）整段包 `spawn_blocking`，绝不在 async 上下文持同步 DB 连接。
- ✅ `dtcloud_server.rs`：全部 `std::fs` → `tokio::fs`，`kill` → `tokio::process::Command`，
  `read_running_pid` / `read_db_name` 改异步。
- ✅ `dtcloud_validate.rs`：manifest/pid/conf 的 `exists`/`read_to_string` → `tokio::fs`；
  抽 `is_server_running` 异步 helper（含 `kill -0`）。
- ✅ `dtcloud_scaffold.rs`：`write_file` 改异步 + `create_dir_all`/vue/dart 写入 → `tokio::fs`。
- ✅ `tool-codegraph/repo_map.rs`：全仓 walk + 逐文件 parse + pagerank 整段包
  `spawn_blocking`（大仓可跑数秒）。

**核查后确认本就异步、无需改**（原清单过时）：
- `search_replace.rs`、`ls.rs`：生产路径已是 `tokio::fs`（仅测试用 `std::fs`）。
- `use_skill.rs`：execute 委托 `core::skills` 异步加载；本文件无生产同步 IO。
- codegraph：`trace_chain`/`trace_callers`/`trace_callees`/`find_references`/
  `file_deps`/`blast_radius`/`read_symbol`/`list_symbols` 均已是 `tokio::fs`。
- `lsp_query.rs`：LSP 子进程已用 `tokio::process`（`LspClient`）；`pick_anchor` 是
  作者刻意的单层浅扫（开销可忽略），保留。

**残留（非 execute 路径，低优先级）**：`read_image.rs::save_clipboard_image`
（独立同步 helper，由剪贴板同步调用方使用）仍用 `std::fs`，按需保留。

---

## 5. 2026-08-06 审查轮：desktop 协议对齐 + Tauri 阻塞 IO 复发清扫

新一轮三端深度审查（改动见 CHANGELOG 2026-08-06 条目，commits `932a82e2`..`085f82ca`）。
架构级修复中最值得记录的两条教训：

- **§3 同步阻塞在 desktop/src-tauri 复发**：核心 crates 的 sweep 完成后，desktop
  Tauri 命令（git/fs/search/ssh/global_search，及上游新加的 memory/qa_library）
  又在 `async fn` 里直接用 `std::process`/`std::fs`/rusqlite，已于本轮全部改
  `tokio::process`/`tokio::fs`/`spawn_blocking`。**新增 Tauri 命令时须遵循同一范式**，
  否则 StatusBar 轮询（git_info）这类高频调用叠加即卡 IPC。
- **inotify watcher 生命周期**：`notify` 的 watcher drop 即注销监听——`TaskWatcher`
  曾因 watcher 未保活导致跨进程子代理永远等满超时；且 `spawn_blocking` 死循环
  会挂住 tokio runtime drop（blocking 线程池被等待），监听线程必须可退出。

### 本轮确认但**刻意保留/未修**的低优先级项

- `chat.rs` 每次 `chat_send` 都 `load_or_auto(None)` 重读配置：小文件 sub-ms 解析，
  引入缓存失效逻辑（model-changed 事件）的复杂度不值，保留现状。
- `crates/core/src/sse.rs`：行流每个 poll `provider.clone()`（String 分配）+
  trim 双分配；`provider-openai/claude streaming.rs` 在接收方 drop 后仍把响应读完
  （`let _ = tx.send(...)` 吞关闭错误）。边角热路径，量小。
- `crates/cli/src/commands/serve.rs` WebUI 搜索对每个文件全量 `to_lowercase()`。
- ~~`crates/plugin/src/transport/stdio.rs` MCP 超时/断连用 `try_lock` 清 pending，
  失败则 slot 永久泄漏~~ — ✅ 已修（2026-08-08）：改 `lock().await` + `remove`。
- ~~`crates/tool-builtin/src/auto_fix.rs` 每次调用重新编译静态正则~~ — ✅ 已修
  （2026-08-08）：改 `LazyLock<Option<Regex>>` 懒初始化一次。
- ~~`crates/tool-codegraph/src/web_search.rs` 用 `url.contains("ddg")` 过滤会误杀
  URL 含 "ddg" 子串的合法结果~~ — ✅ 已修（2026-08-08）：解析 URL 只匹配 host，
  附回归测试。
- ~~`packages/shared-ui` 已存在但 webui/desktop 零引用，两端组件各自漂移~~ — ✅ 已修
  （2026-08-11）：Markdown 安全渲染、turn/命令/文件引用、计时器、性能追踪、
  ErrorBoundary 状态机、LoadingSkeleton 语义和 Toast 队列均已共享；两端只保留视觉适配层。
- ~~desktop `CommandPalette` Ctrl+P 空 query 取 BFS 前 100 文件后纯客户端过滤，
  大项目多数文件搜不到~~ — ✅ 已修（2026-08-08）：query 传后端 `search_files`
  服务端过滤（200ms 防抖 + 请求序号防过期响应覆盖）。
- ~~desktop `global_search.rs` 的 `regex_mode` 不是真正正则~~ — ✅ 已修：统一使用
  `regex::RegexBuilder`，覆盖非法表达式、大小写和 CJK 列偏移。

---

## 验证习惯

- `cargo check --workspace --all-targets` + 受影响 crate 的 `cargo test`
- desktop 后端：`cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets`
  （需系统库 `libsoup-3.0-dev` + `libwebkit2gtk-4.1-dev`）
- 测试 flakiness 修复记录（2026-08-01）：`agent::batcher` 的
  `batcher_buffers_until_threshold_or_tick` 原先用固定 200ms sleep 等全局 batcher
  落盘，并行负载下 `biased` select 会让 tick 饥饿导致偶发失败——已改为
  10s Deadline 轮询。修复后全 workspace 6 连跑零失败。
  ~~`$HOME` 读写类测试（`util::dtcloud_data_dir_*`）已用 `#[serial_test::serial]` 隔离。~~
  （2026-08-08 起改为纯函数注入，见 §6。）
- 交叉编译验证：`RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --target x86_64-pc-windows-gnu -p dtcloud-code-cli`
  （产物 `target/x86_64-pc-windows-gnu/release/dtcode.exe`，仅依赖 Windows 系统 DLL）

## 4. cargo-deny advisory ignore 跟踪

`deny.toml` 中 ignore 的 advisory 必须在可移除时移除（等上游修）。当前 active ignore：

| ID | crate | 原因 | 移除条件 |
|----|-------|------|----------|
| `RUSTSEC-2024-0436` | `paste`（via ratatui 0.29） | 无 safe upgrade；ratatui 上游等依赖修 | ratatui 升级或改用替代依赖时移除 |
| `RUSTSEC-2025-0141` | `bincode 1.3.3`（via syntect） | bincode 已永久停维护；syntect 暂未切替代（wincode/postcard/bitcode/rkyv） | syntect 切到非 bincode 编码后移除 |
| `RUSTSEC-2024-0320` | `yaml-rust 0.4.5`（via syntect） | 原维护者不可达；存在 `yaml-rust2` 活跃 fork，syntect 暂未切 | syntect 切到 yaml-rust2 后移除 |

syntect 传递依赖的 2 项攻击面局限在本地 TUI 静态渲染（HTML/代码块语法高亮），无外部输入解析；评估后保留 ignore 比换掉 syntect 的成本低。**评估时机**：季度或 syntect 新版本发布时复查。

---

## 6. 2026-08-08 优化轮剩余项

本轮顺手修复了 core 测试套件的并行 flakiness（batcher 全局 drain 任务随首个
`#[tokio::test]` runtime 死亡、distill/HOME/cwd/PATH 等进程全局状态突变串扰；
改为 cfg(test) 长存 runtime + 纯函数/路径注入 + 共享 `util::cwd_lock()`；
另给 sessions.db 连接加 `PRAGMA busy_timeout = 5000`，修复多进程共享库时
撞锁即报 "database is locked" 的问题）。加压（CPU 满载）10 连跑全绿。
以下为确认存在但**刻意留账**的项（2026-08-08 第二轮已清掉一批，见各条 ✅）：

- ~~`run_tui` 1372 行函数与千行文件重构~~ — ✅ 已拆（2026-08-08）：
  `tui/app/run.rs` 1396 → 34 行纯编排；新增 `runtime.rs`（`TuiRuntime` 状态 struct
  + 主事件循环 + 事件/按键分发）与 `commands.rs`（各 slash 命令 handler），
  对外签名不变、行为逐行保持，`cargo test -p dtcloud-code-cli` 全绿。
- ~~`once_cell` → `std::sync::LazyLock` 统一~~ — ✅ 已清（2026-08-08）：全部
  `Lazy` 用法替换，tool-codegraph/tool-builtin/permission 三个 crate 的 once_cell
  依赖已移除。core 保留 4 处 `OnceCell`（非 Lazy）用法，依赖暂留。
- ~~前端依赖 `xterm` → `@xterm/xterm` 包改名~~ — ✅ 已改（2026-08-08）：
  `@xterm/xterm ^5.5.0` + `@xterm/addon-fit ^0.10.0`，import 与 vite
  manualChunks 同步更新。
- ~~`base64_encode` 在 provider-openai / provider-claude 重复实现~~ — ✅ 已下沉
  （2026-08-08）：`core::util::base64_encode`（附 RFC 4648 向量单测），两个
  provider 复用。
- ~~webui 小改进~~ — ✅ 已清（2026-08-08）：Ctrl+T 绑定切换主题（与命令面板
  标注一致；注意浏览器保留键限制，仅自定义 webview 环境可触发）；SessionList
  用 Page Visibility API，标签页后台时暂停轮询；面板标题九层三元改
  `PANEL_TITLES` 查表。
- ~~desktop 小改进~~ — ✅ 已清（2026-08-08）：Monaco 补全 300ms 防抖 +
  prefix/suffix 范围取值替代全量拷贝；`terminal_resize` 空 IPC 删除（终端
  后端是管道非 PTY，resize 无意义，前端转发一并清）；`DTCLOUD_DEFAULT_MODEL`
  死环境变量删除（无消费方，`/model` 分支文案改为指向设置面板真正切换）。
- ~~tauri 打包图标缺 `.ico`/`.icns` 多尺寸~~ — ✅ 已修（2026-08-11）：由现有
  512×512 品牌 PNG 通过 Tauri CLI 生成标准 ICO/ICNS，并加入 bundle 配置。
- ~~serve 多会话设计文档仍描述 `GET /api/mode` 返回固定 build~~ — ✅ 已回写
  当前 per-session 模式与未知会话 404 语义。
- ~~serve 的 chat/history/post_mode handler 对未知会话静默创建~~ — ✅ 已统一：
  相关 handler 先调用 `require_existing_agent`，运行时池与持久化库均不存在时返回
  404；WebUI 可据此区分会话已删除和服务暂时不可达。
- ~~`SESSION_MODES` 静态 map 条目无清理~~ — ✅ 已修：会话列表刷新时通过
  `prune_session_modes` 清除不在运行时池中的条目，并有回归测试。
- ~~**session_store 测试跑在真实用户库上**~~ — **已解决（2026-08-08）**：`with_db`
  在 `cfg(test)` 下整体改走 `effective_db_path()` 注入点（与 `util::home_dir_from`
  同一套纯函数/路径注入思路，不碰进程全局 env）：线程局部覆盖 → session_store
  自己的测试各用一个 per-test TempDir；进程级共享临时库 fallback → 跨线程写者
  （batcher `spawn_blocking` flush、session_manager revive）落在共享临时库。
  schema 初始化抽成 `init_db()`，生产 OnceLock 单例与测试 per-path 连接缓存共用，
  生产行为不变（非测试构建 `db_path()` 结果逐字节一致）。验证：`cargo test
  -p dtcloud-code-core` 753 全绿；真实 `sessions.db`（含 -wal/-shm）mtime 跑前后
  不变；`env -u HOME -u USERPROFILE` 下 session_store/batcher/session_manager
  测试仍全绿（若经真实 home 解析 `data_dir()` 会 panic）——测试路径不再触达
  真实用户库。

---

## 7. 2026-08-08 TUI「思考中」永久卡死修复轮

用户报告：TUI 里提问后永远卡「思考中」。只读调查定位三处叠加缺陷，均已修复：

- **根因：provider 等响应头无超时** — ✅ 已修。reqwest Client 只有
  `connect_timeout(10s)`；TCP 连上但服务器不发响应头（半开连接/挂起的反代）
  时 `send().await` 永久挂起。`provider_retry.rs::send_with_retries` 现给
  `send()` 套 `RESPONSE_HEADER_TIMEOUT = 120s`（按可重试网络错误走退避，
  耗尽后返回 `Timeout` typed error），错误响应读 body 套 30s 超时。+2 单测。
- **bash `timeout_seconds` 无上限** — ✅ 已修。钳制到 `MAX_TIMEOUT_SECONDS
  = 600`，被钳时结果尾部注记 `[note: timeout_seconds clamped to 600s]`，
  schema/description 同步。+3 单测。
- **放大器：TUI 取消链路断裂** — ✅ 已修。raw mode 下 Ctrl-C 是普通按键且
  被 `_ => {}` 丢弃，TUI 无任何 cancel 触发者，卡住只能 kill 进程。现
  `execute_turn` 用 `select!` 监听事件通道，turn 期间 **Esc / Ctrl-C** 取消
  当前 turn（changes 面板打开时 Esc 保留关面板语义；审批模态活跃时不抢事件）；
  `Agent` 新增 `reset_cancel_token()` 解决粘性 token 跨 turn 复用问题。

**遗留状态更新（2026-08-13）**：

- ~~SSE keepalive 可无限延长流~~ — ✅ 已解决：保留 120s chunk idle 超时，并增加
  30 分钟整条流绝对上限；keepalive 只能刷新 idle deadline，不能刷新总 deadline。
- ~~等响应头与重试退避不可取消~~ — ✅ 已解决：`send_with_retries` 接收
  `CancellationToken`，等待响应头、读取错误 body 和重试退避均通过 `select!` 即时取消；
  OpenAI/Claude 两个 provider 已接线，并有暂停时钟回归测试。
- ~~TUI turn 外（主循环空闲时）Ctrl-C 仍无行为~~（已解决，2026-09-02：
  空闲时 Ctrl-C 双击退出——第一次提示，2 秒内再按退出；Ctrl-D 保持直接退出）。
- ~~`/skill` 路径（commands.rs::cmd_skill）仍走无 select 的 `run_turn_with_ui`，
  取消键不支持~~（已解决，2026-09-01：取消接线已下沉到 `run_turn_with_ui`
  本体，`/skill` 与普通输入共用，Esc/Ctrl-C 均可取消）。
- turn 期间输入的文字按键会被丢弃（改动前是堆在通道里 turn 后回放成新输入，
  该行为本就未定义；如需保留输入需另做输入缓冲设计）。

## 8. 2026-08-25 审查轮（browser/verify/checkpoint/watch/turn-resume）遗留项

- ~~**browser 工具 SSRF 覆盖缺口**~~（已解决，2026-09-01）：`validate_url_ssrf`
  已下沉到 `dtcloud-code-core::ssrf`，`web_http` 与 `browser_tool` 共用完整
  SSRF 防护（IP 字面量拒绝 + DNS 解析指向内网拒绝）。
- ~~**VerifyConfig 未暴露为 TOML 配置**~~（已解决，2026-09-01）：`VerifyConfig`
  移至 `dtcloud-code-config` 并以 `[verify]` 段暴露（`enabled`/`max_rounds`/
  `timeout_secs`/`commands`），CLI 各入口已接线。
- ~~**/checkpoint、/watch 为 CLI 专用命令**~~（已解决，2026-09-02，`4dc9c3c`）：
  serve 侧已接线（`POST /api/checkpoint`、`GET /api/checkpoint`、
  `POST /api/checkpoint/restore`、`POST /api/watch/off`），webui `api.ts`
  全部消费；两命令已入共享 slash_catalog（`slash_commands.json`，标注
  "serve/WebUI via API"），各端命令面板可见。
- ~~**turn 恢复目前仅覆盖 REPL `/resume`**~~（已解决，2026-09-01，`10815c1`）：
  serve 已提供 `GET /api/chat/pending`（中断 turn 查询）与
  `POST /api/chat/resume`（注入恢复提示，REPL `/resume` 等价物），
  webui 已接入——多会话恢复流程已统一，不再依赖各宿主自行读 `pending_turn`。

## 9. 2026-09-13 前端壳层重构轮（UI/交互全面重构）

界面与交互全面重构，重复与技术债集中在壳层（聊天核心、面板原语、design-tokens
此前已是单一来源，未动）。本轮全部完成：

- **shared-ui 新增 `shell/` 层**：`navRegistry`（声明式导航注册表，消灭
  ActivityBar 桌面列/移动底栏/more-sheet 三份硬编码数组）、`shellState`
  （侧栏三态 + 底栏 tab + 模态的统一 reducer，Esc 优先级栈内置）、
  `shortcuts`（快捷键注册表，App 键盘监听与命令面板/快捷键对话框同源）、
  `storage`（统一 localStorage 持久化，含 legacy key 迁移）、`ShellLayout`
  插槽骨架；另有 `components/overlay/`（Modal/Sheet/Tooltip 原语，portal 化
  Tooltip 解决 overflow 裁剪）与共享 `SearchPanel`（transport 注入）/
  `SettingsLayout`（section 骨架）。
- **webui**：`App.tsx` 352 → 146 行；`SidebarPanel.tsx` 326 → 80 行薄
  dispatcher（6 个混杂面板拆为独立文件）；本地 SearchPanel 实现删除换共享版。
- **desktop**：`App.tsx` 537 → 317 行；SearchPanel 234 → 88 行薄壳；
  CommandPalette/UnsavedChangesDialog/TextInputDialog 迁 Modal 原语；
  SettingsPanel 迁 SettingsLayout；42 处原生 `title` 换 Tooltip（键盘可达）。
- **design-tokens**：阴影按表面层级重分级（tokens.json 与 globals.css 漂移已
  对齐），亮主题补齐 lg/xl 阴影档；零使用 legacy 别名清理，存量别名标注
  "新代码勿用"。

**已知遗留（低优先级）**：Tooltip 无视口边缘 flip；`PanelTabBar` 内部 tab
按钮无法从端侧注入 Tooltip（需 shared 支持）；desktop 未采用 ShellLayout
（四列结构 + `data-layout` e2e 选择器不兼容插槽模型），如未来统一需
ShellLayout 支持右栏。

**2026-09-13 续（菜单与面板内容全面覆盖）**：
- webui rules/memories 占位面板接入真实内容：serve 新增 `/api/rules*`、
  `/api/memories*` 端点（rules 白名单逻辑从 src-tauri 下沉 `core::rules`，
  src-tauri 命令变薄壳；memories 复用 crates/memory，spawn_blocking）；
  RulesPanel/MemoriesPanel 上收 shared-ui（transport 注入），desktop 本地
  实现删除。
- shared-ui 新增 `Menu`（anchorPoint 右键/anchorRef 下拉、方向键导航、
  trailing/separator 支持）与 `Popover`（自定义内容浮层）原语：desktop
  FileExplorer 右键菜单与 SettingsModelSection 添加 provider 下拉、webui
  桌面端 more-sheet 浮层全部收敛。
- desktop 面板规范化：Solo/Tasks/Figma/DTCloud/Remote/Spec 等面板头部换
  PanelHeader、主按钮换 PanelPrimaryButton、var() 状态色归并 token class；
  两端原生 `title=` 清零（Tooltip `wrapperClassName` 覆盖绝对定位按钮）。
- 修复回归：矮窗口下 ActivityBar"更多"按钮被溢出（移出滚动区钉底）。
- AgentPanel 删除从未渲染的 subagents fetch（后端返回静态清单，无 UI 设计）。

**新遗留**：TerminalPanel 自写 tab 条未迁 PanelTabBar（xterm 场景特殊，
低优先）；~~webui 面板区存在"壳标题栏 + PanelHeader"双横条~~（✅ 已修，
见下方 2026-09-14 第二次续）。

**2026-09-14 第二次续（双横条去重 + typeahead + 门禁补洞）**：
- ~~双横条去重~~：git/rules/memories 自带 PanelHeader 的面板，桌面端壳层
  不再画自己的标题栏，关闭钮浮动到 PanelHeader 行右上角（action 区
  CSS 让位 32px）；移动端抽屉保留完整壳标题栏。面板登记在
  `SidebarPanel.tsx` 的 `PANELS_WITH_HEADER`（有钉住测试，新增带
  PanelHeader 的面板需登记）；PanelHeader 原语 action 带稳定 class
  `panel-header-action`。
- Menu 原语补 WAI-ARIA typeahead（重复同字符循环、不同字符延伸前缀）。
- 两端 TitleBar/ActivityBar/BottomPanelBar/命令面板的硬编码 Ctrl 文案
  全部换 formatShortcut 同源（mac ⌘）。
- ~~quality-gate.sh/.ps1 quick 档补 build + check:bundle~~ — ✅ 已落地
  （2026-11-07 核实：sh 41-49 行 / ps1 45-49 行均含 build + check:bundle）。
- ~~Tooltip 无视口翻转~~（✅ 首次续已修，含 3 个测试）。

**2026-09-14 续（UI/交互审计批次6，PR fix/ui-audit-batch6）**：

审计清单 14 项全部处理，13 项落地（详见 reports/ui-interaction-audit-
2026-09-14.html）：
- 输入区 @/# 文件引用搜索 150ms 防抖 + 搜索中 combobox 语义（role=status、
  aria-activedescendant 仅指向真实存在选项）；
- Tooltip 视口边缘翻转（首选侧放不下翻对侧，居中轴越界钥制）——
  §9 首条遗留已清；
- 新增 shared `useInert`：webui 窄屏抽屉背景 inert 上收复用，desktop
  紧凑布局侧栏 overlay 打开时背景（编辑器/聊天栏）同步 inert；
- desktop 更新横幅由 fixed 悬浮改文档流 push 条（不再遮挡底部面板）；
- **会话删除闭环**：serve 新增 `DELETE /api/session`（先 abort 进行中
  turn 再 SessionManager::delete；busy 409；不存在幂等 200），webui
  会话列表悬停删除 + ConfirmDialog 危险确认，删当前会话自动兑底新建；
- forced-colors（Windows 高对比）适配两端 styles.css；
- mac 快捷键文案按平台显示 ⌘/Ctrl（formatShortcut）。

**本轮新发现：bundle 预算被静默拱破**——!90 起 desktop 设置中心改静态
导入（叠加 ChatPanel 一直静态导入）把 entry 拱到 268.3 KiB（基线 230）；
webui cmd.help 文案进 canonical i18n 后 280.1/276。根因是
`quality:quick` 门禁不含 `check:bundle`，超标无人拦截。已修复：设置/
聊天/ConfirmDialog 回归 lazy（desktop entry 184.8 KiB、webui 280.1 KiB），
基线重定 webui 281/465、desktop 195。

**新遗留（待后续 PR）**：
- ~~**quick 门禁补 `check:bundle`**~~ — ✅ 已修（7f3ccbc：quick 档加 build +
  check:bundle，双脚本同步）。
- **更新下载无取消**：tauri updater 插件的 `downloadAndInstall` 无中断
  API（进度回调只读、promise 无法安全放弃），硬编取消会造成半安装状态；
  等上游支持后再补 UI（UpdateBanner 下载中加取消按钮）。关闭应用即可
  安全终止下载，无半安装风险。
- **e2e linux 视觉基线过时**：快照基线有 win32/linux 两套（维护者本地
  产出），CI 不跑 playwright（两个 ci.yml 均无 e2e 步骤）。!96 起侧栏
  改动使 linux 基线落后（!99 已重录 win32 侧，实测仅 landscape 一张真
  diff）；下次在 Linux 环境跑 `npx playwright test --update-snapshots`
  重录并逐张确认 diff 为侧栏/会话行改动即可。
- ~~**会话重命名需存储 schema 演进**~~ — 纠错：`sessions.title` 列与
  `set_session_title()` 存储层早已就绪（AI 自动起名同路径），无需 schema
  演进；已实现 POST /api/session 重命名端点 + 会话行内编辑（见
  fix/ui-audit-batch6-followups）。

- ~~**rustls RUSTSEC-2026-0285（TLS 1.3 跨加密级别握手消息接受）**~~ —
  ✅ 已解决（2026-10-23）：上游发布 0.23.46（连带修 RUSTSEC-2026-0346/
  0348/0349），两个 workspace 已 `cargo update -p rustls`（0.23.43→0.23.46、
  0.23.41→0.23.46；连带 rustls-webpki 0.103.16、webpki-roots/
  webpki-root-certs 1.0.11），两侧 0285 ignore 条目已删除，deny advisories
  全绿。

- ~~**zip RUSTSEC-2026-0367/0368/0369（2026-10 批量披露，修复版 9.0.0）**~~ —
  ✅ 已解决（2026-11-19）：两侧锁均已到 zip 9.3.0（quick-xml 也到 0.41.0，
  对应 RUSTSEC-2026-0194/0195），两侧 deny.toml 的 5 条 ignore 已删除，
  `cargo deny check advisories` 全绿。教训：依赖升级后必须同步清理 ignore，
  cargo-deny 会把未命中的 ignore 判为 advisory-not-detected 直接失败。

## 10. 2026-11-04~07 headless 与生态批次（!136–!155）

Linux 构建自愈 + headless 全套 + 插件市场 + 网关档位探测 + CI 守门基建，
详见 CHANGELOG「Headless 与生态批次」。本轮**新增**的已知债与教训：

### 已解决（留档）
- Linux 构建三连（bind_on 漏 await / 死常量 / `Z:\` 夹具）+ Cargo.lock 补条目
  ——Unix 分支从未编译过，`rust-toolchain.toml` 升 1.90。
- `run` 持久化缺陷：一次性进程退出赶不上 batcher tick flush，headless 会话
  落库为空——`run` 收尾必须 `batcher::flush_barrier()`。**教训：新增长驻
  批处理消费的命令，必须检查退出丢数据。**
- config loader 逐段合并函数对新段默认丢弃——`[plugin_market]` 实爆。
  **教训：新增 config 段必须同步补合并规则**（"偏离默认才覆盖"惯例）。
- `ask_user` 非 TTY stdin 无限阻塞 → 立即 `Unanswered` 降级（!150）。
- e2e 满载 flaky 根治：Playwright 全局 expect 5s→10s（!153，此前三次
  逐用例打补丁，本轮起超时类问题优先考虑全局参数）。

### 新增已知债（低优先级，按杠杆排序）
1. ~~**协调器会话模型**~~ — ✅ 已解决（!160，2026-11-07）：`--session/
   --continue` + `--planner` 解禁——planner 与 executor 共享同一会话
   （先恢复历史、后按运行顺序追加，转录呈"任务→计划→执行"序列）；
   `--goal` 保持报错（checkpoint 持久化与会话链正交）。
2. ~~**webui bundle 预算顶格**~~ — ✅ 已回收（!166，2026-11-07）：
   settings.model 命名空间 i18n 懒注册落地（62 键 ×2 语言随
   SettingsModelSection 懒 chunk 加载，entry 285.2→281.0 KiB），
   预算余量恢复 ~7 KiB。
3. **本机 CI watcher 只跑 quick 档**（e2e/full 仍手动）：可加"每日一次
   full"调度；AtomGit Runner 绑定后由平台流水线接管、watcher 退役。
4. **网关模型清单人工同步**：`free_gateway` 兜底清单与
   `gateway_probe::PROBE_CANDIDATES` 需在网关档位调整时人工更新
   （后续可接启动拉取 `/v1/models` + 实测自愈——注意目录快照不可信，
   必须逐模型实测）。
5. **AtomGit Runner 未绑定**：quality-quick workflow 注册 active 但平台
   无 runner 调度（控制台入口对个人仓库未开放）；本机 watcher 顶位。

### 教训汇总（跨轮通用）
- Windows 端开发的批次合入必须过 Linux 门禁（!105/!107/2700093 三次
  实爆推动 CI 基建）。
- `StreamEvent` 加变体需同步三处穷举 match：serve.rs、desktop chat.rs
  （编译强制）、TUI helpers（有通配）；webui switch 未知类型静默忽略。
- 直推 master 的流程违规已在会话中发生四次——协作纪律依赖 CI 拦截
  而非人的记忆。

## 11. 协议 schema 单一来源（ts-rs 生成，2026-11-14 起）

流式协议的 TS 侧类型改为 **Rust 生成物**：`crates/core/src/agent/types.rs`
的 `StreamEvent`/`TurnSummary`/`TurnCommand`/`TurnStatus` derive `ts_rs::TS`
（serde-compat 读 serde 属性，wire 格式零变更），经
`cargo test -p dtcloud-code-core export_bindings` 写入
`packages/shared-ui/src/types/generated/`（**生成物入库，勿手改**；
`.cargo/config.toml` 的 `TS_RS_LARGE_INT=number` 把 u64 映射为 number；
`TS_RS_EXPORT_DIR` 以 `relative = true` 给出绝对的导出基目录，导出不随测试
进程工作目录被改动而漂移）。
shared-ui `chat.ts`/`turn.ts` 改为生成类型别名，webui/desktop 手写
union 已删除。

**新增 `StreamEvent` 变体的标准流程**：
1. 改 Rust 枚举（serde rename 照惯例）；
2. Rust 消费面接线：serve.rs `stream_event_to_sse` 与 desktop chat.rs
   `stream_event_payload`（穷举、编译强制）、daemon_client `parse_frame`
   + `AttachEvent`、desktop daemon.rs `attach_event_payload`、
   TUI helpers / headless fold（有通配，按语义决定是否处理）；
3. `cargo test -p dtcloud-code-core export_bindings` 重新生成 TS；
4. TS 消费面接线（编译强制点）：shared-ui `useChatCore` 的 switch 是
   never 穷举守卫——新变体不接线直接编译报错；三个解析器
  （webui api.ts `parseSseEvent`、desktop chatTransport
   `toCanonicalEvent`、shared-ui daemon.ts `parseDaemonWireEvent`）
   各补 case（对象负载走 JSON.parse + 坏负载 warn+null）；
5. `node scripts/check-protocol-schema.mjs`（quality-gate quick/full
   共通）校验生成物与 Rust 源同步，漂移即红。

**已知留账（范围外，后续批次）**：
- serve REST 端点是 ad-hoc `json!`（仅 BranchSessionRequest/RenameSessionRequest
  是命名 struct）——纳入生成需先引入命名 DTO；
- desktop Tauri 的 tool_result 负载是 summary 截断形（`{id,name,success,summary}`），
  与 wire SSE 形（`{name,id,result,success}`）不同构，靠 useChatCore 运行时
  宽容；统一形状或把 AttachEvent 负载纳入 schema 时一并处理；
- tauri-specta（Tauri command bindings 生成）未引入。

## 12. 遥测（OpenTelemetry metrics，2026-11-14 起，默认关）

`[telemetry]` 段（`TelemetryConfig`，enabled/otlp_endpoint/export_interval_secs/jsonl）
控制 OpenTelemetry metrics 双出口：OTLP http-proto（reqwest blocking + rustls，
**无 tonic**——workspace 依赖纪律，`cargo tree -i tonic` 必须为空）与本地
JSONL（`~/.dtcloud-code/telemetry.jsonl`，0o600，schema_metrics 静默降级范式）。
指标：`dtcode.token.usage`（provider/model/kind）、`dtcode.tool.calls`（tool/outcome）、
`dtcode.tool.duration`、`dtcode.turn.duration`、`dtcode.turn.count`（outcome）。

- 初始化统一在 `ensure_providers_or_guide`（所有 CLI 入口的公共漏斗）；flush
  屏障与 batcher::flush_barrier 同位（run/协调器/serve 优雅退出）。
- **新增段/依赖教训重申**：`[telemetry]` 的 merge_into 条目是必须项（!148 坑）；
  根 workspace 加依赖后 **src-tauri 的 Cargo.lock 必须同步提交**（!171→!174→本批
  三次实爆后本批起纳入同一 PR）。
- opentelemetry-otlp 0.33 坑：编码随 feature（http-proto）而非 builder 方法；
  `with_endpoint/with_timeout` 在 `WithExportConfig` trait 上（需显式导入）；
  SDK testing 模块已无 InMemoryMetricExporter——OTel 数据面断言走 wiremock
  真 collector（proto body 明文含指标名）。

**phase 2 留账**：traces 信号（tracing-opentelemetry 桥，需要 turn/tool span
化）、prompt 内容导出（隐私开关 log_prompts，默认关）、serve /api/admin/stats
聚合遥测增量、Prometheus 拉取端点（opentelemetry-prometheus-exporter）。

## 13. 声明式自定义代理（.dtcloud-code/agents/*.md，2026-11-15 起）

桌面端既有的 agents/*.md 约定提升为 core 协议：`~/.dtcloud-code/agents/`（全局）
+ `<cwd>/.dtcloud-code/agents/`（项目层，**工作区信任门控 fail-closed**，与项目
hooks.json 同模型）；frontmatter `description/model/tools`（`provider` 仅解析
告警——core inline 子代理硬继承父 provider Arc），body = system prompt。
subagent 工具解析顺序：声明 → 内置 6 角色 → general 回退（回退时附可用清单
让模型自我纠正）。机制：model 走子代理 `model_override`（不置位校准信号）；
tools 走 `Agent.allowed_tools` → user-message 边界重灌 `active_skill_acl`
（复用既有白名单强制）。plan 模式：声明 tools 全部 `read_only()` 才放行。

**phase 2 留账**：
- cross_process + 自定义代理：task_run 不读 payload.role，且任务 cwd 与项目
  层信任语义纠缠——本批显式拒绝（"inline-only"）；支持需 payload 增字段 +
  task_run 消费 + cwd 信任判定；
- `.claude/agents/` 等兼容目录（skills 已有 compat 层，agents 未接）；
- per-agent provider 切换（声明 `provider` 字段现被忽略并 warn）；
- per-agent 权限门/沙箱根（子代理硬继承父 Arc）与 inline bg（原本未实现）；
- 桌面端 `parse_agent_md` 补 `tools` 字段（core 侧已生效，桌面展示层未跟）。

## 14. 自更新通道现状（2026-12-06，v0.10.1 发布时澄清）

v0.10.1 发布时实测澄清了通道机制（CONTRIBUTING「发布版本」已按事实重写）：

- **CLI 通道已激活**：清单地址硬编码 `DEFAULT_MANIFEST_URL` =
  `releases/download/v0.9.0/latest.json`（release 附件；302 → CDN，匿名可读）。
  **现有各版本二进制读的都是这一个 URL**——发新版 = 更新 v0.9.0 附件内容
  （`DELETE /releases/{tag}/attach_files/{id}` 后经 upload_url 重传；同名覆盖
  会被回调静默拒绝、upload_url 预签名几分钟过期）。
  **候选优化**：把常量改指稳定地址，免去"所有版本共享一个附件"的耦合；需要
  一次老二进制迁移考量，未做。
- **桌面 updater 通道未建立**：endpoint（`updates` 分支根 `latest.json`）自始
  404，桌面更新检查一直静默失败（§9 的"更新下载无取消"以它建立为前提）。
  建立需要四平台签名 Tauri 更新件（macOS 无法在 Linux 构建）+ 签名私钥；设计的
  流水线 `.github/workflows/release.yml` 走 GitHub secrets，而本仓托管在
  AtomGit，从未运行。桌面 deb（免签名）已随 v0.10.1 挂上 release 供手动安装。
- **本地构建事实**：`cargo tauri build --bundles deb` 免签名可用（约 14 分钟）；
  本机无签名钥匙时 tauri 在打包完成后报签名错并 EXIT=1，**包完好**，勿按退出码
  丢弃。`npm run release:publish` 会把 `--artifacts` 目录里**所有文件**都传成
  附件（v0.10.1 因此多了一个自指的 latest.json，无害）。
