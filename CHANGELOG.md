# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased] — 2026-07-17

### Concurrency: per-session agent pool (cross-session concurrent turns)

Eliminated the global `Arc<Mutex<Agent>>` that serialized whole turns across all sessions in every runtime. A new `core::session_manager::SessionManager` hands out one `Arc<Mutex<Agent>>` per session id — different sessions now run turns **concurrently** while each session still serializes internally. **`Agent::run(&mut self)` was not modified at all** — the decoupling came from lock granularity, not a state-model rewrite.

- **P1 core pool** (`core::session_manager`): `SessionManager` + `AgentFactory`; `get_or_create` (double-checked, dedup-on-insert), `create_new`, `evict`/`delete`, idle-LRU capacity guard. Build+revive run on `spawn_blocking`.
- **P2 serve**: `AppState` → `SessionManager`; `X-Session-Id` header protocol (missing→400, build-failure→500); `POST /api/session/new`; per-session turn/cancel registry (replaces global `CURRENT_TURN`). SPA threads `session_id` (header + localStorage + 「新建会话」 button, key-remount); inline HTML updated.
- **P3 feishu**: routes by Feishu `chat_id` (cross-chat concurrent). Fixed a latent `FeishuEvent::parse` bug — real Feishu payloads encode `message.content` as a JSON string (old parser only read object form).
- **P4 chat REPL**: `/bg`, `/distill`, auto-distill now run on a **fresh session** — decoupled from the foreground (no longer blocks the REPL, no longer pollutes the main conversation). `/clear` clears in place (preserves `/mode`/`/agent`/`/model`); `/resume` switches foreground; Ctrl-C uses a shared mutable cancel-token slot refreshed each loop iteration (works across session switches).

### `/compact` unfreeze

Split compaction into three phases so the slow LLM summarize runs **without** the agent lock: `plan_and_archive` (locked) → `summarize_folded` (lock-free) → `apply_plan` (locked). Capture-and-replay preserves any messages appended by concurrent writers during the summarize window — no data loss.

### Async I/O sweep

Converted blocking `std::fs` / `std::process::Command` in tool `execute` paths to `tokio::fs` / `spawn_blocking` / `tokio::process` (apply_patch, read_image, todowrite, memory_tools (SQLite via spawn_blocking), dtcloud_server/validate/scaffold, repo_map). 154+104 built-in/codegraph tests green.

### Fixes

- `POST /api/session/new` now returns 500 (not 200) on failure.
- webui `useSession` auto-retries the initial session create (local server self-heal) instead of stranding `sessionId=null`.
- feishu `FeishuEvent::parse` JSON-string content decoding (see P3).

### Verified

`cargo test --workspace` fully green (core 437, permission 164, tool-builtin 154, tool-codegraph 104, lsp 45, memory 16, cli + integration). Manual items (multi-session concurrency, Ctrl-C across switches) noted in `docs/REMAINING_TECH_DEBT.md`.

## [0.2.1] — 2026-07-15

### DTCloud Module Development Toolkit

Complete DTCloud module development toolchain — from project scaffolding to validation, hot-reload server, and multi-platform code generation.

#### New Tools (27 built-in tools total)

- **`dtcloud_modules`** — Query available DTCloud modules for reuse (list / detail / models / search by keyword)
- **`dtcloud_scaffold`** — Generate complete module skeleton in one call:
  - Backend: `__manifest__.py`, models, views (tree/form/search), security (access + groups), controllers (JSON-RPC CRUD), tests
  - Optional Vue3 frontend (DTCloud-Plus): API module + ProTable page
  - Optional Flutter mobile: Dart API client + entity model
  - Automatic `_rec_name`, `active` field, exception imports, manifest data registration
- **`dtcloud_validate`** — Install / update / test modules via `odoo-bin` with automatic venv + addons-path + database handling, manifest syntax pre-check, 300s timeout protection, server status awareness
- **`dtcloud_server`** — Manage persistent dev server with `--dev=reload,qweb,xml` hot-reload (start / stop / restart / status / logs)

#### Agent Core Improvements

- **`reject_tool` extraction** — Eliminated 3 duplicate tool-rejection code blocks (~60 lines)
- **`auto_mode` self-evaluation fix** — Parse model YES/NO response (was ignored, looped until max_steps)
- **Webhook client reuse** — `OnceCell<reqwest::Client>` replaces per-call construction
- **`should_verify` DTCloud-aware** — Editing `addons_ai/` files triggers `dtcloud_validate(update)` nudge instead of generic build command
- **`should_verify` keyword fix** — Removed overly broad `"failed"` / `"error:"` matching that caused false verify triggers

#### DTCloud Framework Integration

- **Framework detection** — `detect_dtcloud()` + `build_dtcloud_context()` injects framework path, venv path, addons_ai path, database status, module reuse table, 9-step development workflow into system prompt
- **`addons_ai/` directory** — AI-generated modules separated from official `addons/`, loaded via `--addons-path=addons,addons_ai`
- **PostgreSQL lifecycle** — `detect_database()` + `ensure_database()` + auto-install (apt/yum/brew) + user/database creation + `database_info()` injection
- **DTCloud-Plus frontend** — `detect_dtcloud_plus()` + `clone_dtcloud_plus()` + Vue3/Element Plus development conventions injection
- **Controller/API conventions** — Complete JSON-RPC controller template, URL naming (`/api/<module>/<model>/<action>`), auth modes, error handling, Vue/Flutter client patterns

#### Bug Fixes

- `--goal` CLI parameter conflict panic (global vs subcommand same name)
- UTF-8 byte truncation panics ×6 (compaction summary, auto_fix output, chat_send message/result truncation)
- `task_create` `.unwrap()` panic on empty providers
- `ChatPanel.vue` interval leak on unmount (timer + doneChecker)
- `session_store` schema migration: `ALTER TABLE` batch atomicity bug (second column never added)
- `session_store` TOCTOU race: `append_message` seq query + insert merged to single transaction
- `session_store` connection reuse: `OnceLock<Mutex<Connection>>` replaces per-call `Connection::open`

#### UI Redesigns

- **TUI** — Title bar + sidebar (wide screen) + chat + bottom status bar, semantic color system
- **Desktop** — VS Code-style layout: activity bar + collapsible sidebar + editor + resizable AI panel + bottom panel tabs
- **Design tokens** — Complete CSS variable system (4-layer backgrounds, role colors, spacing, shadows, radii) for dark/light themes

#### Documentation

- **AGENTS.md** (87 → 1120 lines): DTCloud vs Odoo differences, model/field/view/security/test/controller conventions, field widget table, action types, onchange patterns, read_group, venv management, complete development workflow
- **Odoo 18 source verification** — All feature annotations verified against DTCloud 18 source code (not Odoo 19 assumptions)

### Stats

- 11 crates, ~60,000 lines Rust + TypeScript/Vue/Dart
- 27 built-in tools (4 DTCloud-specific)
- AGENTS.md: 1120 lines of verified DTCloud development conventions

## [0.2.0] — 2026-07-11

### DTCloud Project Initialization

- **New `dtcloud` module** (`core/src/dtcloud.rs`, 730 lines, 17 tests): DTCloud project detection, framework cloning from Gitee, Python venv setup + dependency installation, enterprise AI rules loading.
- **New CLI subcommand `dtcode new dtcloud <name>`**: Creates a complete DTCloud project with module skeleton (`__manifest__.py`, models, views, security, tests, i18n, static assets).
- **Enhanced `dtcode init dtcloud`**: Interactive 3-step wizard to initialize DTCloud environment in the current directory.
- **Enterprise AI rules auto-loading**: `~/.dtcloud-code/company-ai-rules/` is automatically loaded as a system prompt layer (Global → Enterprise AI → Workspace), providing enterprise-level AI coding conventions from `https://gitee.com/open_product/company-ai-rules.git`.

## [0.2.0] — 2026-07-01

### Code Quality

- Clippy warnings reduced from ~40 to **0** across all 8 crates.
- 535 clippy::pedantic warnings auto-fixed (format! inlining, let…else, field_reassign_with_default, redundant closures).
- `cargo fmt --all` applied to entire codebase (71 files, 2000+ lines reformatted).
- 3 rustdoc HTML warnings eliminated.
- 33 lines of dead code removed (`parse_response`, `Event::Tick`, `ChatEntry::Tool`).
- Case-insensitive file extension comparisons across all `.md` file loaders (fixes potential macOS bugs).

### Reliability

- **All production `unwrap()` calls eliminated** — 100+ locations replaced with `?` error propagation (LSP JSON-RPC serialization, child process IO, serde deserialization).
- `Cargo.lock` tracked for reproducible builds.
- `/clear` slash command properly implemented (session reset with system prompt preserved).

### Performance

- Synchronous `std::fs` → `tokio::fs` in async contexts (external editor, message archiving).
- 3 Regex sets cached with `once_cell::sync::Lazy` (JS import parsing, DDG HTML parsing).

### Architecture

- `agent.rs` split: 620→576 lines, 3 utility functions extracted to `agent_utils.rs`.
- `chat.rs` split: 592→550 lines, `edit_with_external_editor` extracted to `commands/editor.rs`.
- `skills.rs` refactored: IO (file reading) separated from parsing (YAML frontmatter), enabling unit testing.

### Test Coverage

- Tests increased from 47 to **173** (+126 new tests, 268% increase).
- New test modules covering 20+ modules across all crates.
- Pure functions in `agent_utils`, `editor`, `message`, `session`, `tool`, `provider`, `slash_command`, `bg_session`, `memory`, `skills`, `compaction`, `coordinator`, `policy`, `error`.
- Registry tests for `tool-codegraph` (11 tools) and `tool-builtin` (19 tools).
- Integration-style tests for `session_store` (SQLite round-trips), `undo` (multi-step chain), `approver` (session grants).

### CI

- GitHub Actions CI workflow: fmt check → clippy → build → test → release build.

### Stats

- 8 crates, ~14,700 lines Rust, 30 built-in tools (19 native + 11 codegraph), 9 CLI subcommands.
- Release binary ~11 MB, zero runtime dependencies.
- 173 unit tests, 0 clippy warnings, 0 doc warnings.

## [0.1.0] — 2026-06-29

### Phase 1 — Code Graph + Web Tools (P0)

- **8 code-graph tools**: `list_symbols`, `read_symbol`, `find_references`, `trace_callers`, `trace_callees`, `trace_chain`, `file_deps`, `blast_radius` — regex/text symbol matching, call-graph BFS, impact analysis. (Note: `repo_map`, added later, is the first real tree-sitter AST usage.)
- **2 web tools**: `web_search` (SearXNG/DuckDuckGo), `web_fetch` (HTTP→Markdown).
- New crate: `crates/tool-codegraph/`.

### Phase 2 — Session Persistence + search_replace + auto_fix (P0)

- Session persistence: `~/.dtcloud-code/sessions/<hash>/<id>.jsonl`, append per turn.
- Slash commands: `/resume`, `/undo`, `/clear`, `/compact`, `/cost`, `/session`.
- `search_replace`: multi-file batch replace with regex + capture groups.
- `change_dir`: switch agent working directory.
- `auto_fix`: lint/typecheck → parse errors → iterative fix loop.

### Phase 3 — Skills + Project Instructions + Memory + Multi-Provider (P1)

- Skills system: `SKILL.md` + YAML frontmatter, `use_skill` tool, `~/.dtcloud-code/skills/` + `.dtcloud-code/skills/`.
- Project instructions: `.dtcloud-code.md` injected into system prompt.
- Persistent memory: `remember`/`recall`/`forget` tools, `~/.dtcloud-code/memory/`.
- Provider presets: DeepSeek, GLM, Qwen, Claude, Ollama, SiliconFlow built-in.

### Phase 4 — Background Sessions + Bash Background + Wizard + Plugin Install (P2)

- Background session manager: `BgManager` (16 slots), tokio task spawn.
- First-run wizard: 3-step (language → provider preset → confirm), idempotent, cwd read-only fallback.
- Plugin install: `dtcloud-code plugin install|list|remove` CLI + `/plugin` slash. Git clone → surface skills/commands/MCP.

### Low-Value Gap Closure (#12–#17)

- **#14 Daemon mode**: `serve` wired to real Agent (`/api/chat` runs agent, `/api/tools` lists tools).
- **#17 Bash background**: `run_in_background=true` → detached spawn (setsid) + `~/.dtcloud-code/bg/<pid>.log`.
- **#16 First-run wizard**: 3-step interactive, idempotent skip, read-only cwd fallback to `~/.dtcloud-code/config.toml`.
- **#15 Plugin install**: `dtcloud-code plugin install|list|remove` + `/plugin` slash in chat.
- **#12 OAuth login**: `dtcloud-code login/logout`, Authorization Code flow (local callback server + browser + token exchange), `~/.dtcloud-code/auth.json` (chmod 600).
- **#13 Image/VL**: `read_image` tool (base64 + metadata + PNG/JPEG dimension parsing), TUI Ctrl+V clipboard paste (xclip/wl-paste/pbpaste), `/image <path>` slash.

### Phase 5 — Experience Polish (🔵)

- **5.1 SSE streaming serve**: `POST /api/chat/stream` returns `text/event-stream` with `text`/`tool_call`/`tool_result`/`done`/`error` events. Frontend JS rewritten for incremental display.
- **5.2 `/bg` chat wiring**: `/bg <prompt>`, `/bg list`, `/bg drop <N>` slash commands in chat loop. Completion notifications flushed before each prompt.
- **5.3 Memory BM25**: `recall` search upgraded from linear substring to BM25 scoring (K1=1.2, B=0.75, top-5, key boost 2x). Empty query → recent-k by mtime.
- **5.4 Coordinator `--planner`**: `dtcloud-code run --planner` enables two-model coordination (planner → plan → executor). Separate sessions, prefix-cache-stable.

### Quality

- All build warnings zeroed (unused imports, dead_code allow on TUI variants).
- README expanded: 9 CLI subcommands, 24 built-in tools table, slash commands table, Phase 5 roadmap.
- ROADMAP updated: Phase 1–4 + all 17 gaps marked ✅; Phase 5 section with design notes.
- Unit tests: 20+ across core, tool-builtin, cli (auth, bash, plugin_install, login, read_image, memory BM25).
- E2E smoke tests: setup wizard (4 paths), plugin install (6 paths).

### Stats

- 9 crates, ~9400 lines Rust, 25 built-in tools, 9 CLI subcommands.
- Release binary ~7 MB, zero runtime dependencies.
