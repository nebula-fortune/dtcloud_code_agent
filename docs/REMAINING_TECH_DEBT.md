# 待办：剩余架构性改进

> 本文件记录经两轮深度代码审查后**仍未处理**的大型架构性改进。前两轮已修复
> ~70 处问题（安全 / 正确性 / 性能 / 异步阻塞），状态稳定；以下各项**风险或
> 体积较大**，建议各自作为独立 PR、单独评审与充分验证，不要在快速批次里赶。

## 1. `tokio::Mutex<Agent>` 跨整轮持锁（高风险 / 架构性）— 待办

`Agent` 以 `Arc<tokio::sync::Mutex<Agent>>` 共享，在多处锁跨越整个
`agent.run().await`（一次 turn 含多轮 LLM + 工具调用，可达数十秒~分钟），
导致后台 / 并发请求退化为排队串行，compaction 期间完全冻结。

**持锁点**：
- `crates/cli/src/commands/chat/mod.rs`（chat REPL 主循环 `run()`、`/plan`、`/skill`）
- `crates/cli/src/commands/serve.rs`（`/api/chat`、`/api/chat/stream`）
- `crates/cli/src/commands/feishu.rs`
- `crates/core/src/bg_session.rs`（每个 `/bg` 后台任务）
- `crates/cli/src/commands/chat/handlers.rs`（`/compact`，持锁期间还发一次
  LLM summarize 请求 → compaction 期间 agent 对所有调用方冻结）

**说明**：CLI 单用户 REPL 主循环持锁跨 `run()` 实际无并发损害（一次只跑一个）；
真正的损害在 **serve 多客户端**、**`/bg` 后台任务** 与 **`/compact` 冻结**。

**分阶段方案**（建议各自独立 PR + 人工并发场景验证）：
1. **`/compact` 解冻**（最低风险、最孤立）：把 `compaction::compact_with_session_id`
   拆为 `partition`(读+归档) → `summarize`(LLM，**不持锁**) → `apply`(写)。
   handler 改为：持锁 partition → drop 锁 → `summarize`(用 `Agent::provider()` clone
   出的 Arc) → 持锁 apply。`summarize` 已是独立 fn；`Agent::provider()` 已存在。
   *注：本项的收益是并发行为（不冻结 /bg），单元测试无法覆盖，需人工并发验证。*
2. **serve / `/bg` 的 run-lock 解耦**（高风险）：需把 chat 循环改为不在外层锁内
   `await run()`——但 `run(&mut self)` 全程需独占访问 session/token 计数，解耦需
   重构 agent 状态模型，务必单独评审。

`run` 内部已持 `&mut self`，不依赖外层锁保证一致性。

## 2. ~~`std::env::set_var("DTCLOUD_CODE_SESSION_ID")` 竞态~~ — ✅ 已修复

**已修复**（commit `9e879e0`）：新增 `core::SESSION_ID` task_local，`Agent::run`
在作用域内执行；`todowrite` 与 `skills.resolve` 优先读 task_local、回退 env。
`resolve_async` 在离开作用域前捕获 task_local 再传 `spawn_blocking`（后者不继承）。

**残留**：`Agent::new/with_session/set_session_id` 仍保留 `set_var` 作为
`/skill` 等非 run 路径的回退（彻底移除需把 3 处 `/skill` handler 也纳入
task_local 作用域，留后续）。并发 `run()` 的串台已消除。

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

## 验证习惯

- `cargo check --workspace --all-targets` + 受影响 crate 的 `cargo test`
- desktop 后端：`cargo check --manifest-path desktop/src-tauri/Cargo.toml --all-targets`
  （需系统库 `libsoup-3.0-dev` + `libwebkit2gtk-4.1-dev`）
- 注意：`session_store` 与 `code_review` 的测试存在并发争抢同一 SQLite / git
  临时态的 flakiness（隔离单跑即过，非真实失败）
- 交叉编译验证：`RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --target x86_64-pc-windows-gnu -p dtcloud-code-cli`
  （产物 `target/x86_64-pc-windows-gnu/release/dtcode.exe`，仅依赖 Windows 系统 DLL）
