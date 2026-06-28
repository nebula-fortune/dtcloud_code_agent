# Reasonix (Rust)

A DeepSeek-native AI coding agent for your terminal — rewritten in Rust.

> Inspired by [DeepSeek-Reasonix](https://github.com/esengine/DeepSeek-Reasonix) (Go),
> this is a ground-up Rust implementation following the same config- and plugin-driven architecture,
> tuned around DeepSeek's prefix cache so token costs stay low across long sessions.

## Features

- **Config-driven.** Providers, the agent, enabled tools, and plugins are all declared in `reasonix.toml`. No hardcoded models.
- **Multi-model & composable.** DeepSeek ships as a preset; any OpenAI-compatible endpoint is a config entry, not new code.
- **Plugin-driven.** External tools run as subprocesses over stdio JSON-RPC (MCP-compatible). Built-in tools self-register via explicit arrays.
- **Zero-friction distribution.** Single static binary; `cargo build --release` produces a self-contained executable with no runtime dependencies.
- **Rust performance.** Memory-safe, zero-cost abstractions, async I/O with tokio, streaming SSE with back-pressure.

## Quick Start

```bash
# Build
cargo build --release

# Setup (creates reasonix.toml)
./target/release/reasonix setup

# Set your API key
export DEEPSEEK_API_KEY=sk-...

# Run a prompt
./target/release/reasonix run "explain the main.rs file"
./target/release/reasonix run --model deepseek-pro "add unit tests for this function"
```

## Configuration

A minimal `reasonix.toml`:

```toml
default_model = "deepseek-flash"

[[providers]]
name        = "deepseek-flash"
kind        = "openai"
base_url    = "https://api.deepseek.com"
model       = "deepseek-chat"
api_key_env = "DEEPSEEK_API_KEY"

[tools]
enabled = []                  # omit/empty = all built-ins
bash_timeout_seconds = 120

[permissions]
mode  = "ask"                 # ask|allow|deny
deny  = ["Bash(rm -rf*)", "Bash(git push*)"]
allow = []
```

Resolution order: **flag > `./reasonix.toml` > `~/.reasonix/config.toml` > built-in defaults**.

## Architecture

```
crates/
├── core/                   # Provider/Tool traits, Session, Agent, Coordinator
├── config/                 # TOML loading & resolution
├── provider-openai/        # OpenAI-compatible streaming impl
├── tool-builtin/           # read/write/edit/move/bash/ls/glob/grep
├── permission/             # per-call Policy: allow/ask/deny rules
├── plugin/                 # MCP client (stdio + streamable-http)
└── cli/                    # main.rs, subcommand routing
```

Dependency direction (acyclic): `cli → {core, plugin, config} → {tool, provider}`.

### Built-in Tools

| Tool | Description | Read-only |
|------|-------------|-----------|
| `read_file` | Read file contents with line numbers | ✅ |
| `write_file` | Write/create files with parent dirs | ❌ |
| `edit_file` | Replace exact text fragments in files | ❌ |
| `move_file` | Rename/move files | ❌ |
| `Bash` | Run shell commands with timeout | ❌ |
| `ls` | List directory contents | ✅ |
| `glob` | Find files by glob pattern | ✅ |
| `grep` | Search file contents by regex | ✅ |

### Permission Rules

Rules follow the pattern `Tool(specifier)`:
- `Bash(go test:*)` — allow any command starting with `go test`
- `Edit(docs/**)` — allow edits under the `docs/` directory
- `Bash(rm -rf*)` — deny dangerous commands

Priority: `deny > ask > allow > fallback`. Read-only tools default to `Allow`.

## Roadmap

| Milestone | Status | Description |
|-----------|--------|-------------|
| M1 | ✅ | Skeleton, config, non-streaming provider, CLI |
| M2 | 🔜 | Streaming SSE, Agent main loop, tool-use cycle |
| M3 | ✅ | Built-in tools (read/write/edit/move/bash/ls/glob/grep) |
| M4 | 🔜 | Permission gate, sandbox, interactive approval |
| M5 | 🔜 | MCP plugin client (stdio + streamable-http) |
| M6 | 🔜 | Compaction, Coordinator, slash commands, TUI, serve |

## Development

```bash
# Check all crates
cargo check --workspace

# Run tests
cargo test --workspace

# Build release binary
cargo build --release

# Lint
cargo clippy --workspace
```

## License

MIT
