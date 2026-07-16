# 待办：剩余架构性改进

> 本文件记录经两轮深度代码审查后**仍未处理**的大型架构性改进。前两轮已修复
> ~70 处问题（安全 / 正确性 / 性能 / 异步阻塞），状态稳定；以下各项**风险或
> 体积较大**，建议各自作为独立 PR、单独评审与充分验证，不要在快速批次里赶。

## 1. `tokio::Mutex<Agent>` 跨整轮持锁（高风险 / 架构性）

`Agent` 以 `Arc<tokio::sync::Mutex<Agent>>` 共享，在多处锁跨越整个
`agent.run().await`（一次 turn 含多轮 LLM + 工具调用，可达数十秒~分钟），
导致后台 / 并发请求退化为排队串行，compaction 期间完全冻结。

**持锁点**：
- `crates/cli/src/commands/chat/mod.rs:800`（chat REPL 主循环）
- `crates/cli/src/commands/chat/mod.rs:528`（`/plan`）、`:715`（`/skill`）
- `crates/cli/src/commands/serve.rs:225`（`/api/chat`）、`:343`（`/api/chat/stream`）
- `crates/cli/src/commands/feishu.rs:300`
- `crates/core/src/bg_session.rs:68`（每个 `/bg` 后台任务）
- `crates/cli/src/commands/chat/handlers.rs:188`（`/compact`，持锁期间还发一次
  LLM summarize 请求 → compaction 期间 agent 对所有调用方冻结）

**方向**：把「可变状态」（session 消息、token 计数、sandbox/gate 等热切换字段）
与「运行循环」解耦——`run` 本身不持外层锁；或 `/compact` 等先 clone 必要快照、
drop 锁、再 await LLM。`run` 内部已持 `&mut self`，不依赖外层锁保证一致性。

## 2. `std::env::set_var("DTCLOUD_CODE_SESSION_ID")` 竞态（中 / 跨切面）

用进程级 env 传 session_id，多并发 agent（serve 多租户）会互相覆盖；且 POSIX
`setenv` 与并发 `getenv` 之间存在数据竞态（已知 UB）。

**写点**：`crates/core/src/agent/mod.rs:94,189,1628`
**读点**：`crates/core/src/skills.rs:364`（在 `resolve_async` 的 spawn_blocking
内读）、`crates/tool-builtin/src/todowrite.rs:143`

**方向**：改用 `tokio::task_local!`；`skills::expand_template` 改为接收
`session_id` 参数（`resolve_async` 捕获后显式传入 spawn_blocking 闭包——
spawn_blocking 不自动继承 task_local），todowrite 从 task_local 读。

## 3. `std::fs` / 同步阻塞 sweep（大 / 机械，单点价值低）

23 个工具文件的 `async fn execute` 内直接用 `std::fs` / `std::process::Command`
同步 IO，阻塞 tokio worker。正确范式见：
- `crates/tool-builtin/src/bash.rs`（`spawn_blocking`）
- `crates/tool-builtin/src/read_file.rs` / `write_file.rs`（`tokio::fs`）
- `crates/core/src/agent/mod.rs` 的 `commit_auto`（`spawn_blocking`）

**优先级最高**（LLM 高频 + 大仓库可秒级阻塞）：
- `crates/tool-builtin/src/grep_tool.rs`（全目录正则扫描）
- `crates/tool-builtin/src/glob_tool.rs`（大仓库遍历）

**清单**：`grep_tool.rs`、`glob_tool.rs`、`search_replace.rs`、`apply_patch.rs`、
`ls.rs`、`read_image.rs`、`todowrite.rs`、`use_skill.rs`、`memory_tools.rs`、
`dtcloud_scaffold.rs` / `dtcloud_server.rs` / `dtcloud_validate.rs`、
`crates/tool-codegraph/src/{list_symbols,read_symbol,find_references,trace_callers,trace_callees,trace_chain,blast_radius,file_deps,lsp_query,repo_map}.rs`

**方向**：纯文件读写换 `tokio::fs`；CPU / 遍历密集块包 `tokio::task::spawn_blocking`。

---

## 验证习惯

- `cargo check --workspace --all-targets` + 受影响 crate 的 `cargo test`
- 注意：`session_store` 与 `code_review` 的测试存在并发争抢同一 SQLite / git
  临时态的 flakiness（隔离单跑即过，非真实失败）
- 交叉编译验证：`RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --target x86_64-pc-windows-gnu -p dtcloud-code-cli`
  （产物 `target/x86_64-pc-windows-gnu/release/dtcode.exe`，仅依赖 Windows 系统 DLL）
