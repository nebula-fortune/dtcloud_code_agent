# DTCode (Rust)

A DeepSeek-native AI coding agent for your terminal — rewritten in Rust.

> Inspired by [DeepSeek-DTCloud Code Agent](https://github.com/esengine/DeepSeek-DTCloud Code Agent) (Go),
> this is a ground-up Rust implementation following the same config- and plugin-driven architecture,
> tuned around DeepSeek's prefix cache so token costs stay low across long sessions.

## Features

- **Config-driven.** Providers, the agent, enabled tools, and plugins are all declared in `dtcloud-code.toml`. No hardcoded models.
- **Multi-model & composable.** DeepSeek ships as a preset; any OpenAI-compatible endpoint is a config entry, not new code. Anthropic Claude has a dedicated crate (`provider-claude`) for the native Messages API.
- **Plugin-driven.** External tools run as subprocesses over stdio JSON-RPC (MCP-compatible). Built-in tools self-register via explicit arrays.
- **Zero-friction distribution.** Single static binary; `cargo build --release` produces a self-contained executable with no runtime dependencies.
- **Rust performance.** Memory-safe, zero-cost abstractions, async I/O with tokio, streaming SSE with back-pressure.
- **Two-model collaboration.** Planner + executor in separate sessions, prefix-cache-stable. Optional Goal Mode (`--goal`) persists checkpoints across turns/restarts in `~/.dtcloud-code/goals.db`, with an independent judge model that verifies stop conditions. `[goal].budget_tokens` caps cumulative spend per goal: soft wrap-up + handoff note + auto-pause on exhaustion (`--budget-reset` to resume).
- **Context compaction.** Auto-summarize when context fills, keeping user turns verbatim. Per-tool output truncation caps verbose tool output (`read_file` exempt, `bash` universal caps, `web_fetch` 150-line) + per-turn budget enforcement.
- **Permission & sandbox.** Per-call gate: deny > ask > allow > fallback. File-write confinement, forbidden reads, bash safety. **Dual-axis approval** (ZCode Auto Edit: edits auto-apply, commands still ask). **Runtime hot-swap** via `/mode` slash. **Per-agent identity** (`/agent`) switches full ruleset+prompt+model.
- **git-centric workflow.** Auto-commit after every write-tool call, `/undo`=`git reset`, `/diff`=`git diff`, `/changes`=`git log`. Optional `--worktree` isolation runs the agent in a throwaway branch.
- **Skills system.** `SKILL.md` with frontmatter, loaded from `~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`. `use_skill` tool + `/skill` slash menu. 6-stage expand protocol (`$ARGUMENTS[N]` / `$N` / `${CLAUDE_SESSION_ID}` / `${CLAUDE_SKILL_DIR}` / `` !`cmd` `` shell pre-injection). per-skill tool ACL whitelist.
- **TUI (Terminal UI).** ratatui-based rich terminal interface with **mouse support** (click tabs/panels/mode toggle), **syntax-highlighted code blocks** (syntect, 100+ languages), **collapsible file tree** (↑↓ navigate, Enter expand/collapse, @ search filter), **VS Code-style shortcut bar** (`Tab Mode · ^B Explorer · ^J Panel · ^O Changes · ^H Help · ^T Theme · ^V Paste`), **proper light/dark theme re-mapping** (Ctrl+T), bottom panel with real Terminal/Problems/Output data, Ctrl+K skill picker, Ctrl+O changes panel (Diff/Files/Log), file picker (`@file`), status bar with model/cwd/tokens/git branch, **prompt suggestions** (after a turn, the empty input shows a dimmed "likely next message" — `Tab` fills it in, typing dismisses it; `[chat].prompt_suggestions`, on by default), **multi-line drafts** (`Shift+Enter` / `Ctrl+Enter` newline, the input box grows with the draft) and **input history** (`↑`/`↓` browse submissions, draft preserved; persisted across sessions in `~/.dtcloud-code/input_history.json`, last 100).
- **Reasoning control.** `/effort [low|medium|high]` adjusts reasoning budget for DeepSeek-R1 / Claude thinking / OpenAI o-series. Streams `reasoning_content` side-channel for thinking models.
- **Next-step suggestions (desktop/webui).** After a turn settles with an empty input, the chat box shows a dimmed placeholder with the likely follow-up (local rules from the turn result — run tests after unverified edits, fix failed commands, resume cancelled work). `Tab` fills it in, typing dismisses it; suggestions are placeholder-only and never auto-send.
- **Plan/Build dual agent.** `/plan [task]` enters read-only plan mode with plan file drop to `.dtcloud-code/plans/`. `plan_exit` tool asks user to switch to build mode. Explore subagent allowed in plan mode.
- **Agent identity.** `/agent [name]` switches full ruleset+prompt+model in one command (build/plan/general/explore/compaction + custom agents from `.dtcloud-code/agents/*.md`).
- **Plugins.** `/plugin install|list|remove` manages MCP-based plugins from git repos. Plugin marketplace at `https://atomgit.com/atomgit_atomcode/atomcode-plugins-official`.
- **Background sessions.** `/bg [task]` spawns a background agent on its **own session** (decoupled from the foreground — runs concurrently, doesn't block the REPL or pollute the main conversation); `/bg list`, `/bg drop N` manage sessions.
- **Session management.** `/sessions` lists all sessions, `/resume <id>` restores a previous session. Auto-generated session titles on first exchange.
- **Multi-session concurrency.** Each runtime routes by session id through a `SessionManager` (one agent lock per session): serve serves concurrent browser tabs independently (`X-Session-Id` header + `POST /api/session/new`); feishu routes by `chat_id` (concurrent chats); the REPL runs `/bg` on fresh sessions. Different sessions' turns run in parallel; same-session turns serialize. `Agent::run` was not modified — the decoupling is pure lock granularity.
- **Edit History.** `/discard [path]` reverts a single file to HEAD. TUI Files view (Tab cycle) shows changed files with `d`/`a` keys for discard/accept.
- **Distill workflow.** `/distill [focus]` auto-extracts high-confidence patterns into reusable skills/commands. Optional auto-distill on session start.
- **ask_user tool.** Agent can prompt the user for clarification during execution with options or free-form input.
- **Self-verify.** After editing files, agent automatically runs build/check/compile commands to verify changes before declaring completion.
- **Cross-batch loop guard.** Detects a model emitting the same `(tool, arguments)` pair across many sequential LLM batches with no progress — the stuck-agent spam pattern. Hard cap (6 identical-key repeats) + soft cap (3 identical repeats) + intervening state-change resets.
- **Runaway detector.** Monitors streaming reasoning content for self-repetition loops; emits an error and breaks the stream to save tokens.
- **Hook system.** PreToolUse and PostToolUse hooks automate actions (format, lint, test, block sensitive files). Configured in `~/.dtcloud-code/hooks.json` (user-global) and `<project>/.dtcloud-code/hooks.json` (project-level, appended after global) — Claude Code–compatible format.
- **Token Efficient Mode.** bash output sanitization pipeline (ANSI/OSC strip, progress-bar fold, secret redaction, long-line compression) — never-worse guard keeps original if sanitization doesn't shrink.
- **Remote workspace.** `--remote ssh://[user@]host[:port]` proxies `bash` + 7 FileSystem tools over SSH (档A+B); reuses user's `~/.ssh/config`.
- **Project instructions.** Multi-layer `AGENTS.md` (global `~/.dtcloud-code/AGENTS.md` + workspace `AGENTS.md`→`CLAUDE.md`→`.dtcloud-code.md`), ecology-standard compatible (Codex/Cursor/Cline/ZCode/OpenCode).
- **Persistent memory.** SQLite + FTS5 BM25 retrieval, cross-session `remember`/`recall`/`forget` tools. Session history in `sessions.db`.
- **Vision support.** Auto-selects 国产 VL model (glm-4v / qwen-vl-plus / deepseek-vl2) when active model isn't vision-capable; `<vision-capability>` notice tells agent to dispatch a vision subagent.
- **DTCloud project initialization.** `dtcode new dtcloud <project-name>` creates a complete DTCloud project: auto-clones the DTCloud framework from Gitee, sets up Python venv + dependencies, generates `AGENTS.md` with DTCloud conventions, and creates a full addon module skeleton (`__manifest__.py`, models, views, security, tests, i18n, static assets). `dtcode init dtcloud` initializes DTCloud in the current directory.
- **Enterprise AI rules.** `~/.dtcloud-code/company-ai-rules/` is automatically loaded as a system prompt layer (Global → Enterprise AI → Workspace), providing enterprise-level AI coding conventions for DTCloud development.
- **Managed output.** Large tool outputs automatically saved to `~/.dtcloud-code/outputs/<session>/<call_id>.txt`; LLM sees only summary + path. Configurable via `[output].retention_threshold_bytes`. 对标 OpenCode V2 output bounding.
- **Registry versioning.** Monotonically-increasing registry version; tool calls rejected as stale when the registry changes between LLM request and execution (stale rejection — 对标 OpenCode V2).
- **Scoped registration.** `push_scope()`/`pop_scope()` for temporary tool registrations; tools registered within a scope are automatically removed when the scope is popped.
- **/loop command.** Repeat a task automatically (`/loop <prompt>`, max 100 iterations); `/loop stop` / `status` for control. 对标 AtomCode `/loop`.
- **/app command.** Display local network IP + QR code for mobile phone sync. 对标 AtomCode Mobile App Remote.
- **WeCom integration.** `dtcode wecom` subcommand receives WeCom group bot messages, processes through Agent, replies via webhook. Same SessionManager architecture as feishu.
- **Command palette (WebUI).** Ctrl+P opens a global command search with keyboard navigation.
- **Unified design tokens.** `packages/design-tokens/` provides shared CSS custom properties + Tailwind config + TUI RGB palette across all three surfaces (WebUI / Desktop / TUI).
- **DTCloud module development toolkit.** 4 specialized tools (`dtcloud_modules` / `dtcloud_scaffold` / `dtcloud_validate` / `dtcloud_server`) covering the complete module lifecycle: search reusable modules → generate skeleton (Python + XML + Controller + Vue3 + Flutter) → install/update/test → hot-reload dev server. `addons_ai/` directory separates AI-generated modules from official `addons/`.
- **PostgreSQL lifecycle.** Auto-detect, auto-install (apt/yum/brew), create database user + database. Database status injected into system prompt.
- **DTCloud-Plus frontend integration.** Optional Vue3 + Element Plus frontend framework support — `dtcloud_scaffold(generate_vue=true)` generates pages + API modules.
- **Flutter mobile API.** Optional Dart API client generation — `dtcloud_scaffold(generate_mobile_api=true)` generates API class + entity model.
- **dt_frame base support.** First-class support for [dt_frame](https://gitee.com/xingyun666666/dt_frame) (a Rust re-implementation of GoFrame plus the `dtadmin` admin console). Detected per workspace — not globally like DTCloud — because dt_frame business code lives inside a workspace checkout: conventions are injected into the system prompt, 3 built-in skills (`dtframe-module` / `dtframe-server` / `dtframe-setup`) carry the how-to, and 4 tools (`dtframe_modules` / `dtframe_scaffold` / `dtframe_validate` / `dtframe_server`) cover the module lifecycle. `dtcode init dtframe`, `dtcode new dtframe <name>` and `dtcode update dtframe` mirror the DTCloud commands.

## Quick Start

### Install

```bash
# Option A: Clone and run the installer (Linux / macOS)
git clone --depth 1 https://atomgit.com/zyfsz/dtcloud_code_agent.git
bash dtcloud_code_agent/install.sh

# Option B: Clone & Make
git clone https://atomgit.com/zyfsz/dtcloud_code_agent.git
cd dtcloud_code_agent
make install

# Option C: Manual build
cargo build --release
cp target/release/dtcode ~/.local/bin/
```

Prebuilt release artifacts are also available (no build required) — v0.10.1
shown; replace the tag for newer releases:

- **Desktop (Debian/Deepin)**: [DTCode_0.10.1_amd64.deb](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/DTCode_0.10.1_amd64.deb)
- **CLI (Linux)**: [dtcode-v0.10.1-x86_64-unknown-linux-gnu.tar.gz](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/dtcode-v0.10.1-x86_64-unknown-linux-gnu.tar.gz)
- **CLI (Windows)**: [dtcode-v0.10.1-x86_64-pc-windows-gnu.zip](https://atomgit.com/zyfsz/dtcloud_code_agent/releases/download/v0.10.1/dtcode-v0.10.1-x86_64-pc-windows-gnu.zip)
- All assets: [Releases](https://atomgit.com/zyfsz/dtcloud_code_agent/releases).

An installed `dtcode` silently checks for updates at startup and prompts to
upgrade (point `DTCODE_UPDATE_MANIFEST_URL` / `DTCODE_UPDATE_DOWNLOAD_BASE` at
a corporate mirror to override).

### Configure & Run

```bash
# Setup (creates dtcloud-code.toml)
dtcode setup

# Set your API key
export DEEPSEEK_API_KEY=sk-...

# AtomCode-style: just pass a prompt
dtcode "explain the main.rs file"

# Interactive chat
dtcode --chat

# Web frontend
dtcode serve
```

## Commands

| Command | Description |
|---------|-------------|
| `dtcode setup` | Interactive setup wizard (3-step: language + provider + confirm) |
| `dtcode "prompt"` | One-shot prompt execution (AtomCode-style, default with positional prompt) |
| `dtcode run "prompt"` | Explicit one-shot subcommand |
| `dtcode chat` / `dtcode --chat` | Interactive multi-turn conversation (TUI by default; `--simple` for line UI) |
| `dtcode serve` | Local web frontend (default: http://127.0.0.1:8787; SSE streaming + real agent wired) |
| `dtcode webui` | Local web frontend with one-time token auth + browser auto-open (default: 127.0.0.1:18787) |
| `dtcode init` | Analyze project and generate `AGENTS.md` conventions file |
| `dtcode init dtcloud` | Initialize DTCloud project in current directory (clone framework, Python env, generate AGENTS.md) |
| `dtcode init dtframe` | Wire up a dt_frame workspace: detect it and the Rust toolchain, generate `AGENTS.md` if missing, optionally clone the upstream reference |
| `dtcode new dtcloud <name>` | Create a complete DTCloud project with module skeleton |
| `dtcode new dtframe <name>` | Clone the dt_frame workspace into a new project directory |
| `dtcode plugin install <git-url>` / `list` / `remove <name>` | Manage MCP plugins |
| `dtcode login [--issuer atomgit]` / `logout` | OAuth Authorization Code login/logout |

## Headless / CI Integration

`dtcode run` supports structured output (mirroring the `claude -p --output-format json` /
`codex exec --json` ecosystem conventions):

```bash
# json: emits a single result object when done (stdout stays pure JSON;
# tracing logs are routed to stderr automatically)
dtcode run --output-format json "refactor foo() into an iterative loop"
#   → {"type":"result","subtype":"success","is_error":false,"result":"…",
#      "session_id":"…","usage":{…},"duration_ms":…,"tool_calls":…}

# stream-json: JSONL event stream (system/reasoning/text/tool_call/
# tool_result/turn_summary/done) followed by the result object; event
# shapes come from dtcloud_code_core::agent::StreamEvent
dtcode run --output-format stream-json "fix the failing test test_x"

# Session chaining: multi-turn headless runs (same store as
# `dtcode chat --resume <id>`, so headless ↔ interactive mixing works)
SID=$(dtcode run --output-format json "start a review" | jq -r '.session_id')
dtcode run --session "$SID" "continue"
# --continue auto-resumes the latest session (no id lookup needed);
# -o writes the final reply to a file
dtcode run --continue --output-format json "what was the conclusion?"
dtcode run --output-format json -o /tmp/review-result.md "draft release notes"
# read the task from stdin (`-` placeholder); --add-dir grants an extra
# writable dir under the workspace-write sandbox
git log -5 --oneline | dtcode run - --output-format json "summarize these commits"
dtcode run --add-dir /var/www/app --yolo "write the deploy script to /var/www/app/deploy.sh"
```

CI notes (aligned with open-source headless conventions):
- **Exit codes**: 0 on success; non-zero on agent errors; max-steps
  exhaustion exits **53** with result `subtype: "max_turns"`; Ctrl-C cancels
  exit 0 but the result object carries `subtype: "cancelled"`.
- **Empty-diff guard**: a zero exit code does not imply output. For steps that
  should change files, follow up with `git diff --quiet` to avoid the classic
  "green build that did nothing".
- **Pure stdout**: in json/stream-json modes tracing is routed to stderr, so
  stdout is directly `jq`-consumable.
- **--add-dir semantics**
- **No-runner local fallback**: `scripts/install-local-ci.sh` installs a
  systemd-user watcher that runs quality:quick automatically on new master
  commits (state in ~/.dtcloud-code/ci-watch/, isolated git worktree — your
  dev checkout is untouched). Stop with `systemctl --user disable --now dtcode-ci`.
- **ask_user non-interactive fallback**: in headless runs (stdin not a
  TTY) the `ask_user` tool never blocks on input — it resolves to
  `Unanswered` immediately (with a stderr note), so CI pipelines can't hang
  on a model question; interactive TTY behavior is unchanged.
- **--add-dir semantics**: extends only the workspace-write writable set,
  absolute paths required; under the default approval (untrusted) non-workspace
  writes are still denied by the gate (Ask fails closed) — pair with
  `--ask-for-approval on-request` (Auto Edit: edits auto-apply).
- **Compound shell commands need a prompt**: a command containing `&&`, `|` or
  `;` is never auto-approved — the gate escalates it to Ask regardless of
  `--ask-for-approval`, so a prefix allow-rule can't be bypassed by
  `cmd && evil`. In a non-interactive run (`dtcode run`, CI) there is no prompt
  to answer, so such a command is **rejected**. Split it into separate calls,
  or use `--yolo` (danger-full-access) when the whole run is trusted.

## Updating DTCloud

`dtcode update` keeps the DTCloud framework (and company-ai-rules) up to date.
Default: always pull the latest. Add `--check` to report current vs latest
(performs a refresh pull to compute the diff), `--strict` for CI,
`--pin <sha|tag>` to pin a version per project (writes `./dtcloud.lock`).

The tool **does not vendor** DTCloud — it `git pull`s into
`~/.dtcloud-code/dtcloud/` on your machine under the framework's own
LGPL-3 license. This repo stays MIT.

The dt_frame upstream reference (`~/.dtcloud-code/dtframe/`, used for lookup
and to speed up `dtcode new dtframe`) is managed the same way, but is **not**
part of the default update target — pass it explicitly: `dtcode update dtframe`.

### Common flags (combinable, all global)

| Flag | Description |
|------|-------------|
| `--model <ref>` | Switch model (provider name or `provider/model`) |
| `--max-steps <N>` | Limit tool-call rounds (0 = unlimited) |
| `--yolo` | Skip all approvals (= `--sandbox danger-full-access --ask-for-approval never`) |
| `--sandbox <mode>` | `read-only` | `workspace-write` | `danger-full-access` |
| `--ask-for-approval <policy>` | `untrusted` | `on-request` | `never` |
| `--planner` | Enable planner+executor two-model coordination |
| `--goal "objective"` / `--resume <id>` | Start/resume a Goal Mode task (persists across turns/restarts) |
| `--worktree` / `--worktree-discard` | Run in an isolated git worktree branched from HEAD |
| `--remote ssh://[user@]host[:port]` | Proxy `bash` + 7 FileSystem tools over SSH |
| `--simple` | Use line-based UI instead of TUI |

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
deny  = ["Bash(rm:*)", "Bash(git push:*)"]
allow = []
```

**验证闭环（默认开启）**：模型改完文件准备收尾时，系统会代跑验证命令并
自动修复——命令按工作区推断（`Cargo.toml` → `cargo check --workspace`；
`package.json` 含 `typecheck`/`check` 脚本 → 对应 `npm run`），失败回灌
输出驱动修复（默认最多 3 轮），通过后才收尾总结。自定义项通过
`dtcloud-code.toml` 的 `[verify]` 段配置（`enabled`/`max_rounds`/`timeout_secs`/`commands`）。

**/checkpoint（任务级恢复点）**：`/checkpoint new <摘要>` 打一个恢复点，
`/checkpoint list` 查看，`/checkpoint restore <id>` 回滚（丢弃其后提交，
跨多步，区别于 `/undo` 的单步回滚）。**/watch <命令>**：监听工作区文件
变更，去抖后自动执行命令（如 `/watch cargo test`），`/watch off` 停止。


Resolution order: **flag > `./dtcloud-code.toml` > `~/.dtcloud-code/config.toml` > built-in defaults**.

Optional `[agent]` section (controls truncation + subagent depth):

```toml
[agent]
max_steps = 0                  # 0 = unlimited
max_subagent_depth = 1         # 0 disable / 1 single layer / N nested
context_window = 128000        # 0 = use 32K defensive floor; truncates tool output per (ctx/8) char cap + (ctx/4) per-turn budget
```

## Architecture

```
crates/
├── core/                   # Provider/Tool traits, Session, Agent, Coordinator, Compaction, SessionManager (per-session pool), auth, memory, skills, bg_session, git_workflow, worktree, hook, loop_guard, truncate, distill, plan, goal, goal_judge, remote, vision
├── config/                 # TOML loading & resolution
├── provider-openai/        # OpenAI-compatible streaming impl (SSE)
├── provider-claude/        # Anthropic Messages API native impl (SSE)
├── tool-builtin/           # 32 built-in tools (read/write/edit/shell + ask_user/plan_exit/use_skill/todowrite/code_review/memory/...)
├── tool-codegraph/         # 12 code-intelligence tools (list_symbols/read_symbol/find_references/trace_*/file_deps/blast_radius/web_*/repo_map/lsp_query)
├── permission/             # Policy, Gate, Sandbox, Approver, BashSafety, modes (4 presets), identity (5 native agents), identity_file (custom agents)
├── plugin/                 # MCP client (stdio + streamable-http), ToolAdapter
└── cli/                    # main.rs, subcommands: setup/run/chat/serve/webui/plugin/login/logout/init + tui + webui
```

Dependency direction (acyclic): `cli → {core, plugin, config, permission} → {tool, provider}`. `provider-claude` is a sibling of `provider-openai`.

### Built-in Tools

44 built-in tools across two crates (32 in `tool-builtin` + 12 in `tool-codegraph`), plus `check_quota` registered at provider setup when quota is configured (45 at runtime):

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
| `apply_patch` | Apply unified diff patch (hunk locate + fuzzy match) | ❌ |
| `change_dir` | Switch agent working directory | ❌ |
| `open_file` | Open file/dir in OS default app (xdg-open/open/wslview) | ✅ |
| `auto_fix` | Run lint/typecheck → parse errors → iterate fixes | ❌ |
| `read_image` | Read image → base64 + metadata (vision models) | ✅ |
| `remember`/`recall`/`forget` | Persistent cross-session memory (SQLite + FTS5) | ❌/✅/❌ |
| `use_skill` | Invoke a named skill template | ✅ |
| `ask_user` | Ask user a question (render + resolve options) | ✅ |
| `plan_exit` | Plan mode: ask user to switch to build agent | ✅ |
| `todowrite` | Tree-structured todo tracking, persisted | ❌ |
| `code_review` | Review git diff with 3-priority framework | ✅ |
| `subagent` | Spawn child agent for subtask delegation | ❌ |
| `check_quota` | Read remaining token quota mid-conversation | ✅ |
| `dtcloud_modules` | Query DTCloud ERP module list | ✅ |
| `dtcloud_scaffold` | Generate DTCloud module skeleton (Python+XML+Vue3+Flutter) | ❌ |
| `dtcloud_validate` | Validate DTCloud module structure + conventions (runs `odoo-bin`) | ❌ |
| `dtcloud_server` | Manage DTCloud dev server (start/stop/restart) | ❌ |
| `dtframe_modules` | Inspect a dt_frame workspace: business modules and crates | ✅ |
| `dtframe_scaffold` | Generate a dtadmin business module (handler + snippets for the 4 existing files) | ❌ |
| `dtframe_validate` | Run cargo check / clippy / test / fmt on a dt_frame workspace | ❌ |
| `dtframe_server` | Manage the dtadmin dev server (own build dir, start/stop/restart) | ❌ |

**Code-graph + web tools** (`tool-codegraph`):

| Tool | Description | Read-only |
|------|-------------|-----------|
| `list_symbols` | List symbols in a file (tree-sitter AST; regex fallback for Java/C/C++) | ✅ |
| `read_symbol` | Read a single symbol's full source | ✅ |
| `find_references` | Find all references to a symbol | ✅ |
| `trace_callers` | Reverse call graph BFS | ✅ |
| `trace_callees` | Forward call graph BFS | ✅ |
| `trace_chain` | Shortest call chain between two symbols | ✅ |
| `file_deps` | File dependency graph (import/use analysis) | ✅ |
| `blast_radius` | Change impact analysis (transitive closure) | ✅ |
| `web_search` | Web search | ✅ |
| `web_fetch` | Fetch URL → Markdown | ✅ |
| `lsp_query` | LSP queries (definition/hover/references/call_hierarchy/diagnostic) | ✅ |
| `repo_map` | Repo structure map (tree-sitter AST + PageRank + token budget) | ✅ |
| `lsp_query` | LSP stdio client: definition/hover/references/call_hierarchy/diagnostic | ✅ |

### Slash Commands (in `chat`)

| Command | Description |
|---------|-------------|
| `/help`, `/h` | Show available commands |
| `/quit`, `/q` | Quit |
| `/clear` | Clear conversation history |
| `/compact` | Manually trigger context compaction |
| `/cost` | Show accumulated token statistics |
| `/context` | Show context stats |
| `/image <path>` | Read an image (metadata + base64) |
| `/mode [plan|build|auto|yolo]` | Runtime hot-swap sandbox+approval preset |
| `/agent [name]` | Switch native agent identity (build/plan/general/explore/compaction + custom) |
| `/effort [low|medium|high]` | reasoning effort control |
| `/model [ref]` | Switch model (provider name or `provider/model`) |
| `/plan [task]` / `/plan exit` | Enter/exit Plan mode (read-only + plan file drop) |
| `/skill [name] [args]` | Invoke skill (no args = list menu) |
| `/bg [task]` / `/bg list` / `/bg drop N` | Background session management |
| `/distill [focus]` | Auto-distill recent workflows into skill/command |
| `/undo` | git reset rollback (whole turn) |
| `/discard [path]` | Single-file rollback to HEAD |
| `/diff` `/changes` `/log` | git diff / log / changes view |
| `/add-dir <path>` | Add writable directory |
| `/plugin install <url>` / `list` / `remove <name>` | Manage plugins |
| `/webui` / `/webui stop` | Start/stop webui side-frontend inside TUI |
| `/loop <prompt>` / `stop` / `status` | Loop task execution (max 100 iterations) |
| `/app` | Display local network IP + QR code for mobile sync |
| `/usage` | Per-model token usage summary |
| `/sessions` | List all saved sessions with AI titles |
| `/resume <id>` | Resume a previous session |
| `/new` | Start a fresh session |

### Permission Rules

Rules follow the pattern `Tool(specifier)`:
- `Bash(go test:*)` — allow any command starting with `go test`
- `Edit(docs/**)` — allow edits under the `docs/` directory
- `Bash(rm:*)` — deny dangerous commands

Priority: `deny > ask > allow > fallback`. Read-only tools default to `Allow`.

### MCP Plugins

```toml
[[plugins]]
name    = "example"
command = "plugin-example"
type    = "stdio"              # or "http" with url = "..."
trusted_read_only_tools = ["echo", "wordcount"]
```

**Prompt-cache breakpoints (Anthropic).** Claude-kind providers inject `cache_control: ephemeral` breakpoints at three stable boundaries — the system prompt, the last tool (tools only ever grow), and the last message — so the stable prefix stays cached across turns (1.25× write, 0.1× read). Proxy that rejects the field? Set `[providers.<name>.extra] disable_cache_control = true`.

The CLI connects configured stdio and streamable-HTTP MCP servers at startup, performs the MCP handshake, discovers tools with `tools/list`, and registers live adapters. Failed servers are skipped with a clear startup warning. Tools surface as `mcp__<server>__<tool>`. `${VAR}` / `${VAR:-default}` are expanded in command/args/env/url/headers.

**Idle cache warming (Anthropic).** With `[agent] cache_warming = true` (default off) the agent touches the cached prefix every 4 minutes while idle after a turn — a same-prefix `max_tokens=1` request that costs ~0.1x read price per touch (vs 1.25x full rewrite after the 5-minute TTL lapses). Stops after ~32 idle minutes or the moment a new turn starts; skipped when extended thinking is on.

**Code Mode (experimental).** With `[codemode].enabled = true` the model can write JavaScript that orchestrates whitelisted read-only tools (`tools.read_file(args)`, …) inside a QuickJS sandbox: batch reads, filter and aggregate in code, collapse N round-trips into one. No fs/network/timers; every nested call is permission-checked; memory/deadline/output caps enforced.

**Project-level MCP JSON.** The first of `.dtcloud-code/mcp.json` / `opencode.json` / `mcp.json` in the project directory is picked up and merged by server name: same-named servers from TOML layers are overridden by the project JSON (project wins over global), new names are appended. A `url`-only entry is inferred as `http` transport; `"inheritParentEnv": true` opts in to parent-env inheritance.

**On-demand disclosure.** When there are many MCP tools, their schemas are no longer injected into every LLM round. Instead they fold into a lightweight catalog behind the built-in `mcp_tools` tool (`search` / `enable`); only enabled tools join subsequent requests' tool lists (calls to disabled tools get a guidance error). Controlled by the `[mcp]` section:

```toml
[mcp]
on_demand = "auto"          # auto (default, fold above threshold) | always | off
disclosure_threshold = 15   # fold when total MCP tools exceed this (auto mode)
startup_timeout_seconds = 10  # overall connect deadline; slow servers keep connecting in the background and attach to the catalog (auto/always) or are skipped with a warning (off)
```

### MCP Server (outbound)

`dtcode mcp serve` uses MCP in the other direction: the tool surface is exposed as a **stdio MCP server** to upstream hosts (Claude Desktop / Cursor / any MCP client). Only **read-only** tools (28 builtin/codegraph tools: code search, AST queries, repo_map, …) are exposed by default — write tools require an explicit opt-in.

Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "dtcode": {
      "command": "dtcode",
      "args": ["mcp", "serve"]
    }
  }
}
```

Permission posture: read-only by default (same restricted posture as daemon automations) — write tools are absent from `tools/list` and rejected on `tools/call`. To opt in:

```toml
[mcp]
server_allow_write = true   # default false: read-only surface only
```

Behavior: each `tools/call` has a 50s hard timeout; results over 12KB are spilled to a temp file (`dtcode-mcp/`) and the response carries the path plus a preview, so host context is not flooded; logs always go to stderr (stdout is the protocol channel).

## Roadmap

See [ROADMAP.md](./ROADMAP.md) for the full plan based on gap analysis with 7 reference agents (AtomCode/OpenCode/MiMo-Code/Qwen-Code/Aider/Codex v3/Plandex).

| Phase | Priority | Description | Status |
|-------|----------|-------------|--------|
| Phase 1 | 🔴 P0 | Code graph tools (8) + Web tools (2) | ✅ |
| Phase 2 | 🔴 P0 | Session persistence, search_replace, auto_fix | ✅ |
| Phase 3 | 🟡 P1 | Skills, project instructions, memory, multi-provider | ✅ |
| Phase 4 | 🟢 P2 | Background sessions, bash background, wizard, plugin install | ✅ |
| Phase 5 | 🔵 | SSE streaming serve, `/bg` chat wiring, memory BM25, planner+executor | ✅ |
| Phase 6a | 🔵 | Plan/Build TUI switch, `@file`, `todowrite`, `/undo` | ✅ |
| Phase 6b/6c | 🔵 | LSP integration, subagent, SQLite persistence, repo_map | ✅ |
| Phase 7-28 | — | Multi-provider (Claude/Ollama), `/effort`, vision auto-select, nested subagent, git-centric workflow, worktree isolation, bash arity, Token Efficient Mode, dual-axis approval, runtime `/mode` switch, Goal Mode + judge, `/distill`, auto-distill, Plan/Build dual agent, ask_user, Edit History discard, LSP diagnostic, per-agent identity, agent-as-config file, Hook engine, cross-batch loop guard, Skill expand protocol, Skill frontmatter+namespace, per-skill tool ACL, reasoning_content streaming, agent self-verify, `/skill` menu UI, tool output truncation | ✅ |

## Web UI

DTCloud Code Agent 附带一个基于 **Preact + Vite + Tailwind CSS** 的 Web 界面（SPA），支持对话、工具调用、Streaming SSE 实时响应。

### 启动方式

**方式一：TUI 内启动**
```
/webui              # 启动 web UI（默认 http://127.0.0.1:18787）
/webui stop         # 停止 web UI
```

**方式二：独立 CLI 子命令**
```bash
dtcode webui                    # 默认 http://127.0.0.1:18787
dtcode webui --addr 0.0.0.0:8787  # 自定义地址
```

### 认证流程

1. 服务端生成一次性 UUID token
2. 自动打开浏览器：`http://127.0.0.1:18787/?token=<uuid>`
3. 后端验证 token → 设置 HttpOnly cookie → 重定向到 `/`
4. 后续请求凭 cookie 自动认证
5. `/webui stop` 清除 token 并停止服务器

### 开发模式

设置环境变量 `DTCODE_WEBUI_DEV=http://localhost:5173` 可将所有 webui 请求重定向到 Vite dev server（热重载）：

```bash
DTCODE_WEBUI_DEV=http://localhost:5173 dtcode webui
```

### 技术栈

| 层 | 技术 |
|----|------|
| 前端框架 | Preact 10.x |
| 构建工具 | Vite 6.x |
| 样式 | Tailwind CSS 3.x |
| Markdown | marked + DOMPurify |
| 后端框架 | Axum (Rust) |
| 静态资源 | rust-embed 编译时嵌入 |
| 端口 | 18787（TUI 内嵌）/ 8787（独立 serve） |

### 构建

前端 SPA 在 `webui/` 目录下，`build.rs` 在编译 Rust 时自动执行：

```bash
cd webui/
npm install
npm run build     # 输出到 webui/dist/
```

`rust-embed` 在编译时将 `dist/` 目录嵌入二进制，运行时无需额外文件。

## Development

```bash
cargo check --workspace    # type-check all crates
cargo test --workspace     # run tests
cargo build --release      # release binary (7MB)
cargo clippy --workspace   # lint
npm run smoke:tui          # TUI smoke (Windows only): real terminal I/O against a mock model
```

**Windows 开发环境要求**：Rust 单测中的 hook/skills 相关用例依赖真实
`bash`（不是 WindowsApps 的 WSL 存根）——需要 **Git Bash 在 PATH** 中
（通常为 `C:\Program Files\Git\usr\bin` 或 `d:\Program Files\Git\usr\bin`）。
缺失时 `cargo test` 会出现一批 `bash: program not found` 类失败，属环境
问题而非代码问题。

End-to-end tests live in `e2e/` (`npm run test:e2e`, Playwright). The
screenshot baselines (`e2e/*-snapshots/`) are generated on Linux only —
visual regression tests are expected to run in CI / on Linux; on other
platforms the screenshot comparisons do not match the checked-in
baselines.

The TUI smoke (`npm run smoke:tui`, Windows only) drives the real `dtcode`
binary in a pseudo-console and in a legacy console — injected keys, the
screen text, approval overlays, and a full autopilot turn against a mock
model. Run it after changing key handling, input/overlay rendering, or
anything under `scripts/tui-smoke/`: unit tests use hand-built events and
cannot catch doubled keys, swallowed spaces or a garbled screen. Scenarios
and assertions live in `SCENARIOS` in `scripts/tui-smoke.mjs`; see
`scripts/tui-smoke/README.md`.

## Quota Tracking (optional)

Configure rolling-hour / weekly token budgets for each model and let the
agent self-monitor consumption.

`dtcloud-code.toml`:

```toml
[quota.claude-3-5-sonnet]
window = "rolling"           # rolling | natural_hour | natural_week
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000

[quota.gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
```

Every LLM call is appended to `~/.dtcloud-code/usage.jsonl`.

- `/usage` (slash command) — print remaining budget for the current
  session and all configured models.
- `check_quota` (tool, model-callable) — the model calls this itself to
  decide when to wrap up, drop detail, or compress context.

Unconfigured models: zero overhead, no logs written.

## Smart Model Selection (optional)

DTCloud Code Agent can automatically pick the best model per task, fall back to alternatives on failure, and continuously calibrate model capabilities — all without manual `/model` switching.

### One-line enable

```bash
dtcode config   # → "一键开关" → 全开（需 ≥2 providers configured）
```

Or edit `dtcloud-code.toml`:

```toml
[capabilities]
router_enabled = true           # 能力漏斗：按 vision/tool/difficulty 选模型
calibration_enabled = true      # 每 20 turns 自动校准能力卡

[fallback]
enabled = true                  # 失败自动降级到备选
circuit_threshold = 3           # 连续失败 3 次熔断
circuit_cooldown_secs = 60      # 熔断冷却（429 带 Retry-After 时动态延长）
```

### How it works

**Three-step funnel** picks the model per turn:

1. **Capability gate** (hard filter): "user sent an image" → only vision-capable models; "200K context" → only long-context models.
2. **Strength scoring**: refactor → models with `Refactor` strength ranked higher.
3. **Difficulty tier**: `git commit` → trivial (flash); "重构整个系统" → hard (reasoner/kimi).

**Fallback chain**: if the primary fails (after the provider's own 3-retry), it switches to the next provider. Transient errors (rate limit / network / quota window) **never** pollute the capability card — only real capability errors (ContextTooLong, ModalityNotSupported) do.

### Commands

| Command | Description |
|---------|-------------|
| `dtcode config` | Interactive: manage models, route preview, calibration report, one-switch |
| `dtcode models` | List all preset capability cards (table) |
| `dtcode models glm-4` | Query a single model's full capability card |
| `dtcode models --json` | JSON output for scripts/CI |
| `dtcode doctor` | Health check (switches / candidates / overrides / logs / consistency) |

### Scenario examples

| Input | Selected model | Why |
|-------|---------------|-----|
| `git commit 并 push` | glm-4-flash | trivial tier + cheapest |
| `重构整个认证模块` | deepseek-reasoner / kimi | hard tier + Refactor strength |
| (image attached) `/tmp/error.png` | glm-4v / claude | vision hard gate |
| long session (150K tokens) | 256K-context model | long_context gate |

### Paste images in REPL

In `dtcode chat`, paste a local image path in your message — it's auto-detected and routed to a vision model:

```
> 描述这张报错截图 /tmp/error.png
📎 检测到 1 张图片，切换 vision 路径
```

### Self-evolving capability cards

- **Runtime calibration**: every 20 turns, reads `capability_log.jsonl` → recalibrates reliability/context_window/capability bits → writes `preset_overrides.json`.
- **Upgrade probe**: every 100 turns, re-probes capability bits that were flipped to `false` (detects vendor model upgrades, e.g. glm-4 suddenly supports vision).
- **Remote override**: `dtcode config` → "更新 preset 能力卡" → pull from a URL to hot-update without code changes.
- **Persistent circuit breaker**: breaker state persists across restarts (`provider_health.json`) — a 5-hour rate-limit window isn't forgotten on restart.

All features are **off by default** (backward compatible). Single-provider setups are unaffected.

## License

MIT
