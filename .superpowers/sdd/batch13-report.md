# Batch 13 Report

## Decision

Outcome A. The plugin crate already contained working stdio and HTTP transports, MCP initialize/list/call APIs, live `McpToolAdapter`s, and lifecycle-safe transport ownership. The missing work was limited to making CLI setup asynchronous, converting configured plugins/MCP servers into transports, retaining clients in `ProviderSetup`, and registering discovered adapters.

## Files touched

- `crates/cli/src/commands/plugin_tools.rs`
- `crates/cli/src/commands/mod.rs`
- `crates/cli/src/commands/chat/mod.rs`
- `crates/cli/src/commands/serve.rs`
- `crates/cli/src/commands/feishu.rs`
- `crates/cli/src/commands/webui_cmd.rs`
- `crates/cli/src/commands/task_run.rs`
- `crates/plugin/tests/mcp_integration.rs`
- `README.md`
- `README.zh-CN.md`

## Tests added

- Real stdio subprocess mock handling `initialize`, `notifications/initialized`, `tools/list`, and `tools/call`.
- End-to-end assertion that a discovered `mcp__stdio__echo` adapter returns the subprocess response.
- CLI configuration conversion tests covering native MCP servers plus plugin entries.

## Verification

- `cargo build --workspace`: passed.
- `cargo test --workspace`: passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed.
- `cargo fmt --all -- --check`: fails because the existing workspace has unrelated formatting drift; no workspace-wide formatting was applied to avoid modifying unrelated files.

## TODOs

- Stdio uses the transport's existing fixed 30-second request timeout; `call_timeout_seconds` currently applies to HTTP only.
- Explicit async close on every CLI shutdown path is not added; retained clients keep processes alive for the session and stdio `kill_on_drop` terminates them on teardown.
