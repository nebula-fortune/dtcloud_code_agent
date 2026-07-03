# DTCloud Code Agent (Rust)

A DeepSeek-native AI coding agent for your terminal — rewritten in Rust.

> Inspired by [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) (Go),
> this is a ground-up Rust implementation following the same config- and plugin-driven architecture,
> tuned around DeepSeek's prefix cache so token costs stay low across long sessions.

## Features

- **Config-driven.** Providers, the agent, enabled tools, and plugins are all declared in `dtcloud-code.toml`. No hardcoded models.
- **Multi-model & composable.** DeepSeek ships as a preset; any OpenAI-compatible endpoint is a config entry, not new code.
- **Plugin-driven.** External tools run as subprocesses over stdio JSON-RPC (MCP-compatible). Built-in tools self-register via explicit arrays.
- **Zero-friction distribution.** Single static binary (7MB); `cargo build --release` produces a self-contained executable with no runtime dependencies.
- **Rust performance.** Memory-safe, zero-cost abstractions, async I/O with tokio, streaming SSE with back-pressure.
- **Two-model collaboration.** Planner + executor in separate sessions, prefix-cache-stable.
- **Context compaction.** Auto-summarize when context fills, keeping user turns verbatim.
- **Permission & sandbox.** Per-call gate: deny > ask > allow > fallback. File-write confinement, forbidden reads, bash safety.

## Quick Start

### Install

```bash
# Option A: One-liner (Linux / macOS)
curl -fsSL https://gitee.com/xingyun666666/dtcloud_code_agent/raw/master/install.sh | bash

# Option B: Clone & Make
git clone https://gitee.com/xingyun666666/dtcloud_code_agent.git
cd dtcloud_code_agent
make install

# Option C: Manual build
cargo build --release
cp target/release/dtcloudcode ~/.local/bin/
```

### Configure & Run

```bash
# Setup (creates dtcloud-code.toml)
dtcloudcode setup

# Set your API key
export DEEPSEEK_API_KEY=sk-...

# AtomCode-style: just pass a prompt
dtcloudcode "explain the main.rs file"

# Interactive chat
dtcloudcode --chat

# Web frontend
dtcloudcode serve
```

## Commands

| Command | Description |
|---------|-------------|
| `dtcloudcode setup` | Interactive setup wizard (3-step: language + provider + confirm) |
| `dtcloudcode run "prompt"` | One-shot prompt execution |
| `dtcloudcode chat` | Interactive multi-turn conversation (TUI by default; `--simple` for line UI) |
| `dtcloudcode serve` | Local web frontend (default: http://127.0.0.1:8787; real agent wired) |
| `dtcloudcode plugin install <git-url>` | Clone a plugin repo, surface skills/commands/MCP |
| `dtcloudcode plugin list` | List installed plugins (with skills/cmds/mcp markers) |
| `dtcloudcode plugin remove <name>` | Remove an installed plugin |
| `dtcloudcode login [--issuer atomgit]` | OAuth Authorization Code login (browser + callback server) |
| `dtcloudcode logout [--issuer atomgit]` | Drop a stored OAuth token |

## Configuration

A minimal `dtcloud-code.toml`:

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

Resolution order: **flag > `./dtcloud-code.toml` > `~/.dtcloud-code/config.toml` > built-in defaults**.

## Architecture

```
crates/
├── core/                   # Provider/Tool traits, Session, Agent, Coordinator, Compaction, auth, memory, skills, plugin_install, bg_session
├── config/                 # TOML loading & resolution
├── provider-openai/        # OpenAI-compatible streaming impl (SSE)
├── tool-builtin/           # 19 built-in tools
├── tool-codegraph/         # 11 code-intelligence tools
├── permission/             # Policy, Gate, Sandbox, Approver, BashSafety
├── plugin/                 # MCP client (stdio + streamable-http), ToolAdapter
└── cli/                    # main.rs, subcommands: setup/run/chat/serve/plugin/login/logout
```

Dependency direction (acyclic): `cli → {core, plugin, config} → {tool, provider}`.

### Built-in Tools

24 built-in tools across two crates:

**Core file/shell tools** (`tool-builtin`):

| Tool | Description | Read-only |
|------|-------------|-----------|
| `read_file` | Read file contents with line numbers | ✅ |
| `write_file` | Write/create files with parent dirs | ❌ |
| `edit_file` | Replace exact text fragments in files | ❌ |
| `move_file` | Rename/move files | ❌ |
| `Bash` | Run shell commands; `run_in_background=true` spawns detached | ❌ |
| `ls` | List directory contents | ✅ |
| `glob` | Find files by glob pattern | ✅ |
| `grep` | Search file contents by regex | ✅ |
| `search_replace` | Multi-file batch replace (regex + capture groups) | ❌ |
| `change_dir` | Switch agent working directory | ❌ |
| `auto_fix` | Run lint/typecheck → parse errors → iterate fixes | ❌ |
| `read_image` | Read image → base64 + metadata (vision models) | ✅ |
| `remember`/`recall`/`forget` | Persistent cross-session memory | ❌ |
| `use_skill` | Invoke a named skill template | ✅ |

**Code-graph + web tools** (`tool-codegraph`):

| Tool | Description | Read-only |
|------|-------------|-----------|
| `list_symbols` | List symbols in a file (regex/text matching; `repo_map` uses real tree-sitter AST) | ✅ |
| `read_symbol` | Read a single symbol's full source | ✅ |
| `find_references` | Find all references to a symbol | ✅ |
| `trace_callers` | Reverse call graph BFS | ✅ |
| `trace_callees` | Forward call graph BFS | ✅ |
| `trace_chain` | Shortest call chain between two symbols | ✅ |
| `file_deps` | File dependency graph (import/use analysis) | ✅ |
| `blast_radius` | Change impact analysis (transitive closure) | ✅ |
| `web_search` | Web search | ✅ |
| `web_fetch` | Fetch URL → Markdown | ✅ |

### Slash Commands (in `chat`)

| Command | Description |
|---------|-------------|
| `/help`, `/h` | Show available commands |
| `/quit`, `/q` | Quit |
| `/clear` | Clear conversation history |
| `/image <path>` | Read an image (metadata + base64) |
| `/plugin install <git-url>` | Install a plugin repo |
| `/plugin list` | List installed plugins |
| `/plugin remove <name>` | Remove a plugin |

### Permission Rules

Rules follow the pattern `Tool(specifier)`:
- `Bash(go test:*)` — allow any command starting with `go test`
- `Edit(docs/**)` — allow edits under the `docs/` directory
- `Bash(rm -rf*)` — deny dangerous commands

Priority: `deny > ask > allow > fallback`. Read-only tools default to `Allow`.

### MCP Plugins

```toml
[[plugins]]
name    = "example"
command = "dtcloud-code-plugin-example"
type    = "stdio"              # or "http" with url = "..."
```

Tools surface as `mcp__<server>__<tool>`. `${VAR}` / `${VAR:-default}` expanded in command/args/env/url/headers.

## Roadmap

See [ROADMAP.md](./ROADMAP.md) for the full plan based on gap analysis with AtomCode.

| Phase | Priority | Description |
|-------|----------|-------------|
| Phase 1 | 🔴 P0 | Code graph tools (8) + Web tools (2) |
| Phase 2 | 🔴 P0 | Session persistence, search_replace, auto_fix |
| Phase 3 | 🟡 P1 | Skills, project instructions, memory, multi-provider |
| Phase 4 | 🟢 P2 | Background sessions, bash background, wizard, plugin install |
| Phase 5 | 🔵 | SSE streaming serve, `/bg` chat wiring, memory BM25, planner+executor |

## Development

```bash
cargo check --workspace    # type-check all crates
cargo test --workspace     # run tests
cargo build --release      # release binary (7MB)
cargo clippy --workspace   # lint
```

## License

MIT
