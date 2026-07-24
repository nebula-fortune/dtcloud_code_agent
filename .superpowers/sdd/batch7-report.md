# Batch 7 — I6 Report

## Investigation findings

1. `crates/plugin/src/` is a maintained MCP client implementation, not orphaned code. Its public modules are `client`, `process`, `tool_adapter`, and `transport`; they provide JSON-RPC MCP clients, stdio/HTTP transports, remote-tool adaptation to `Arc<dyn Tool>`, and an MCP child-process manager.
2. `crates/cli/Cargo.toml:24` directly depends on `dtcloud-code-plugin` through the workspace dependency.
3. `setup_provider_and_registry` only registered built-in, codegraph, and quota tools; it did not call `dtcloud-code-plugin` before this change.
4. `crates/cli/src/commands/plugin.rs` manages plugin installation/list/removal through `dtcloud_code_core::plugin_install`; it does not invoke the MCP runtime. This remains useful and was retained.
5. `examples/plugin-stdio-example` is a workspace member and a reference MCP stdio server exposing `echo` and `wordcount`. Documentation references it. Its stale package/command examples were corrected.

The full reference search also found active MCP runtime use in `desktop/src-tauri`: `McpProcessManager` starts configured servers and registers discovered tools. Therefore deleting `crates/plugin` would break an active consumer and remove tested functionality.

## Decision

WIRE. The CLI now statically registers configured plugin tool names from `PluginEntry.trusted_read_only_tools` in `setup_provider_and_registry`. Registration performs no network connection, opens no socket, and starts no process.

## Files modified

- `crates/plugin/src/tool_adapter.rs`
- `crates/cli/src/commands/plugin_tools.rs`
- `crates/cli/src/commands/mod.rs`
- `README.md`
- `README.zh-CN.md`
- `examples/plugin-stdio-example/src/main.rs`

No files were removed.

## Test summary

- `cargo build --workspace`: passed.
- `cargo test --workspace`: passed; all workspace unit, integration, and doc tests passed.
- `cargo clippy --workspace -- -D warnings`: passed.
- Added a unit test proving two plugin configurations statically produce two namespaced tools without connecting.
- `cargo fmt --all -- --check`: not clean because the repository already contains unrelated rustfmt drift in numerous untouched files; task files were kept formatted without mass-changing unrelated code.

## Concerns / TODOs

- Static CLI tools intentionally return a runtime-not-connected error when invoked. A future CLI runtime manager must establish MCP connections lazily and replace/delegate these descriptors to live `McpToolAdapter` instances.
- `McpServerEntry` has no static tool-name metadata, so socket-free registration can only use `PluginEntry.trusted_read_only_tools`; `mcp_servers` still require runtime discovery.
- The desktop runtime currently connects at initialization and remains the active full MCP implementation.
