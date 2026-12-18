# Changelog

All notable changes to this project will be documented in this file.

## [Unreleased]

## [0.11.0] - 2026-12-18

### ACP server endpoint (`dtcode acp`) and desktop multi-session work

- **ACP server** (`crates/cli/src/commands/acp_serve/`, batch14 RFC S1–S4): new
  `dtcode acp` NDJSON JSON-RPC 2.0 session surface for ACP hosts. `initialize` /
  `session/new` / `session/prompt` / `session/update` stream text/thought chunk
  merging and tool-card state transitions; `session/request_permission` offers
  one-shot `allow_once` / `reject_once` with fail-closed timeout/disconnect;
  cancel-safe line framing with EOF convergence, malformed-input parse errors and
  mid-turn prompt busy rejection; S4 lifecycle adds `session/load` / `resume` /
  `list` / `delete`, `set_model`, `set_mode` (`plan` / `build`, hot-rebuilding
  permission gate and file/network sandboxes) and `set_config_option` with model
  `configOptions` select. ACP sessions carry an `acp-` id prefix and list/load/
  delete only touch ACP-owned sessions in the shared `sessions.db`.
- **Desktop multi-session**: per-session parallel turns with explicit cancel,
  chat events routed by session id, per-session event buffering/replay and
  settled-state cache, dual-pane conversations with three switchable layouts,
  session status badges, session-scoped worktree isolation (create/release from
  the session menu, orphan worktree pruning, relative-path tools resolve against
  the session workspace root), conversation-first three-column layout and session
  thread switching.

### Context tools, platform fixes and hardening

- **Context/tools**: `/recall` pulls archived messages back from compaction;
  context-window backfill; background jobs are reported on exit without being
  killed; file tools and bash resolve relative paths against the session
  workspace root; base tools are registered only when their base is detected;
  built-in skills are surfaced in WebUI `/api/skills` and the skills panel.
- **Security/hardening**: project trust now binds path + content and covers
  project skills; search tools reject filesystem-root scope; MCP argv secrets are
  no longer expanded from the environment; Windows bash command lines use exact
  MSVC CRT escaping and preserve non-ASCII UTF-8 arguments; atomic writes honor
  umask and preserve existing file modes; TUI blocking shellouts move off the
  event loop and streaming redraw is throttled; full Windows quality gate fixes
  (cfg gates, cargo-deny argument detection, `GetComputerNameExW` hostname
  fallback, Git Bash resolution over the WSL launcher, `auto_fix` sharing that
  resolver, deterministic webui timing tests) and protocol schema/i18n/packaging
  gate hardening.

### dt_frame base support — the second first-class base after DTCloud

dt_frame is a Rust re-implementation of GoFrame plus the `dtadmin` admin console; its
business code lives inside a workspace checkout (`crates/dtadmin`), so unlike DTCloud's
global managed clone everything here keys on the **current workspace**.

- **Runtime** (`crates/core/src/dtframe/`): workspace detection (root manifest `package
  = "dtframe-error"` remap, `crates/dtadmin/src/app.rs`, or `Cargo.lock` package names),
  system-prompt context with the must-know conventions, post-edit verify hints that call
  out the compile-time-embedded `static/*` and the seed-only-on-empty-db `sql/init*.sql`
  traps, business-module/crate index, and a business-module scaffolding generator.
- **Skills**: `dtframe-module` (the how-to: one new file + four insertions), `dtframe-server`
  (dev server, when to restart), `dtframe-setup` (toolchain, workspace, optional local DBs).
  None of them set `allowed-tools` — that whitelist would block the very tools they instruct.
- **Tools**: `dtframe_modules`, `dtframe_scaffold` (writes only the new handler file plus a
  snippet pack for the four existing files), `dtframe_validate` (cargo check/clippy/test/fmt
  with a timeout, never sharing the dev server's `target-ui` build dir), `dtframe_server`
  (dev server with cross-platform process handling — the DTCloud one is POSIX-only).
  Registered unconditionally like the DTCloud four; tool count 28 → 32.
- **CLI**: `dtcode init dtframe` (detect workspace + toolchain, generate `AGENTS.md` if
  missing — backup before `--force` overwrite, optional upstream reference clone, optional
  first module), `dtcode new dtframe <name>` (clone the workspace as the project, borrowing
  objects from the reference with `--reference-if-able`), `dtcode update dtframe`
  (managed reference; not part of the default update target).
- **Desktop**: `DtFramePanel` (workspace/toolchain/reference status, create module, module
  list + detail) backed by five new Tauri commands sharing the core generator.
- **Docs/fixes**: README (both languages) skill and tool tables; stale tool counts corrected
  (27/39 → 32/44) and `dtcloud_validate`'s read-only marker fixed; "not installed" hints of
  managed components now point at each component's own init command.
- **Scoped base tools**: the CLI assembly (`provider_setup`) now registers the 8
  DTCloud/dt_frame tools only when their base is detected (`dtcloud::detect_dtcloud` /
  `dtframe::current_workspace` — same source as the prompt injection), so sessions
  outside both bases no longer carry their schemas on every request. The Desktop app
  keeps full registration (its registry is built once at startup and survives project
  switches).
- **Built-in skills visible in the WebUI**: `/api/skills` now lists the compile-time
  embedded skills (name + description + `builtin` marker); the WebUI skills panel shows
  them with a Built-in badge instead of only scanning on-disk skill dirs.

- **Follow-ups**: dt_frame upstream fixed the misplaced post-marker tables (its `3557fd9`),
  and the scaffold snippet comments now avoid the marker word — dt_frame splits its init SQL
  at the marker's first occurrence, so text before the marker containing it would shift the
  split point (caught by dt_frame's new invariant test).

## [0.10.1] - 2026-12-06

### Security fix for the embedded WebUI + Linux process-check fix

Patch release cut so the self-update channel ships the dompurify fix; the
`0.10.0` archives (built 2026-11-20) predate it and `0.10.0` is not activated
on the update channel.

- **Security**: `dompurify` bumped to **3.5.1** in the WebUI/desktop SPA
  (GHSA-hrxw-jjj6-2g2j, high — `SAFE_FOR_TEMPLATES` bypass;
  GHSA-qm7q-q8h9-jg8q, medium). The `dtcode` binary embeds the SPA
  (rust-embed), so updating the CLI is what delivers this fix.
- **Fixed (Linux)**: `pid_alive` no longer misdetects out-of-range PIDs as
  alive — the external `kill` received a `u32` truncated to a negative
  `pid_t` and `kill(-1, 0)` succeeded against the whole process group, so
  stale dt_frame server state was never cleaned up.
- **Fixed**: three full-gate false reds on loaded machines (e2e queue fixture
  race, desktop test async timeout, daemon webServer timeout headroom).
- **Hardening**: Rust tests no longer read/write the real `~/.dtcloud-code`
  (session DB, provider health, TUI state, tool artifacts are isolated; the
  `test-db-isolation` dev-dependency feature keeps downstream-crate tests off
  the real DB); the ts-rs binding-export tests no longer race with
  cwd-changing unit tests; e2e runs its daemon on an isolated IPC socket (no
  longer stops a user's running daemon) and `npm run test:e2e` pre-builds
  `dtcode` so compilation no longer hides inside the Playwright web-server
  timeout.

## [0.10.0] - 2026-11-19

### Chat interaction, agent extensibility, and quality hardening

- **Regenerate last turn in place** (three surfaces, one semantic): the
  server rewinds to the last persisted user row, deletes every later
  assistant/tool row in a single SQLite transaction (`rewind_last_turn`
  also upserts the `pending_turns` snapshot, reusing seq from U+1), and
  reruns the same input without creating a new user row, bubble, or
  session. `POST /api/chat/regenerate`, Tauri `chat_regenerate`, and
  `ChatTransport.regenerate` share one `dispatchStream` path in
  `useChatCore`; failed-turn retry now uses the same rollback instead of
  appending a duplicate user message, and the entry point only hangs off
  the last assistant bubble. Cross-end stale memory is rebuilt from the
  database after the flush barrier.
- **Multi-attachment input**: image picker, drag-drop, and clipboard
  paste (4 MiB per image, 4 per message) merged into data URLs on send,
  with 40px thumbnails, a `live region` announcing add/remove counts,
  and queue previews that show `[图片]` instead of inlining the base64
  payload. Drafts remain editable while the stream is disconnected.
- **Streaming rendering**: streaming Markdown is now throttled (100ms)
  and the final render is handed to `MessageBubble`, removing per-delta
  parse/sanitize work and the source-flash reflow; auto-scroll follows
  new output without animation and honors `prefers-reduced-motion`, and
  new user messages re-anchor the viewport.
- **Session discovery**: the WebUI session list filters by title,
  restore point, and model with an explicit empty state; `Ctrl+Shift+F`
  focuses search and `Esc` clears the query without collapsing the
  panel (and without triggering the global sidebar toggle).
- **TUI chat history**: mouse wheel / PgUp / PgDn scrollback clamped to
  the previous frame's max offset, with streaming rows advancing the
  offset so the reading position does not drift; the status bar shows
  the jump-to-tail shortcut, and `Esc` now requires a double press
  within 2s to exit so IME cancellation does not end the session.
- **Custom agents**: declarative `.dtcloud-code/agents/*.md` definitions
  (frontmatter + system prompt) unified into a core protocol — global
  and project layers with workspace-trust gating (untrusted repos cannot
  inject subagent prompts), per-agent model override and tool
  allowlists, fail-closed plan mode (only fully read-only declarations
  pass), and explicit rejection of `cross_process` custom agents.
  `GET /api/agents` exposes the merged roster.
- **Telemetry**: optional OpenTelemetry metrics export behind a
  `[telemetry]` config section, disabled by default.
- **Protocol single-sourcing**: `StreamEvent`, `TurnSummary`,
  `TurnCommand`, and `TurnStatus` are generated from Rust with ts-rs
  (committed under `types/generated/`, zero wire change), deleting the
  hand-synced unions in WebUI and Desktop; a `check-protocol-schema`
  gate fails on drift, `useChatCore` gained a `never` exhaustiveness
  guard, and previously silent drops (`phase`, `failover`/`routed`) are
  now parsed or warned.
- **Performance batch**: TUI render passes reuse entry fingerprints and
  materialize only the visible window; streaming text deltas coalesce
  before repaint; the sidebar file tree caches flattened results; SSE
  frame parsing scans incrementally instead of rescanning the buffer;
  tool output capture appends in place with a single-pass index; chat
  persistence appends rows instead of rewriting the session; Windows
  sandbox uses a dedicated TEMP with remembered tagging and terminates
  child process trees on timeout/cancel; memory injection and other
  blocking IO moved to `spawn_blocking`.
- **Dependencies**: rusqlite 0.41.1 (RUSTSEC-2026-0459 bundled SQLite
  CVE-2026-119375); duplicate dependency convergence with `toml_edit`
  0.22 unified in desktop; `desktop/src-tauri/Cargo.lock` re-synced.
- **Persistence fix**: the process-global session batcher drain was
  spawned on the first tokio runtime that enqueued a write, so it died
  with that runtime and later writes were silently dropped (flaky
  `serve_routes` persistence). The drain loop now runs on a dedicated
  process-lifetime runtime, and route tests flush the barrier before
  counting rows.
- **CI & release**: one toolchain source and gate entry across
  workflows, a weekly full check, a corrected `cargo-deny` chrono
  advisory ignore, an LSP e2e guard that probes real rust-analyzer
  availability, and self-update manifest URLs moved to
  `releases/download` (raw/domain links are not anonymously readable);
  `target-windows/` cross-compile output ignored.
- **Bundle budgets** updated from measurements as the chat input area
  and session list grew (chat chunk 48 KiB, entry 275 KiB, total
  512 KiB), each with the dated rationale recorded in
  `scripts/check-bundle-budget.mjs`.

## [0.9.0] - 2026-11-07

### Headless & ecosystem batch: structured output, plugin market, gateway probing

- **Headless structured output** (benchmarked against the five-CLI headless
  survey — Claude Code / Codex / Gemini / Copilot / OpenCode): `dtcode run
  --output-format json` (single result object on stdout: result/session_id/
  is_error/usage/rounds/tool_calls/duration_ms; tracing auto-routed to
  stderr so stdout stays `jq`-pure) and `--output-format stream-json` (JSONL
  live events reusing `StreamEvent` serde shapes, `system/init` first line).
  Exit-code contract: 0 success / non-zero agent error / **53** on
  `--max-steps` exhaustion (`subtype=max_turns`) / 0 on cancel with
  `subtype=cancelled`. `-o <file>` writes the final reply (half-written
  output preserved on failure). `-` prompt placeholder reads the task from
  stdin. Coordinator paths (`--planner`/`--goal`) supported via new
  `StreamEvent::Phase` segmentation (result text = execute-phase deltas
  only). Session chaining: `--session <id>` (restores history incl.
  tool_calls) and `--continue` (latest session for the project), sharing
  sessions.db with `chat --resume`; the coordinator path (`--planner`)
  supports it too — planner and executor share one session (history
  restored first, then appended in run order, producing a
  task→plan→execution transcript); `--goal` excepted (orthogonal
  checkpoint persistence).
- **run persistence fix**: one-shot `run` never flushed the session
  batcher (tick flush loses the race against process exit) — headless
  sessions were recorded empty and `--session`/`--continue` resumed
  nothing. `run` now calls `batcher::flush_barrier()` before saving the
  last-session pointer.
- **`--add-dir`** (repeatable, absolute paths only): extends the
  workspace-write writable set, sharing the `/add-dir` extras pipeline;
  under default untrusted approval non-workspace writes still fail closed.
- **ask_user non-interactive fallback**: with non-TTY stdin (CI) the tool
  resolves to `Unanswered` immediately instead of blocking forever on the
  open-but-silent runner stdin (the Copilot `--no-ask-user` trap);
  interactive TTY behavior unchanged.
- **Plugin market** (mechanism ported from DeepSeek Harness
  `ctx.pluginMarket`): configurable `[plugin_market].index_url` returns a
  `{version, plugins:[…]}` catalog; `dtcode plugin market [--refresh]`
  browses it (installed/official markers, 1h TTL cache keyed by source),
  `dtcode plugin install <name>` resolves names case-insensitively and
  still installs via the existing git-clone pipeline (index = discovery
  only, no supply-chain surface added). Config-loader merge gained the
  `plugin_market` section rule — new config sections must also update the
  merge function or user settings are silently dropped.
- **Gateway tier probing** (DT-AI-Free): the gateway now routes by device
  tier (explorer→singularity); the static fallback list only served the
  lowest tier. `core::gateway_probe` concurrently verifies known models
  with `max_tokens=1` requests (200 verified / 403,503 denied), caches
  results for 24h per base URL, and rebuilds the `models` list (default
  model always first, denied entries dropped, verified appended). Wired
  into serve/daemon assembly and the desktop model panel (three surfaces
  consistent); one-shot CLI skips probing to avoid cold-start latency.
- **CI guardrails**: AtomGit Actions workflow (`.gitcode/workflows/
  quality-quick.yml`, validate-API-checked) runs quality:quick on
  master push/MR; a local fallback watcher (`scripts/install-local-ci.sh`)
  runs quality:quick on new master commits in an isolated git worktree via
  systemd-user service while platform runners are unavailable. Playwright
  `expect` timeout raised 5s→10s (loaded-machine e2e flakiness root fix).

### Benchmark Batch 6: resilience, truncation nudge, MCP OAuth & workspace trust (6.1–6.5)

- **MCP OAuth** (6.1): core `mcp_oauth` client (issuer discovery via RFC 9728
  401 hint + well-knowns, PKCE(S256) authorization-code exchange, refresh,
  DCR dynamic registration) + credential store (`~/.dtcloud-code/
  mcp-credentials.json`, atomic write, 0600 unix, expiry skew) +
  `CredentialTokenSource` adapter (per-call disk read so multi-process
  login/logout takes effect immediately, serialized refresh, auto-refresh on
  expiry) + `HttpTransport` bearer support with exactly-one refresh-and-retry
  on 401 (wiremock-covered). New CLI: `dtcode mcp login <server>` / `status` /
  `logout <server>`; http servers with credentials send OAuth bearers, others
  stay anonymous/static-header.
- **Output truncation detection + corrective nudge** (6.2, benchmarked against
  Pi #10799 print-mode truncation detection / OpenHands #17864 corrective
  nudge — no peer ships full auto-continue): new `Chunk::OutputTruncated`
  signal normalized across providers (OpenAI `finish_reason=length`, Anthropic
  `stop_reason=max_tokens`, streaming and collected `complete()`); the agent
  loop keeps the partial text, injects a non-persisted `[SYSTEM: ...]`
  user-role nudge ("continue from the cut, don't repeat"), and retries at
  most twice — the third truncation appends a visible tail note instead of
  looping. Message assembly is append-only (prompt-cache friendly).
- **Workspace trust model** (6.3): new `config::trust` — fail-closed trust
  gating now wired: project-level MCP servers are dropped (falling back to
  user-layer entries) and project hooks are not loaded when the workspace is
  untrusted, with a one-shot notice; `[workspace].trusted_paths` + new CLI
  `dtcode workspace trust [path]` / `list`.
- **Token-endpoint error hardening**: token-endpoint failures surface only
  the HTTP status and the standard `error` short code — response bodies are
  never embedded in error text (OAuth error bodies can echo code/token
  fragments; the shared redaction heuristic's length thresholds cannot cover
  every real key shape, e.g. short `sk-live-…` tails).
- **sessions.db corruption self-recovery** (6.4, benchmarked against Codex 0.161 SQLite
  corruption detection #49701 / gemini-cli atomic state persistence #29499):
  opening the session store now runs `PRAGMA integrity_check`; a corrupt database
  (plus `-wal`/`-shm` sidecars) is renamed to `sessions.db.corrupt-<unix_ts>` —
  never overwritten, same-second collisions get `-<n>` suffixes — before a fresh
  store is rebuilt via `init_db()`, with a one-shot `tracing::warn!`. Hard I/O
  failures (busy/cantopen) still surface as errors instead of being
  "recovered" away. Idempotent: re-opening an already-backed-up corrupt file
  does not stack backups.
- **Side-effect fail-fast in the tool loop** (6.5, benchmarked against MiMo v0.1.15
  serial gating): when a side-effecting tool (`read_only() == false`, e.g. bash /
  write family / subagent) actually executes and fails, later side-effecting calls
  in the same turn are skipped with a synthetic rejection naming the failed tool
  and its error digest — no more blind chain-spinning on inconsistent state.
  Read-only calls still run for diagnosis. Pre-execution denials (permission
  gate, file/network sandbox, guardian, stale registry, file-lock conflict,
  tool-not-found, unparseable args) never arm the skip — state is untouched and
  each later call keeps its own gate decision. Skip state is scoped to one
  `handle_tool_calls` invocation and cannot leak across turns. 4 new dispatch
  regression tests.

### Fix: desktop model switching takes effect immediately + persist hygiene

- **Immediate effect** (root cause): `switch_model` used to only write
  config.toml and emit an event — the provider instance cached in
  `AppState` was never rebuilt, so **the UI showed the new model while
  chats kept hitting the old one**. It now rebuilds provider/registry
  after persisting (session kept; the very next message uses the new
  model), and fail-fast validates the target provider before writing
  (picking a keyless template reports the reason instead of persisting
  a half-switched state).
- **Write-back via the user file layer**: new `config::load_user_layer`
  (reads only ~/.dtcloud-code/config.toml — no env-probed entries, no
  injected free channel); switch_model now does load → modify → save on
  that base, so **the plaintext DeepSeek key and the injected DT-AI-Free
  entry no longer leak into config.toml on every switch**. Explicitly
  switching to the free channel persists a sanitized entry (extra
  cleared; device identity is injected at assembly time).
- set_model_config strips the built-in free channel when saving the list
  (runtime-injected, never persisted).
- Desktop ensure_initialized/build_agent_components now route through the
  canonical `provider_config_from_entry` (the 9th scattered assembly
  site; also fixes model_alias/compat being silently dropped); the two
  duplicated inline builders are merged.
- Known limitation: when the switch target is an env-probed provider
  (e.g. deepseek-chat) with a specific model, the model-level choice is
  not persisted (falls back to that provider's default after restart) —
  env entries are never persisted by design; provider-level switches are
  unaffected.

### Official Account follow-to-activate (Batch 5, ported from dtcloud_work_buddy)

Quota activation loop for the free channel: scan the QR code, follow the
Official Account, bind your WeChat identity to this device, and unlock a
higher daily quota. v1 covers the follow-binding chain only (QR + activation
polling); profile form and redeem codes wait for feedback (see
docs/plans/official_account_batch5.md).

- **Device identity**: `~/.dtcloud-code/device-id` (UUID, generated once and
  persisted) + device name (config `device_name` > hostname fallback,
  uniformly prefixed with `dc_` so the gateway admin console identifies
  DTCloud devices at a glance). Independent from work_buddy (each product
  gets its own device quota).
- **Provider header passthrough**: requests on the built-in free channel
  automatically carry `x-device-id` / `x-device-name` — via a new canonical
  conversion entry `core::provider::provider_config_from_entry` that
  consolidates the 8 previously scattered ProviderEntry→ProviderConfig
  assembly sites (incl. `/model` hot-switch and desktop direct calls), so the
  device headers can never drift on one path; the desktop lightweight client
  (completion/review) attaches headers by channel name itself.
- **Core activation client** (`core/src/activation.rs`): gateway
  `GET /v1/qrcode`, `GET /v1/activation` + QR SVG rendering (qrcode 0.14,
  inlined as frontend data URLs), all fields defaulted for legacy gateways;
  5 unit tests (three DTO shapes / URL joining / SVG smoke).
- **Three front ends**: serve `GET /api/gateway/{qrcode,activation}` (session
  auth, 401 covered by a protocol test); desktop Tauri commands
  `fetch_gateway_{qrcode,activation}`; shared-ui `OfficialAccountSection`
  (transport-injected, wired into the WebUI settings panel and the Desktop
  settings·model tab; unactivated → QR code, activated → quota card; 3s
  silent-retry polling; zh/en copy; 5 component tests).

### Built-in free channel DT-AI-Free (ported from dtcloud_work_buddy)

Zero-config out of the box: the gateway `https://free-gateway.zyfdtsite.com/v1`
(OpenAI-compatible, **no Authorization check, device-based quota**) is
injected as an always-present provider — **no API key needed at all**.

- New `crates/config/src/free_gateway.rs`: three-tier gateway URL resolution
  (`DTCODE_FREE_GATEWAY_URL` env > `free_gateway_url` config > official
  default); preset models `GLM-4.7-Flash` / `glm-5.3` (static whitelist
  snapshot); a placeholder key passes the provider layer's non-empty check
  (the gateway doesn't validate it).
- Injection semantics match work_buddy: always appended, skipped when a
  same-name entry exists, in-memory only in `load()`/`load_or_auto()` —
  **never written back to disk**.
- Fresh installs (no config, no env key) default to DT-AI-Free; users with
  their own providers keep their default model, and the free channel joins
  the FallbackProvider chain as a universal backup.
- Fixed a regression introduced during the port: `load_or_auto`'s
  "providers non-empty" check now excludes the built-in channel — otherwise
  a user with `DEEPSEEK_API_KEY` but no config.toml would get the free
  channel returned early and the env auto-detection would never run.
- Differences from work_buddy: the override env is `DTCODE_FREE_GATEWAY_URL`;
  no startup `/v1/models` refresh in v1 (later batch).

### Fix: checkpoint metadata append race + test isolation

- Production: `create_checkpoint` now appends the whole line (newline
  included) in a single `write_all` — `writeln!` may issue multiple
  writes, and concurrent sessions interleaving appends can splice two
  JSON lines into a corrupted one.
- Test isolation: checkpoint tests inject a per-test temp metadata path
  via a thread-local (same injection pattern as session_store's
  `effective_db_path`); they no longer touch the real
  `~/.dtcloud-code/checkpoints.jsonl`, which also removes the parallel
  append race that intermittently failed `create_list_restore_roundtrip`
  and `restore_rejects_unknown_and_foreign_ids` together.

### Parallel tool execution (Batch 4, see docs/plans/parallel_tool_dispatch_batch4.md)

Consecutive read-only tool calls in a single model response now execute
concurrently (parity with Codex/Claude Code parallel tool calls) — the
5-10 tool exploration bursts (read_file/grep/codegraph) no longer add up
linearly. Write tools, bash and interactive tools (ask_user/use_skill/
subagent/browser_tool/plan_exit) keep their fully sequential semantics.

- New `parallel_safe()` on the Tool trait: opt-in (default false), decoupled
  from the permission-axis `read_only` — ask_user & co. are read-only yet
  must stay sequential. 21 read-only tools opted in this round: read_file,
  ls, glob, grep, read_image, check_quota, recall, code_review,
  dtcloud_modules + the 12 codegraph read tools (incl. web_fetch/web_search).
- Dispatch reworked into three phases: pre_admit (sequential admission) →
  join_all concurrent execution → finalize in original call order. Session
  messages and stream events keep the exact serial order; the three front
  ends update in place by call id, protocol unchanged.
- Approval serialization: a new `approval_lock` on Agent keeps interactive
  approvals from overlapping when an ask-mode batch runs in parallel
  (TUI modal / serve approval requests).
- Cancellation semantics unchanged: cancelling mid-batch returns
  `Err(Cancelled)` and is never recorded as a tool error.
- 6 regression tests: concurrency proof (overlap counting, not timing
  asserts), non-parallel batch breaking, message ordering, cancellation,
  approval serialization, read_only-without-opt-in protection.

## [Unreleased]

### Declarative custom agents (`.dtcloud-code/agents/*.md`)

- **User-declared agent types** (the `.claude/agents` equivalent, unifying the
  desktop-only convention into core): drop `*.md` files into
  `~/.dtcloud-code/agents/` (global) or `<cwd>/.dtcloud-code/agents/`
  (project). Optional frontmatter: `description`, `model` (child model
  override on the same provider), `tools` (comma-separated whitelist enforced
  through the existing skill-ACL path, re-applied at every user-message
  boundary); the body is the sub-agent's system prompt (wrapped with project
  instructions for AGENTS.md/rules consistency).
- **Trust gating**: project-level declarations are excluded in untrusted
  workspaces (fail-closed, same model as project hooks.json) — an untrusted
  repo cannot inject sub-agent system prompts.
- **Resolution order**: declaration → builtin roles (general/explore/scout/
  reviewer/tester/architect) → general fallback; an unknown-role fallback now
  lists the available custom agents so the model can self-correct. Custom
  agents are inline-only this release (cross_process + custom name fails
  explicitly instead of silently running the wrong prompt). Plan mode admits
  a declared agent only when its declared tools are all read-only in the
  registry.
- **Surfaces**: `subagent` tool schema `role` is now a free string; serve
  gained `GET /api/agents` (builtin roles + declarations, mirroring
  `/api/skills`).

### OpenTelemetry metrics (opt-in, `[telemetry]`)

- **Metrics export for enterprise deployments** (the Gemini CLI / Claude Code
  OTEL pattern): `dtcode.token.usage` (by provider/model/kind), `dtcode.tool.calls`
  (by tool/outcome incl. permission rejections), `dtcode.tool.duration`,
  `dtcode.turn.duration`, `dtcode.turn.count` (by outcome success|error|cancelled).
- **Dual sinks, both off by default**: OTLP http-proto (`[telemetry].otlp_endpoint`,
  reqwest blocking client + rustls — no tonic/prost-gRPC in the tree) and a local
  JSONL audit stream (`[telemetry].jsonl` → `~/.dtcloud-code/telemetry.jsonl`,
  0o600). Emission points: provider usage chunks, unified tool finalize/reject
  landing points, tool execution timing, turn end (incl. failures/cancellations).
- **Telemetry never affects the main flow** (existing schema_metrics principle):
  init/export failures degrade silently to no-op; not initialized → all emission
  calls are zero-cost.
- Init funnels through `ensure_providers_or_guide` (all CLI entries incl. serve/
  daemon); flush barriers sit beside the batcher flush points (run/coordinator/
  serve graceful shutdown). `dtcode doctor` gained an advisory telemetry line.
- **New crate dependencies** (first additions since qrcode/syntect; +~2-3 MiB
  release binary for an opt-in feature): `opentelemetry` / `opentelemetry_sdk` /
  `opentelemetry-otlp` 0.33 (features: metrics, http-proto, reqwest-blocking-
  client, reqwest-rustls — gRPC/tonic deliberately excluded).

### Protocol schema single-sourcing (ts-rs)

- **TS protocol types are now generated from Rust** (`ts-rs` 12, serde-compat):
  `StreamEvent` / `TurnSummary` / `TurnCommand` / `TurnStatus` in
  `crates/core/src/agent/types.rs` derive `TS` and export to
  `packages/shared-ui/src/types/generated/` (the single wire-format source;
  serde `tag/content/rename` attributes map 1:1). `ChatStreamEvent` in
  shared-ui is now an alias of the generated union — the three hand-mirrored
  TS unions (shared-ui / webui / desktop) are gone.
- **Drift fixed**: the Rust `phase` variant (coordinator plan/execute marker)
  was missing from every TS union and silently dropped by all three parsers;
  webui `parseSseEvent` dropped `failover`/`routed` before they ever reached
  the canonical union. All three now pass them through; `phase` additionally
  reaches desktop shared-daemon mode via a new `AttachEvent::Phase` arm
  (`daemon_client::parse_frame` + `attach_event_payload`).
- **Unknown events are no longer silent**: `useChatCore`'s switch is now a
  compile-time exhaustive guard (new `StreamEvent` variants fail the TS build
  until wired); unknown wire event types log a `console.warn` in the parsers
  instead of being dropped quietly.
- **Gate**: `scripts/check-protocol-schema.mjs` (wired into quality-gate
  quick/full) regenerates bindings and fails on any uncommitted drift in
  `packages/shared-ui/src/types/generated/`. u64 wire integers map to TS
  `number` via `.cargo/config.toml` (`TS_RS_LARGE_INT`).
- Out of scope (tracked for a later batch): serve REST ad-hoc `json!`
  endpoint DTOs, Tauri command bindings via tauri-specta.

## [0.8.0 — 2026-09-03]

### Fix: lsp diagnostic reported false "clean" while not ready (live-verified)

A real agent session (DeepSeek + rust-analyzer) showed RA's cold-start cargo
check takes 10+s; the fixed 300ms retry window saw empty pull and empty push
cache and misreported "not computed yet" as "file is clean". Now a
readiness-aware poll (500ms interval, 15s cap): return as soon as pull/push is
non-empty; only report clean when the URI has received a push (possibly empty)
and pull stays empty; on timeout return a not-ready hint (retry or use bash)
instead of a false clean. Live-verified: the agent correctly reported the
injected L13 type error (expected i32, found &str).

### lsp_query gains `diagnostic` (schedule C3)

`textDocument/diagnostic` (LSP 3.17 pull model) — the agent can pull diagnostics
(severity/line/source/message) straight from the language server after editing,
instead of shelling out to cargo check. Servers without pull support get a clear
fallback hint; `documentSymbol` turned out to be already implemented (ROADMAP
wording corrected). Client capabilities now advertise diagnostic support.


### New tool: `ast_search` (schedule C2)

Structural code search via tree-sitter Query (S-expressions) — the ast-grep-style
"search code by pattern" half the original ast_grep P0 item never got: e.g.
`(call_expression function: (identifier) @callee)` finds every call with the callee
captured. Rust/Python/JS/TS/Go; extension filter, limit (max 200), cross-language
pattern validation.

### Fix: TaskWatcher dropped events on Windows (root cause)

The inbox watcher only accepted Create events, but an atomic rename on Windows is
reported as **Modify(Rename)** — the event was filtered out and cross-process
subagents timed out (previous "flakiness" was racing the .tmp intermediate file).
Now accepts Create+Modify, only .json finals, deduped per path (write-once).


### Tooling: codegraph goes tree-sitter (schedule C1)

`list_symbols`/`read_symbol`/`find_references`/`trace_callers`/`trace_callees`/`trace_chain`
upgraded from regex/line-text matching to tree-sitter AST extraction (new shared
`ast.rs`: grammar registry, symbol definitions, identifier references, function
ranges, call sites) — fake symbols/calls inside comments and string literals no
longer produce false hits; grammar-less languages (Java/C/C++) fall back to regex.
`blast_radius` is import/file-dependency based and unaffected.
Fulfills the ROADMAP doc-debt note: README wording now matches the (AST) reality.

## [0.7.0] — 2026-09-02

### Security

- **browser tool SSRF gap**: URL validation only blocked literal intranet addresses; hostnames resolving to intranet IPs slipped through. `validate_url_ssrf` moved into `core::ssrf` (literal + full DNS resolution checks), shared by browser and web_fetch/web_http
- **apply_patch Windows sandbox escape**: absolute-path check used `is_absolute()`, which is false for drive-less `/etc/passwd` on Windows — a `+++ b//etc/passwd` header could smuggle past the sandbox. Now `has_root()`
- **permission sandbox wrongly denied writes on Windows**: canonicalize yields `\?\`-prefixed paths that never match lexically-normalized ones; new-file writes inside the workspace were rejected. Unified via `strip_verbatim`
- **h2 advisory**: 0.4.15 → 0.4.19 (RUSTSEC-2026-0258)

### Features: cross-end parity (B2)

- **serve turn resume**: `GET /api/chat/pending` / `POST /api/chat/resume`; the resume note is consolidated into `session_store::resume_note` shared by REPL /resume, serve and desktop; WebUI shows a resume banner on session load
- **/checkpoint over serve**: create/list/rollback endpoints (rollback requires explicit confirm); WebUI `/checkpoint` local command
- **/watch over serve**: extracted `core::watch` (fully cancellable via CancellationToken), serve start/status/stop endpoints (last 20 runs), WebUI `/watch` command; CLI now reuses core
- **`[verify]` TOML section**: `verify.enabled/max_rounds/timeout_secs/commands` exposed in `dtcloud-code.toml`
- **/skill is cancellable**: Esc/Ctrl-C wiring moved into `run_turn_with_ui`, shared with normal input

### Fixes

- **task event loss race**: inbox event files now written atomically (temp+rename); watcher skips empty reads — Create events no longer race half-written files
- **desktop useChat passes through pendingTurn/resumePendingTurn** (caught by typecheck; vitest does not type-check)
- **async callers of plugin_install / DTCloud env setup now wrap their sync git clone / fs / subprocess work in spawn_blocking**

### Engineering

- **giant-file splits**: session_store (980 lines) → schema/persistence/query; provider_fallback and capabilities data types extracted into types submodules; public APIs unchanged
- **e2e coverage**: pending-turn resume flow, /checkpoint, /watch, SSE interruption recovery, offline reconnect, desktop Git panel (+7 cases); WCAG test waits for theme transitions to settle
- **Windows full-gate cleanup**: `quality:full` runs green on Windows for the first time; fixed platform-assuming tests (bash /tmp, MSYS pwd, /bin/sh, path separators) and two genuine flakes (temp-dir nanosecond collisions, axe sampling mid-transition colors)
- **lint enforcement**: `no-console`/`no-explicit-any` promoted to error across all three frontends; unused-i18n-key detection added to the quality gate
- **desktop Cargo.lock refresh**: browser-tool deps (tokio-tungstenite etc.) were never locked in the desktop workspace

### 功能：desktop「打开项目」切换真正的项目根（2026-08-09）

此前资源管理器的「打开项目」只改前端文件树的显示根，AI agent 沙箱/工具调用仍锚定在应用启动目录。现新增 `set_project_path` Tauri 命令：校验目录后切换进程工作目录（agent 沙箱 / chat / solo / `#` 上下文引用均惰性读 `current_dir()`，下一条消息起自动锚定新项目），FileExplorer 接线并在切换成功时 toast 提示（中英 i18n）；CommandPalette 每次打开重新取项目根（消除缓存根在切换后过时）。+2 后端单测（错误路径）

### 修复：TUI 提问后永久卡「思考中」（2026-08-08，第三轮）

- **provider 等响应头无超时（根因）**：reqwest 只有 `connect_timeout(10s)`，TCP 连上但服务器不发响应头（半开连接/挂起的反代/网关）时 `send()` 永久挂起。`send_with_retries` 现给等响应头套 120s 超时（走重试退避，耗尽返回 `Timeout` typed error），错误响应读 body 套 30s 超时。+2 单测
- **bash `timeout_seconds` 无上限**：模型可传任意大值把工具挂住，现钳制 max 600s 并在结果注记生效值。+3 单测
- **TUI turn 期间无法取消（放大器）**：raw mode 下 Ctrl-C 变普通按键被丢弃、无任何 cancel 触发者，卡住只能杀进程。现 turn 期间 **Esc / Ctrl-C 取消当前 turn**（changes 面板打开时 Esc 保留关面板语义；审批模态不抢事件）；`Agent::reset_cancel_token` 解决粘性 token 跨 turn 复用。遗留见 `docs/REMAINING_TECH_DEBT.md` §7（SSE keepalive 重置 idle 超时、等响应头阶段取消非即时等）

### 优化轮：依赖清理 / 前端体验 / TUI 重构 / 测试隔离（2026-08-08，第二轮）

清账 `docs/REMAINING_TECH_DEBT.md` §5/§6 中的低风险项与小改进：

**Rust 清理**：

- **`once_cell` → `std::sync::LazyLock`**：全 workspace `Lazy` 用法统一替换，tool-codegraph / tool-builtin / permission 三个 crate 去掉 once_cell 依赖（core 保留 4 处 `OnceCell` 非 Lazy 用法）
- **`base64_encode` 下沉 core**：provider-openai / provider-claude 的重复实现收敛为 `core::util::base64_encode`（附 RFC 4648 向量单测）
- **`auto_fix.rs` 静态正则**改 `LazyLock` 懒初始化，不再每次调用重编译
- **`web_search.rs` 误杀修复**：DuckDuckGo 跳转过滤从 `url.contains("ddg")` 改为只匹配 host（+1 回归测试，URL 路径含 "ddg" 的合法结果不再被过滤）
- **`plugin/transport/stdio.rs` slot 泄漏**：MCP 超时/断连清 pending 从 `try_lock`（失败即永久泄漏）改 `lock().await`

**TUI 重构**：`run_tui` 1396 行巨型函数拆分——`run.rs` 剩 34 行纯编排，新增 `tui/app/runtime.rs`（`TuiRuntime` 状态 struct + 主事件循环）与 `tui/app/commands.rs`（slash 命令 handler），对外签名与行为不变

**测试隔离（session_store）**：测试不再读写真实用户库 `~/.dtcloud-code/sessions.db`——`with_db` 在 `cfg(test)` 下走 `effective_db_path()` 注入点（线程局部 per-test TempDir + 跨线程共享临时库 fallback，不碰进程全局 env），schema 初始化抽 `init_db()` 生产/测试共用；生产行为逐字节不变

**webui**：Ctrl+T 绑定切换主题（命令面板已标注但漏接）；SessionList 用 Page Visibility API，标签页后台时暂停 10s 轮询；面板标题九层三元改 `PANEL_TITLES` 查表

**desktop**：

- `xterm` / `xterm-addon-fit` 改名 `@xterm/xterm` / `@xterm/addon-fit`（旧包 deprecated），vite manualChunks 同步
- Monaco 补全 300ms 防抖 + 光标前后范围取值替代 `getValue()` 全量拷贝
- `terminal_resize` 空 IPC 删除（终端后端是管道非 PTY，resize 无意义，前端转发一并清）
- `DTCLOUD_DEFAULT_MODEL` 死环境变量删除（只有 `set_var` 无任何读取方；`/model` 分支文案改为指向设置面板真正切换）
- CommandPalette 文件搜索改 query 传后端 `search_files` 服务端过滤（200ms 防抖 + 请求序号防过期覆盖），大项目不再只能搜到 BFS 前 100

### 深度审查修复：跨进程任务链 / SSE 解析 / desktop 协议对齐与性能（2026-08-06）

一轮覆盖 Rust crates、webui、desktop 三端的深度代码审查与修复（commits `932a82e2`/`41541bf9`/`19d66b6b`/`75adcc90`/`085f82ca`）。

**功能修复（此前实际损坏的路径）**：

- **跨进程子代理永远超时**：`TaskWatcher` 的 inotify watcher 在 `new()` 返回时即被 drop，监听从未生效，`poll_event` 永远收不到事件，跨进程 subagent 无论成败干等 30 分钟超时。修复：watcher 移入 `spawn_blocking` 闭包保活；监听线程改 `recv_timeout + is_closed` 可退出（顺带修复 tokio runtime drop 等待 blocking 线程池导致测试进程挂死 + 每个用完的 watcher 泄漏一个永久阻塞线程）。+1 回归测试
- **webui SSE 丢行**：同一事件多条 `data:` 行被覆盖赋值只保留最后一行、`.trim()` 吃掉行首缩进——axum `Event::data()` 会把含 `\n` 的文本拆成多行，模型输出的多行/代码 delta 在 webui 端被截断变形且落库消息同样出错。修复：按 SSE 规范收集后以 `\n` 拼接、只剥单个前导空格、处理 `\r\n`。+5 解析单测
- **desktop 五个面板前后端协议脱节**：Review/Figma（后端 emit 对象、前端比 `__DONE__` 字符串永远不匹配）、工具时间线（后端纯文本、前端 `JSON.parse` 抛错被静默吞）、全局搜索（字段名 `path/context` vs `file/text` 全 undefined）、Tasks（读不存在的 status 字段，永远 running）、符号索引（`regex_extract` 关键字拆分恒为空，索引永远 0 个）。统一 `{event_type, data}` 契约 + 全局搜索字段对齐 + 符号提取改预编译 regex 真匹配
- **desktop 保存设置不再丢 API Key 的链路确认**：前端掩码 `"****"` 归一为 `""` 上送，后端 `set_model_config` 从磁盘现有配置回填真实 key（`api_key_env` 同样回填），往返不丢数据
- **`chat_cancel` 空壳**：前端"停止"只清本地状态，后端 agent 继续跑完整个 turn 烧 token。修复：`AppState` 存 `CancellationToken`，cancel 真正中断 core turn 循环；删除从未实现的 `chat_history` 及前端死代码
- **`dtcloud_create_module` 模板违反项目 DTCloud 规范**：`<odoo>`→`<dtcloud>`、`<tree>`→`<list>`、模块类名转 PascalCase（此前生成的模块开箱即坏）
- **Hook legacy `additionalContext` 静默丢弃**：`UserPromptSubmitOutput` 补顶层字段 + 新格式缺失时回落。+5 单测
- **取消时注入垃圾消息**：`CoreError::Cancelled` 不再被当普通工具错误渲染+持久化 `"Tool error: cancelled"` 进会话历史/SQLite，直接向上传播
- **QA 库 AES-GCM nonce 重用风险**：nonce 从时间戳哈希派生（时钟回拨/同纳秒并发即可能撞，GCM nonce 重用泄露明文异或并允许伪造），改 `OsRng` 密码学随机
- **spec 生成拒绝非 OpenAI 兼容 provider**：claude 原生 API（`/v1/messages` + `x-api-key`）此前被硬拼 `/chat/completions` + Bearer 必 401/404，改提前返回 `SPEC_UNSUPPORTED_KIND`（中英 i18n）；请求加 300s 总超时（此前下游挂住 UI 永远"生成中"）

**性能**：

- **TUI 流式渲染**：原每帧对全量历史重跑 pulldown-cmark + syntect 高亮（长会话占满一个核），改按 entry 缓存渲染结果（内容指纹 + 宽度 + 主题），仅流式中的末条每帧重渲
- **desktop 流式 O(N²)**：text/reasoning delta rAF 合帧；ChatPanel/Review/Figma/Solo 流式期间渲染纯文本、结束才一次性 renderMarkdown；MessageBubble 加 `memo` + 自定义比较
- **CodeEditor 每按键全 App 重渲染**：变更只标 `dirty`（内容留在 Monaco model），保存时经 ref 取 model 实时内容；卸载时 dispose models 防泄漏
- **SearchPanel debounce 形同虚设**：`debounce(...)` 每次渲染新建实例旧 timer 清不掉，改 ref 固定 + 请求序号防旧响应覆盖新结果
- **`record_success` 每轮 LLM 成功都全量落盘** `provider_health.json`（同步 IO 在 async worker）：改状态真变化时才持久化 + 写盘挪 `spawn_blocking`
- **`estimate_session_tokens` 每轮对全历史 `chars().count()` 逐字符解码**：改字节数估算（粗估语义不变）
- **后台进程僵尸**：`bash` 工具 `run_in_background` 与 `task_dispatcher` fork 的子进程从不 `wait()`，各起收割线程
- **Tauri 命令阻塞 IO**：git/fs/search/ssh/global_search/memory/qa_library 的 `std::process`/`std::fs`/rusqlite 改 `tokio::process`/`tokio::fs`/`spawn_blocking`（此前 StatusBar 每 5s 一次 `git_info` 叠加易卡 IPC）
- **terminal**：shell 自行退出（用户敲 `exit`）时回收注册表条目与子进程（此前只有 `terminal_kill` 路径会清理）

**其他**：`load_or_auto` 预置 provider 模板接入后两个过时测试断言更新（守"无 key 模板"不变量）；`ProviderEntry.context_window/thinking` 接线 desktop（自动压缩链 + `ReasoningEffort`）；deprecated `std::env::home_dir()` 清零；`cargo clippy --workspace --all-targets` 归零

### 工程质量与安全修复（2026-08-02）

- **CI 修复**：`cargo fmt` 全量格式化（master 既有 620 处漂移）+ clippy 清零（`--all-targets --all-features -D warnings` 与 CI 门禁一致），删除死代码 `run_inner`；udeps 步骤修 nightly 工具链（`cargo +nightly udeps`，原来在 stable 上必挂）并改 `--all-targets` 避免 test-only 误报；移除 cargo-semver-checks 步骤（crate 未发布 crates.io 无基线可查，且 `--default-target` flag 已不存在）；codespell 补 `package-lock.json` 跳过与 9 个白名单词（ProTable/UpToDate/statics 等），修 2 处真实拼写
- **依赖瘦身**：移除 5 个未使用依赖（cli 的 `async-stream`、config 的 `tracing`、secrets 的 `thiserror`、plugin-example 的 `serde`/`tokio`），`cargo +nightly udeps --workspace --all-targets` 全绿
- **凭据隔离（关键安全修复）**：MCP/插件子进程默认 `env_clear()`，仅透传安全子集（PATH / HOME / LANG / LC_* / TMPDIR / USER / SHELL / TERM / TZ）+ 插件配置 `env` 字段显式声明的变量。**子进程拿不到父进程的 `*_API_KEY` / OAuth token 等敏感凭据**。新增 `inherit_parent_env: bool` 逃生门（极少数依赖大量父环境的插件可显式置 true）。`[mcp_servers.*]` / `[plugins.*]` / `~/.dtcloud-code/config.toml` 均可配
- **Reply URL scheme 白名单**：`reply_via_wecom` 与飞书 `post_json_with_retry`（回复路径统一切入）显式校验 scheme ∈ `{http, https}`，拒绝 `file://`/`javascript:`/`data:`/`ftp:`/`gopher:` 等危险 scheme，给出可诊断错误
- **deny.toml 修复**：CI 的 `cargo deny check` 之前挂在配置错误（`[bans]` 重复 `skip` 键 + allow 列表有未遇到的 LGPL-3/Unicode-DFS-2016）；清理 + 补 CC0-1.0（notify）/ MPL-2.0（option-ext）/ 2 个 syntect 传递依赖的 unmaintained advisory ignore。`advisories/licenses/bans/sources` 全部 ok
- **危险命令黑名单**（关键安全层）：新 `permission::dangerous_commands` 模块 + 预编译 regex 模式（rm -rf ~/root、fork bomb、cat ~/.ssh/id_*、cat ~/.aws/credentials、curl/wget | sh、git push -force、mkfs/dd of=/dev/、reboot/shutdown、chmod 777、env > 等 15 类）。在 `Gate::check` 中**接在 policy.decide 之后**：即使用户配了 `Bash(rm:*)` allow，单条命令本身命中危险模式也会被降级为 Ask，用户每次都要在交互 prompt 中显式批准——防 prompt-injection 一次提权永久生效。不可通过 config 关掉（设计硬约束）。对标 Codex `approvals.rs::BUILT_IN_DANGEROUS_PATTERNS` / OpenCode `permission/built-in/bash.ts` / Claude Code 的 `dangerouslyDisableSandbox`
- **DTCloud 工具测试补齐**：`dtcloud_modules` (343 行/0 测试) 和 `dtcloud_server` (365 行/0 测试) 两个零测试文件各补 5 个纯函数 + schema 校验测试；工作区现共 1831 测试全过
- **`/loop` 孤儿循环修复**：`LoopHandle::set_active` 在替换前先 `request_stop` 旧 `LoopState`——之前用户连续发 `/loop foo` 然后 `/loop bar` 时，第一次的 bg task 仍持有旧 Arc，与第二个循环争同一 session（`get_or_create("loop_session")` 返回同一个 agent），两轮交错跑出混乱输出。+1 测试覆盖「set_active 后旧 Arc stop_requested=true」
- **Bash 工具凭据隔离**（关键安全层）：`Bash` 新增 `safe_env: bool` 字段（默认 true），3 处 `Command::new()` 入口（ssh 远端 / 本地前台 / 本地后台）统一应用 `env_clear()` + `core::util::safe_env_subset()`（PATH/HOME/LANG/LC_*/TMPDIR/USER/SHELL/TERM/TZ）。**防 agent 跑 `Bash: env > /tmp/leak` / `Bash: echo $API_KEY` 时直接泄父进程敏感凭据**。新增 `[permissions].bash_safe_env` 配置（默认 true），与 MCP 子进程共享同一白名单源头（plugin 重构为调用 core 的 safe_env_subset，零重复）。+2 端到端测试覆盖：safe_env=true 看不到 / safe_env=false 逃生门可用
- **Slash 命令完整性审计 + `/new` REPL 接入 + help 文本文实化**：slash 命令散落在三个地方（`handlers.rs::Slash` / `repl.rs` 内联 / `tui/app.rs` 内联），覆盖不一致导致 help 文本与现实脱节：
  - REPL 缺 `/webui`（TUI 才有）→ 帮用户运行 `dtcode webui` 命令兜底
  - TUI 缺 `/agent /plan /effort`（REPL 才有）→ help 标注「REPL 专用」避免误导
  - REPL 缺 `/new`（开新 SID）→ 用户原本只有 `/clear` 清消息、SID 不变；新加 `/new` 提示旧 SID 可用 `/resume` 恢复
  - `/app` 的提示从「`/webui`」改为「`dtcode webui`」（REPL 里跑不通 /webui）
- **依赖更新 + udeps 再扫**：`cargo update` 升级 ~40 个依赖到最新补丁/小版本（hyper 1.11、tokio 1.53、serde 1.0.229、uuid 1.24、thiserror 2.0.19、regex 1.13.1 等）；新增 syn 3.0.3 与既有 syn 2.0.119 并存（cargo 自动处理）；`cargo +nightly udeps --workspace --all-targets` 再扫无新未用依赖。验证 workspace 1835 测试全过、clippy `-D warnings` 零警告
- **`/distill` 空 session 守卫**：审计 `distill.rs` (927行/23测试) + auto_distill.rs 接线，发现手动 `/distill` 在 sessions.db 为空时仍 spawn bg task——bg agent 跑到 prompt 阶段 0 自己会停，但那之前已烧一次 LLM 往返 + 占一个 bg 槽。修复：spawn 前先 `list_sessions()`，空就拒绝并提示用户。审计还确认：`record_auto_distill_spawn` stamp-before-handoff 正确防 double-fire；sqlite datetime UTC 串一致；`epoch_secs_to_rfc3339` 负值守卫"`<invalid>`"经 `chrono_like_parse_to_epoch` 返回 None 自动回退 first-time 决策
- **`config_cmd.rs` 重构 + `save_provider_to_config` 三个真 bug 修复**：
  1. **路径跟随 cwd 错写文件**：之前用相对路径 `"dtcloud-code.toml"`，用户在项目子目录跑 `dtcode config` 会写到错的地方 → 改用 `dtcloud_code_config::loader::user_config_path()` 解析 `~/.dtcloud-code/config.toml`
  2. **`unwrap_or_default()` 静默覆盖**：读失败时直接 `String::new()` → 后续 write 把用户现有 config 全清空（数据丢失）→ 改为 propagate error
  3. **非原子写**：`std::fs::write` 中断留下半写状态 → 改 tmp + rename（POSIX 原子；Windows 兜底 remove+rename），与 `save_auto_distill_meta` 对齐
- **`config_cmd.rs` 新增 5 个 `remove_toml_section` 单元测试**（之前 0 测试）：删除指定 TOML 段 + 段内行，保留其他段；no-op when absent；empty input/section 边界
- **clippy `match_result_ok` / `doc_overindented_list_items` 修复**（rust 1.97 新增的 lint）：`self_update.rs::print_exe_path` 的 `if let Some(p) = …current_exe().ok()` → `if let Ok(p) = …`；`main.rs` 文档列表缩进修正（远程 release commit 引入的回归）
- **`check_quota` 测试周一 UTC 边界 flakiness 修复**：`reports_remaining_when_configured` 把 `mins_ago=30` 改为 `mins_ago=1`——之前在 UTC 周一 00:00-00:30 之间跑会失败（30 分钟前的 entry 落在上周，weekly 聚合得 0）
- **Webhook 来源校验**：飞书 webhook 校验 Verification Token（v2 `header.token` / 旧版顶层 `token`，不匹配 401，`[feishu].verification_token` 或 `FEISHU_VERIFICATION_TOKEN`）；企微 webhook 支持 `WECOM_CALLBACK_TOKEN` 共享 token 校验（`?token=` query）。两者未配置时启动打印警告（fail-open 不破坏现有部署）
- **企微 webhook ack-first**：立即 200 ack，agent 执行 + webhook 回复移入后台任务（对齐 feishu 修复，杜绝中转方/企微超时重推导致同一消息被重复执行；同会话串行由 SessionManager 锁保证）
- **SSE 流 idle 超时**：`sse_line_stream_with_idle_timeout()`（默认 120s chunk 间静默超时），修复半开连接/provider 挂起导致 turn 无限卡死；超时产出 `ProviderErrorTyped{kind:Timeout}`，两个 provider 均接入
- **`max_steps` 防御性默认**：缺省 200 轮（原 0=不限，防 `auto_mode` 失控无限烧 token），显式 `max_steps = 0` 仍可不限制
- **desktop 后端修复**：`commands/agent.rs` 改名残留的 `mod agent` 声明修正为 `agent_components`；4 处 `AgentConfig` 初始化补 `guardian` 字段；`StreamEvent::Failover/Routed` 两新事件接入桌面端转发；注册 3 个前端在调但未注册的 Tauri 命令（`check_dtcloud_environment` / `setup_dtcloud_database` / `setup_dtcloud_framework`）；CI 新增 desktop src-tauri `cargo check` job
- **文档**：README（中英文）工具数更正为 39（tool-builtin 27 + codegraph 12，另有 `check_quota` 装配时按需注册，运行时合计 40）并补齐缺失工具行；`dtcloud-code.example.toml` 补 `[agent]`/`[network]`/`[goal]`/`[distill]`/`[routing]`/`[output]`/`[quota]`/`[webhooks]`/`[feishu]` 配置段；ROADMAP `/model` 的「TUI 接线待补」过期标注更正（已接线）

### 智能模型选择：能力漏斗路由 + 失败降级链 + 防误杀三层（2026-08-02）

系统现在能根据任务难度 + 模型擅长 + 硬性能力（vision/tool_use 等）自动选择性价比最高的模型，调用失败时自动降级到备选，且三层防误杀机制确保额度/网络问题不会被误判为模型能力缺陷。

**第一轮（阶段 0-12）**——核心体系搭建：

**新增模块**（`crates/core/src/`，共 ~2700 行 + 99 个单测）：
- `error.rs` 重构：`ProviderErrorTyped` 结构化错误 + 16 种 `ProviderErrorKind`（瞬态/能力/配置三分类）
- `provider_error_classify.rs`：HTTP 状态码 + body → `ProviderErrorKind` 共享分类（429/402/400+image 等细分）
- `capabilities.rs`：`ModelCapabilities` 能力卡（vision/tool_use/reasoning/long_context + strengths + tier + cost）+ `Evidence` 阈值翻转/成功回滚机制
- `capability_router.rs`：三步漏斗路由（①能力过滤②擅长打分③难度匹配）
- `provider_fallback.rs`：`FallbackProvider` 降级链（熔断器 + 上下文兼容校验 + 三层防误杀决策）
- `capability_probe.rs`：AI 查询填充（`probe_via_llm`）+ 探针实测（`verify_with_probes`）
- `capability_log.rs`：运行时数据采集（`capability_log.jsonl`）+ 离线校准（`recalibrate` + `apply_patches`）
- `message.rs`：`Attachment` 多模态字段（Image/Audio/File）+ `Message::attachments`

**接入点**：
- 两个 provider（`provider-openai` / `provider-claude`）改用共享分类，错误不再塌缩为字符串
- `vision.rs` 改查能力卡，消除 `vision: bool` 特例硬编码
- `provider_setup.rs` 单点注入 `FallbackProvider`——chat/serve/feishu/wecom/task_run 全链路透明覆盖
- `config/types.rs` 新增 `[capabilities]` + `[fallback]` 配置段
- `dtcloud-code.example.toml` 同步配置示例
- 新增 `dtcode config` 交互式命令（模型管理/路由预览/能力校准报告）

**防误杀三层**：
1. 错误分类层：`RateLimited`/`Network`/`InsufficientBalance`/`Timeout`/`ServerError`/`Overloaded` 的 `is_capability_issue()` 全为 false——绝不污染能力卡
2. 降级决策层：瞬态错误降级时不写能力卡；provider 内层重试耗尽（如商汤 1500 次/5h 窗口）才触发降级，避免双重重试
3. 能力卡 Evidence 层：单次失败不翻转（阈值默认 3），连续成功 3 次可回滚——防抖动 + 支持供应商模型升级后能力恢复

**场景验证**（单测覆盖）：
- "git commit" → trivial 档 → 选 glm-4-flash（最便宜）
- "重构整个认证模块" → hard 档 → 选 reasoner/claude
- 发图片 → vision 硬门控 → 自动选 vision 模型，无 vision 模型则提示用户
- 商汤 5 小时窗口耗尽 → 降级到备选模型，但不记能力卡（窗口刷新后恢复）

**第二轮（阶段 13-18）**——防误杀深化 + 供应商更新模型闭环：

- **阶段 13 熔断器读 Retry-After**：`ProviderErrorTyped` 加 `retry_after_secs` 字段；两 provider 重试耗尽时把 429 的 `Retry-After` 头传入；熔断器据此动态冷却（商汤 1500 次/5h 窗口 → Retry-After=18000 → 熔断 5 小时，而非默认 60s 每分钟白试）。封顶 6 小时防恶意值。
- **阶段 14 能力漏斗接入 agent turn**：`Agent` 加 `capabilities_config` + `capability_candidates` 字段 + `with_capabilities`/`with_capability_candidates` builder；turn.rs 在 step==0 时优先走能力漏斗（vision/tool_use/long_context 硬门控 + 擅长打分 + 难度匹配），未启用回退旧 model_routing。
- **阶段 15 capability_log 采集接入**：`Agent::run` 外层包采集层——turn 结束后写一条 `CapabilitySample`（模型 + rounds + 成功/失败 + 错误分类），静默写不阻断主流程；瞬态错误记 `transient_error`（不计能力统计，防误杀）。
- **阶段 16 preset 能力卡版本化**：`PresetOverrides` 结构 + `preset_overrides.json` 覆盖文件 + `load/save_preset_overrides`；`preset_capabilities` 优先查覆盖文件（远程更新/运行时校准写入），无需改代码刷新能力卡。`dtcode config` 加"远程更新 preset"菜单（拉 URL → 解析 → 原子写）。
- **阶段 17 能力升级主动探测**：`probe_capability_upgrade`——周期性对"被翻转成 false 且 evidence 显示 RuntimeVerified"的能力位重发探针；Confirmed 则 `record_capability_success`（连续 3 次才恢复，防假阳性）。解决供应商模型升级（如 glm-4 突然支持 vision）的能力卡滞后。
- **阶段 18 交互式添加模型**：`manage_models` 从只读升级为可添加；流程 填（name/kind/base_url/model/api_key_env）→ 查（`probe_via_llm` 用已配 provider 查询）→ 测（`verify_with_probes` 可选探针）→ 预览（能力卡 + 路由预览"此模型会被用在什么场景"）→ 保存（写 config.toml）。

**第三轮（阶段 20-25）**——全链路接线 + 自我进化闭环：

- **阶段 20 provider_setup 全链路注入**：`ProviderSetup` 加 `capability_candidates` + `capability_log` 字段；`setup_provider_and_registry` 从已配置 provider 映射到 preset 能力卡构造候选列表 + 按 router_enabled/calibration_enabled 构造 log handle；chat/serve/feishu/wecom/task_run/webui/tui 全部 8 处工厂构造点注入 `with_capability_candidates` + `with_capability_log` + `with_capabilities`——让阶段 14/15 的 turn 级路由/采集真正生效（此前只在库里有，agent 没接上）。
- **阶段 21 运行时自动校准闭环**：`run_auto_calibration` 函数串起 读 log → recalibrate → apply_patches → 写 preset_overrides 完整闭环；`Agent` 加 `total_turns` 计数器；`Agent::run` 每 20 turn 异步 spawn 触发校准（不阻塞主流程，幂等，冷启动保护）。
- **阶段 22 周期性能力升级探测接入**：`Agent::run` 每 100 turn 触发 `probe_capability_upgrade`（比校准低频——探测消耗 token/配额）；只探测首选模型；探测后有恢复则写回 preset_overrides（source=`capability_upgrade_probe`）。
- **阶段 23 quota_log 与 capability_log 联动**：`Agent::run` 采集层识别 `QuotaExceeded`（quota_log 检测到超配额，含 429 窗口耗尽如商汤 1500 次/5h），映射为 `RateLimited` 记入 `transient_error`（此前 `provider_kind()` 返回 None 会漏记）。
- **阶段 24 dtcode config 一键开关**：主菜单加"一键开关：能力路由 + 降级链 + 校准"；`toggle_feature_switches` 支持单独切换路由/降级/校准 + 一键全开/全关；`update_config_toggles` 原子写回 config.toml 的 [capabilities]/[fallback] 段。

**第四轮（阶段 26-30）**——多模态落地 + 采集信号补全 + 体检：

- **阶段 26 Message.attachments 真正传输**：provider-openai build_body 当 user 消息带 Image 附件时，把 content 从纯字符串升级为 OpenAI content_parts 数组（text + image_url），`resolve_image_for_openai` 支持本地文件→base64 data URL + http(s) URL 透传；provider-claude 把 `Turn::User(String)` 扩展为携带 attachments 的结构体变体，`to_json` 输出 Anthropic image content block（base64 source，URL 场景因 blocking feature 未开暂跳过）。两个 provider 各自独立 `base64_encode`（无新依赖）。让 vision 探针/多模态路由真正能发图。
- **阶段 27 requirements 真实回填**：`Agent::run` 采集层此前 requirements 全填默认值（Standard/false），校准不准；现在用 `infer_requirements(input, attachments, session_tokens)` 从 turn 内真实输入推断难度/能力要求/擅长，让校准基于真实分布。
- **阶段 28 failed_over 回填**：FallbackProvider 加 `failed_over_count` 原子计数器，切换到非首选 provider 时 +1；Provider trait 加 `failed_over_count` 默认方法（普通 provider 返回 0，FallbackProvider 覆盖）；Agent turn 前后读差值，填入 `CapabilityOutcome.failed_over`（此前永远 false）。
- **阶段 29 user_overrode_model 回填**：Agent 加 `user_overrode_model` 标志；`set_model_override` 置位；`Agent::run` turn 边界清零；采集层读它填 sample（`/model` 手动切换是分类器判错的强校准信号）。
- **阶段 30 dtcode doctor 能力体系体检**：`check_capability_system` 检查 5 项——开关状态（路由/降级/校准）、候选能力卡覆盖（哪些 provider 缺 preset）、preset_overrides.json 完整性（可解析/版本/来源）、capability_log 可读性（条目数/冷启动阈值提示）、一致性矛盾（路由开但 <2 provider 等）。advisory 性质不计入 hard failure。

**第五轮（阶段 32-36）**——多模态入口 + 持久化 + 采集补全 + 查询：

- **阶段 32 Message 附件 helper + run_with_attachments**：`Message::user_with_image`/`user_with_images` 便捷构造器（包装 user_with_attachments）；`Agent::run_inner_opt(pre_pushed)` 支持跳过重复 push；`Agent::run_with_attachments` 公开入口（不改现有 `run` 签名）——为 REPL/serve 识别用户粘贴图片路径后构造带 vision 附件的消息铺路；`run_turn_core` 抽象让 run 和 run_with_attachments 共享采集/触发逻辑。
- **阶段 33 FallbackProvider 健康状态持久化**：`ProviderHealthSnapshot`（epoch 秒替代 Instant）+ `PersistedHealth` 可序列化结构；`load_persisted_health`（构造时恢复，只恢复仍在冷却期内的熔断）+ `save_persisted_health`（原子写 tmp+rename）；record_failure/success 后触发保存；文件 `~/.dtcloud-code/provider_health.json`。解决商汤 5h 窗口场景重启后反复试已熔断 provider 的问题。新增 `new_no_persist` 测试构造方法（避免测试读真实 $HOME 干扰）。
- **阶段 34 user_followup 采集**：`UserFollowup` 枚举（Retry/Abandoned/Continued）+ `CapabilityOutcome.user_followup` 字段；Agent 加 `last_prompt` 字段；采集层用 `prompts_similar`（归一化后比对）判断 Retry；结束后更新 last_prompt。补全校准信号——重试是"模型选错了"的强信号。
- **阶段 35 多附件场景模拟**：`route_preview` 把单图片模拟升级为 5 种场景（单图/多图/图片+音频/长会话+图片/纯长会话），展示各场景下能力漏斗的推断要求 + 选中模型 + 拒绝原因。
- **阶段 36 dtcode models 子命令**：`models_cmd::run`——无参数列出全部 preset 能力卡表格（tier/vision/tool/reason/ctx/cost/rel/擅长），带参数查询单模型完整能力卡（含 Evidence 运行时观察 + 覆盖文件来源提示）；`EvidenceSource` 加 Display impl。

**第六轮（阶段 38-42）**——端到端可用 + 可观测性 + 用户文档：

- **阶段 38 chat REPL 图片路径识别**：`extract_image_paths` 扫描输入 token 识别存在的本地图片文件（png/jpg/jpeg/gif/webp），自动构造带 Attachment 的消息走 `run_with_attachments`；`Agent::push_user_message` 公开方法让 REPL 能前置 push 带附件消息。用户在 REPL 粘贴 `/tmp/error.png` 即自动切 vision 路径。
- **阶段 39 serve WebUI 附件传输**：`chat_handler` + `chat_stream_handler` 同样识别 message 里的图片路径（`extract_image_paths_from`），自动带 Attachment 走 vision 路径。WebUI 用户在消息里粘贴图片路径即可触发 vision 路由。
- **阶段 40 dtcode models --json**：`Models` 枚举加 `--json` 标志；`print_json` 输出单模型能力卡或全部 preset 数组的 JSON，供脚本/CI 程序化解析（`dtcode models glm-4 --json | jq .hard.vision`）。
- **阶段 41 provider_setup 启动日志摘要**：构造候选能力卡后输出 `tracing::info!` 摘要——候选数/总 provider 数/路由+降级开关状态 + 每个候选的 tier/vision/tool/cost/reliability + 缺 preset 的 provider 警告。仅在 router_enabled 或多 provider 时输出（避免单 provider 刷屏）。
- **阶段 42 README 用户指南**：README.md（英文）+ README.zh-CN.md（中文）各加"Smart Model Selection / 智能模型选择"章节——一键启用、工作原理（三步漏斗 + 降级链 + 防误杀）、命令一览表、场景示例表、REPL 粘贴图片、自我进化能力卡（校准/探测/远程覆盖/持久化熔断）。

**第七轮（阶段 45-48）**——交互可见性：让能力体系从黑盒变玻璃盒：

- **阶段 45 降级实时提示**：`StreamEvent::Failover { from, to, reason }` 新事件变体；FallbackProvider 记录最近一次降级信息（`FailoverInfo` + `take_last_failover`，Provider trait 默认 None + FallbackProvider 覆盖）；Agent 在 stream 建立后 emit 事件，非流式宿主（REPL/--simple）直接打印黄色提示"⚠️ {from} 失败（{中文原因}），已切换到 {to}"；serve SSE 透传 `failover` 事件给 WebUI；`failover_reason_cn` 把错误 kind 映射成中文原因（限流/余额不足/上下文超长等 15 种）。消除"静默降级"的用户困惑。
- **阶段 46 能力漏斗路由结果提示**：`StreamEvent::Routed { to, tier, gate }` 新事件变体；Agent 在 step==0 能力漏斗命中时 emit（gate 标记是否因附件/上下文门控命中），REPL 打印灰色提示"🎯 路由: trivial → glm-4-flash"；serve SSE 透传 `routed` 事件。让"自动选模型"这件事可感知。
- **阶段 47 `/status` 斜杠命令**：运行时能力体系面板——开关状态（路由/降级/校准）、当前模型、候选池（每个模型的能力卡摘要：tier/vision/tool/ctx/cost/擅长）、本会话统计（rounds/工具调用/token/降级计数）。让用户随时查看运行时状态，不用退出 REPL 跑 `dtcode doctor`。
- **阶段 48 启动横幅能力体系状态**：REPL 欢迎横幅后加一行灰色摘要——"🧠 能力体系: 路由=✅ 降级=✅ 校准=✅ 候选 N 个模型" + 候选池列表（router_enabled 时）。全部关闭或单 provider 时不显示（不刷屏）。

### Guardian + feishu 回复可靠性 + bash workdir（本轮）

- **GuardianAssessment**: bash 执行前由 LLM 评估命令风险（low/medium/high/critical），`[guardian] enabled + block_at` 控制，评估失败 fail-open
- **feishu webhook**: ack-first（立即 200，杜绝飞书超时重推致重复执行）；回复统一超时+重试；无 response_url 回退 messages API
- **bash workdir 参数**: 命令在指定目录执行（本地前台/后台 + SSH 远端），不改进程全局 cwd——per-agent cwd 第一增量
- **工程**: 版本 bump 0.4.0；example.toml 同步 deny_paths/writable_roots/guardian/hooks 说明；CHANGELOG/ROADMAP 与代码对齐

### 安全模型对齐 Codex（0db30876）

- **ExecPolicyAmendment 命令前缀授权**: 批准"会话允许/始终允许"按命令前缀授权（边界匹配：`npm test` → `npm test --watch` 放行、`npm testify` 拒绝），不再放开整个 bash family
- **AllowAlways 持久化**: `Gate::with_persist_hook` 把前缀规则写入 `~/.dtcloud-code/config.toml` 的 `[permissions].allow`，下次启动生效
- **文件沙箱 Deny + WritableRoot**: `FileSystemAccessMode::{Read,Write,Deny}`；`deny_paths` 在所有模式（含 danger-full-access）读写双拒；`[[sandbox.writable_roots]]` per-root 只读子路径 ACL
- **Shift+Tab 模式热切换**: TUI 循环 plan→build→auto→yolo，与 `/mode` 共用 Gate+Sandbox+Network 重建路径
- **Hooks 接线**: `~/.dtcloud-code/hooks.json` + 项目级 `.dtcloud-code/hooks.json` 自动加载，`AgentFactory` 统一注入全运行时
- **修复**: batcher 测试 flakiness（deadline 轮询）；`DTCLOUD_CODE_SESSION_ID` 进程级 env 竞态回退彻底移除；9 个 clippy 警告清零；`commands/mod.rs` 1070→695 行拆分

### AGENTS.md 按需加载（d5c57a0d）

- **AGENTS.md 瘦身 83%**（37.5KB → 6.3KB）：字段/视图/Widget/Controller 等速查表下沉到内置 `dtcloud-module` skill，仅 `/skill` 调用时注入，每轮 prompt 省 ~8k token
- **修复**: 5 个内置 skill 的 frontmatter 下划线键（`argument_hint`/`allowed_tools`）解析器不认导致元数据静默丢弃——解析器兼容两种写法，frontmatter 统一连字符规范式
- **修复**: 测试引用已改名的 `dtcloud-module-dev` skill（HEAD 上 4 个测试红）

## [0.3.0] — TUI/UX 全面重设计 + Tool 系统形式化

### TUI 操作体验重设计

- **鼠标支持**: `EnableMouseCapture` + 点击底部面板标签/模式切换/关闭按钮
- **快捷键栏**: VS Code 风格底部状态栏, 显示 `Tab Mode · ^B Explorer · ^J Panel · ^O Changes · ^H Help · ^T Theme · ^V Paste`
- **语法高亮**: syntect 集成到 fenced code block 渲染, 支持 100+ 语言着色
- **可折叠文件树**: 目录展开/收起, ↑↓ 导航, Enter 切换, @ 搜索过滤, 鼠标点击展开
- **底部面板数据**: Bash 工具输出实时显示到 Terminal 标签, 工具结果到 Output/Problems 标签
- **浅/深色主题**: Ctrl+T 完整色板重映射 (RGB-based Palette), 不再只换背景色
- **斜杠命令补齐**: 新增 `/loop` `/app` `/usage`, TUI 与 REPL 命令集完全对齐
- **帮助面板更新**: Ctrl+H 面板补充 /loop /app /cost /usage /^T /Enter 等条目

### 设计令牌统一

- `packages/design-tokens/tokens.json`: 完整暗/亮色板 + 排版 + 间距 + 动效 + z-index + TUI RGB 值
- `globals.css`: CSS 自定义属性, 双主题变量 (`[data-theme="dark"]` / `[data-theme="light"]`)
- `tailwind.config.ts`: 新增 brand/surface/border/content 色阶, 排版 scale, motion duration/easing
- `index.ts`: TS 导出 + `themeVar()` / `tuiRgb()` 辅助函数
- `crates/cli/src/tui/theme.rs`: `Palette` 结构体 + `active()` 动态主题函数 (替换旧 `const`)

### WebUI 重构

- **布局**: 移除死编辑区占位 ("编辑器将在计划2中实现"), Chat 全宽 + 侧栏 + 底部面板 + 命令面板
- **侧边栏**: FileExplorer / Search / Git / Skills / Rules / Memories / MCP / Tools / Settings / Sessions 十个实际面板
- **底部面板**: Terminal / Output / Problems / Debug 标签页
- **命令面板**: Ctrl+P 全局命令搜索, ↑↓ 导航 Enter 执行
- **空状态**: 示例提示卡片 + 快捷键引导
- **StatusBar**: 显示 `Ctrl+B Sidebar · Ctrl+J Terminal · Ctrl+P Commands` 快捷键提示

### Tool 系统形式化 (对标 OpenCode V2)

- **输出分层存储**: 超大工具输出落盘至 `~/.dtcloud-code/outputs/<session>/<call_id>.txt`, LLM 仅看到摘要+路径引用. 配置: `[output].retention_threshold_bytes`
- **Stale rejection**: `Registry` 版本号单调递增, LLM 轮次前捕获版本, 工具执行时校验 — 注册表有变则拒绝调用
- **Scoped registration**: `push_scope()` / `pop_scope()` 嵌套作用域, scope 内注册的工具在 scope 移除时自动清理
- **toModelOutput 投影**: `Tool` trait 新增 `to_model_output(input, output) -> String` 方法, 默认透传

### 新增功能

- **`/loop` 命令** (REPL + TUI): 循环执行任务, `/loop stop` / `status` / `max N`
- **`/app` 命令** (REPL + TUI): 生成终端 Unicode QR 码 + 局域网 IP, 手机扫码实时查看 session
- **企业微信集成**: `dtcode wecom` 子命令, 企微群机器人 → Agent 处理 → webhook 回复, `WECOM_WEBHOOK_URL` 环境变量

### 新增 crate 依赖

- `qrcode` (CLI): `/app` 命令 QR 码终端渲染
- `syntect` (CLI): TUI 代码块语法高亮

## [0.3.0] — 2026-07-23 — Quota tracking + WebUI hardening + 5-round audit sweep

74 commits across 5 review rounds. Major new feature (LLM quota tracking), one breaking WebUI change, and dozens of bug/regression fixes swept up in audit.

### Breaking changes

- **WebUI now requires authentication** (`caa42f1e`). `consume_token()` used to disable authentication on the bootstrap-token path, exposing every `/api/*` route when bound beyond loopback. Replaced with bootstrap → session-cookie exchange + Axum middleware. **Any out-of-band automation hitting the WebUI must exchange the bootstrap token first.** Binding to non-loopback requires the new `--allow-public-bind` flag; the CLI emits a loud warning either way.

### New: LLM token quota tracking

A user-facing quota system that lets you bound per-model token usage and gives the model a tool to read its own remaining budget mid-conversation.

- **`config::quota::QuotaConfig`** — `[quota.<model>]` TOML section, `WindowType::{Rolling | NaturalHour | NaturalWeek}`
- **`core::quota_log::UsageLog`** — append-only `~/.dtcloud-code/usage.jsonl` with rotation (keep last 10K entries); `append_quiet` (production, warn-and-continue) and `append_strict` (test) APIs
- **`Agent::with_quota_log(...)`** — every `Chunk::Usage` is now persisted
- **`check_quota` tool** — model-callable; `{"model": "..."}` returns remaining window / weekly tokens + percent
- **`/usage` slash command** — user-view; progress bars for current + every configured model
- **Opt-in enforcement** — when `[quota].enforcement = true`, the agent halts at the configured limit with a clear "quota exceeded" message instead of continuing
- **Provider alias heuristic** — `Provider::short_alias()` strips `-YYYYMMDD` from Anthropic/OpenAI model ids so `[quota.claude-3-5-sonnet]` matches `model = "claude-3-5-sonnet-20240620"`

### New: MCP plugin runtime

`crates/plugin/` (1048 LOC) is now actually wired into `crates/cli/src/commands/setup_provider_and_registry`. Stdio + HTTP transports, real `McpClient::connect_*`, real round-trip `initialize / tools/list / tools/call`, configurable `call_timeout_seconds` per server, parallel server connect with bounded concurrency.

### Agent core

- **`Agent::run_inner` split** — `dispatch_tool_call` + `drain_stream` + `maybe_compact` (`d3effdcf`)
- **`dtcloud.rs` split** — single 3359-line file split into `git` / `meta` / `pin` / `update` / `init` / `company_ai_rules` (`e4392d68`)
- **Atomic writes everywhere** — `auth.json`, `session_store::last_session`, `dtcloud-meta.json`, `.dtcloud-lock`, `usage.jsonl`, `auth.rs::save_store`. Files are 0600 by default; tmpreplace pattern from `atomic_write_with_mode`
- **SSE cancellation finally works** — `provider-{claude,openai}::stream` now respects `CancellationToken`. Ctrl-C actually interrupts mid-stream (`c8838f45`)
- **Streaming truncation is single-pass** — both `truncate_output` and `truncate_generic` walk the string once (M8)
- **`handle_slash_command` split into `Slash` enum + `parse_slash` + `run_slash`** (`fab7e8d9`)
- **Memory OnceLock + once-per-process purge** — `Memory::load()` cached, `entries` capped at 5000 most-recent, `sessions` purged after 90 days, `archived_messages` purged alongside sessions
- **Auto-distill actually fires** — persisted `~/.dtcloud-code/distill-meta.json`, `interval_days` enforced; chat + TUI share the trigger (`cc6d2486`)
- **LSP client pool** — `(server, project_root)` keyed, cross-query reuse, auto-respawn on stdout EOF (`0903ac26`)
- **Workspace symbol anchors** — language-aware Rust/C#/Go/Java/JS detection, bounded recursive scan excluding `target/` / `node_modules/` (`f7063fda`)

### WebUI

- Streaming markdown rendering went from O(N²) to O(1): deltas coalesced into requestAnimationFrame, plain-text rendering while streaming, final markdown on completion, historical `MessageBubble` memoized (`3e388273`)
- Fallback SPA parser **deleted** in favor of the bundler's escape pipeline; CSP `default-src 'self'` enforced on the static asset route (`79eb93f6`)
- Bootstrap → session-cookie exchange; long-lived cookie is `HttpOnly` + `SameSite=Lax`

### CLI

- **`--goal` semantics match docs** — replaced `Option<String>` sentinel with `enum GoalSelection::{Create{...}, Resume{...}}`; `--goal "fix the login bug"` now creates (previously errored); `--goal "new"` sentinel removed (`7e328c20`)
- **`--goal-mode`** now takes `Option<String>` and resumes by id (`cb39f41f`)
- **`/bg`, `/distill`, `task_run` respect Ctrl-C** — `task_run` installs a `ctrlc::set_handler` and propagates cancellation to child tasks (`d3b7984f`, `c52b9fb`)
- **Plugin dedupe collision warns to stderr** — visible to users, not just `tracing::warn!` (`bd253f11`)

### Security

- **OAuth bearer no longer world-readable** — `atomic_write_with_mode` defaults 0600; pre-existing 0644 files get chmod on rewrite (`f002e263`)
- **Provider 4xx/5xx body redacted before reaching LLM** — `core::util::redact_secrets` strips `Authorization`, `x-api-key`, `sk-…`, `KEY=value` patterns (`385d80a2`, `217b140f`)
- **`apply_patch` body-path check** — patches whose `+++ b/<path>` headers point outside the sandbox are rejected (`1c4bd685`)
- **Bash remote commands properly quoted** — `ssh '<command>'` with `'\''` escaping; `|` / `;` / `$` now work (`5416bacf`)
- **`HOME` unset** — unified `dtcloud_data_dir()` helper; warn-on-skip pattern applied to all 5 sites that previously silently wrote to `cwd` (`bde0bebb`)
- **`usage.jsonl` mode 0o600** — round-3 chmod pattern applied to the quota log (`b5d75a5d`)
- **URL regex stops at shell metachars** — `;|(&` added to the stop class (`da3c97b4`)
- **Git SSH detection covers `git archive` / `git ls-remote`** — closes the user@host egress gap (`d0b17d92`)

### Test hygiene

- `#[serial_test::serial]` on every env-mutating test in `config::types`, `config::loader`, `memory::lib` (`4f1c7b83`, plus batch-5 fixup `c52b9fb`) — eliminates parallel-test races on `HOME` / `FEISHU_APP_*`
- Test coverage added for previously zero-test modules: `dtcloud_scaffold` (4 tests), `dtcloud.rs` updates, quota_log, check_quota, agent quota enforcement

### Misc fixes

- `redact_secrets` reaches bash stdout before LLM sees it
- `QuotaLog::is_over_quota` no longer double-counts `prompt_tokens` (round-3 regression fix in batch 10)
- `extract_write_paths` now covers `apply_patch` (auto-commit fires on all write tools)
- `plugin_tools.rs` dedupe normalizes spaces → underscores (matches `McpToolAdapter` namespace)
- `truncate_generic` and `truncate_output` are both single-pass
- `dtcode_modules` / `dtcloud_modules` etc. were touched to track the refactor; no behavior change
- Stale `#[allow(dead_code)]` removed from `tui/state.rs` after round-2 refactor

### Verified

- `cargo test --workspace` — **1540 passed / 0 failed**
- `cargo clippy --workspace --all-targets -- -D warnings` — clean
- WebUI `npm test` — 14 passed
- 5 audit rounds closed; ledger in `docs/superpowers/progress.md`

### Migration notes

- WebUI users: refresh the page after upgrading — bootstrap tokens printed at startup are now single-use. Existing session cookies issued before this release are invalid.
- WebUI operators on non-loopback binds: pass `--allow-public-bind` explicitly. Cookie attributes do NOT include TLS guarantees; reverse-proxy with HTTPS is required for public exposure.
- `[goal]` users: the `"new"` sentinel is no longer valid — `--goal "new"` errors. Pass the actual description (`--goal "fix the login bug"`).
- Quota config users: existing single-name `[quota.claude-3-5-sonnet]` blocks now auto-match Anthropic `-YYYYMMDD` model ids without needing `model_alias = "..."`.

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
