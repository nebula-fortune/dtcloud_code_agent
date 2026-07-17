# chat REPL 多 session 接线（P4）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]` checkboxes.

**Goal:** Wire the chat REPL to P1's `SessionManager`. Headline win: `/bg` (incl. auto-distill) runs on a **fresh session** → decoupled from the foreground (no longer blocks the REPL, no longer pollutes the main conversation). `/clear`/`/resume` route the foreground session through the manager.

**Architecture:** Replace the single global `Arc<Mutex<Agent>>` with a `ReplState { manager, current_sid }`. A `fg_agent()` helper returns the foreground agent via `get_or_create(current_sid)`. A `ChatAgentFactory` builds a configured agent per session_id (incl. git_workflow). Ctrl-C uses a shared mutable cancel-token slot that the main loop refreshes each iteration (survives `/clear` session switches).

**Tech Stack:** Rust (tokio). Interactive REPL — no frontend, no HTTP.

## Global Constraints

- **Do NOT modify `Agent`/`Agent::run`/`restore_session` or P1's `SessionManager` API.**
- REPL pool cap: **none** (`SessionManager::new`, `max_sessions=None`) — single user, few sessions.
- `/bg` (and auto-distill) MUST run on a fresh session (`manager.create_new()`), NOT the foreground session. This is the core decoupling.
- `/clear` = create a fresh session and make it current (NOT clear-in-place — the old session stays persisted).
- Ctrl-C must interrupt the current foreground turn even after a `/clear`/`/resume` switch (shared cancel slot, refreshed each loop iteration).
- `BgManager::spawn` signature is unchanged (still takes `Arc<Mutex<Agent>>`) — callers pass the fresh-session agent.
- Ends with `cargo check -p dtcloud-code-cli --all-targets` + `cargo test -p dtcloud-code-cli` green.

**Verified facts (use verbatim):**
- P1: `SessionManager::new(Arc<dyn AgentFactory>)`, `get_or_create(&str) -> Result<Arc<Mutex<Agent>>>`, `create_new() -> Result<(String, Arc<Mutex<Agent>>)>`, trait `AgentFactory::build(&self, session_id) -> core::error::Result<Agent>`.
- `restore_session()` (chat today) ≡ `load_session_from(id)` (P1 manager revival) — same `load_session`+clear+push logic. So manager revival == REPL behavior.
- chat agent build: `Agent::new` + `build_permission_gate(&config, yolo, approval, sandbox)` (same 4-arg signature as serve/feishu) + `with_sandbox` + `with_network_sandbox` + `with_subagent_capability` + `with_git_workflow(GitWorkflow::open(&cwd))`. (chat is `crate::commands::chat`; use `super::build_permission_gate`/`super::build_sandbox`/`super::build_network_sandbox`.)
- `Agent` has `cancel_token()`, `session_id()`, `session()`, `clear_session()`, `run(&mut self,&str)`, `set_model_override`, `set_reasoning_effort`, `set_sandbox`, `set_permission_gate`, `set_network_sandbox`.
- `handle_slash_command(input, bg_manager, agent, bg_tx)` currently takes `agent: &Arc<Mutex<Agent>>`. Main loop + Ctrl-C in `chat/mod.rs:119-132, 811-916`. Setter lock sites: `chat/mod.rs:124, 301, 344, 488, 508, 539, 595, 620, 638, 645, 662, 671, 674, 726, 874, 1053` and across `handlers.rs`.

---

## File Structure

- **Modify** `crates/cli/src/commands/chat/mod.rs` — `ReplState`, `ChatAgentFactory`, `chat()` startup, main run loop, Ctrl-C, the in-mod.rs setter handlers.
- **Modify** `crates/cli/src/commands/chat/handlers.rs` — `handle_slash_command` signature + all handlers take `&ReplState`; `/clear`, `/resume`, `/bg` rewritten.

---

### Task 1: REPL rewire to SessionManager (atomic)

This is an atomic refactor: once the single `agent` is removed, every caller must move to `ReplState` in the same task. Apply Steps 1–7, then compile once.

**Files:** `crates/cli/src/commands/chat/mod.rs`, `crates/cli/src/commands/chat/handlers.rs`

- [ ] **Step 1: ChatAgentFactory + ReplState (mod.rs, near top of the chat module fns)**

Add (after the `use`/imports, before `pub async fn chat`):
```rust
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use dtcloud_code_core::error::Result as CoreResult;

/// Builds a fully-configured REPL agent per session_id (replicates today's
/// `chat()` assembly, incl. git_workflow which serve/feishu factories omit).
pub struct ChatAgentFactory {
    pub provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
    pub system_prompt: String,
    pub yolo: bool,
    pub max_steps: u32,
    pub max_subagent_depth: u32,
    pub context_window: u32,
    pub auto_mode: bool,
}

impl AgentFactory for ChatAgentFactory {
    fn build(&self, session_id: &str) -> CoreResult<dtcloud_code_core::agent::Agent> {
        let agent_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: self.max_steps,
            system_prompt: self.system_prompt.clone(),
            session_id: session_id.to_string(),
            max_subagent_depth: self.max_subagent_depth,
            context_window: self.context_window,
            auto_mode: self.auto_mode,
        };
        let sandbox_mode = dtcloud_code_permission::SandboxMode::default();
        let approval_policy = dtcloud_code_permission::ApprovalPolicy::default();
        let mut agent =
            dtcloud_code_core::agent::Agent::new(self.provider.clone(), self.registry.clone(), agent_config);
        if let Some(gate) = super::build_permission_gate(&self.config, self.yolo, approval_policy, sandbox_mode) {
            agent = agent.with_permission_gate_arc(Some(gate));
        }
        agent = agent.with_sandbox(super::build_sandbox(&self.config, sandbox_mode));
        agent = agent.with_network_sandbox(super::build_network_sandbox(&self.config, sandbox_mode));
        agent = agent.with_subagent_capability(self.provider.clone(), self.registry.clone());
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd)));
        Ok(agent)
    }
}

/// REPL state: a per-session pool + the current foreground session id.
pub struct ReplState {
    pub manager: Arc<SessionManager>,
    pub current_sid: Arc<tokio::sync::Mutex<String>>,
}

impl ReplState {
    /// The foreground agent (routed by current_sid; built+revived on first use).
    pub async fn fg_agent(&self) -> CoreResult<Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>> {
        let sid = self.current_sid.lock().await.clone();
        self.manager.get_or_create(&sid).await
    }
    /// Create a fresh session and make it the foreground (used by /clear).
    pub async fn new_foreground(&self) -> CoreResult<String> {
        let (id, _agent) = self.manager.create_new().await?;
        *self.current_sid.lock().await = id.clone();
        Ok(id)
    }
    /// Switch foreground to an existing session id (/resume).
    pub async fn set_foreground(&self, id: &str) {
        *self.current_sid.lock().await = id.to_string();
    }
}
```
(Add `use std::sync::Arc;` if not already imported — it is, in mod.rs.)

- [ ] **Step 2: chat() startup — build factory + manager + ReplState + cancel slot**

In `chat()`, replace the agent-construction block (mod.rs ~42-117, from `let sandbox_mode = ...`/`let permission_gate = ...` through the `let agent: Arc<Mutex<Agent>> = Arc::new(Mutex::new(agent));` and the `restore_session()` block) with:

```rust
    // System prompt (vision notice + DTCloud context) — built once, shared by
    // every session's agent via the factory.
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }
    if let Some(ctx) = tokio::task::spawn_blocking(dtcloud_code_core::dtcloud::build_dtcloud_context)
        .await.ok().flatten()
    {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&ctx);
    }

    let factory = Arc::new(ChatAgentFactory {
        provider: provider.clone(),
        registry: registry.clone(),
        config: Arc::new(config.clone()),
        system_prompt,
        yolo,
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        max_subagent_depth: config.agent.max_subagent_depth,
        context_window: config.agent.context_window,
        auto_mode: auto || config.agent.auto_mode,
    });
    let manager = Arc::new(SessionManager::new(factory)); // single user: no cap

    // Initial foreground session: resume id, else fresh.
    let initial_sid = match resume {
        Some(id) => { ensure_session_exists(id)?; id.to_string() }
        None => dtcloud_code_core::session_store::new_session_id(),
    };
    let state = Arc::new(ReplState {
        manager: manager.clone(),
        current_sid: Arc::new(tokio::sync::Mutex::new(initial_sid.clone())),
    });
    // Prime the foreground agent (build + revive history) so the welcome/title
    // path has it ready; errors here are non-fatal.
    let _ = state.fg_agent().await;

    // Cancel: a shared mutable slot holding the current foreground agent's
    // token, refreshed each loop iteration so Ctrl-C works across /clear switches.
    let current_cancel: Arc<std::sync::Mutex<tokio_util::sync::CancellationToken>> =
        Arc::new(std::sync::Mutex::new(
            state.fg_agent().await.ok().map(|a| a.cancel_token())
                .unwrap_or_else(tokio_util::sync::CancellationToken::new),
        ));
    let cancel = tokio_util::sync::CancellationToken::new();
    let cancel_clone = cancel.clone();
    let cc_for_handler = current_cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
        if let Ok(t) = cc_for_handler.lock() { t.cancel(); }
    })?;
```
(`provider`, `registry`, `provider_entry`, `config`, `resume` are bound above this block — keep those. The old `permission_gate`, `session_id`, `agent_config`, `agent`, `agent_cancel` locals are removed; downstream uses of `agent` become `state` uses in the following steps. `unwrap_or_default()` on the token: `CancellationToken::default()` exists — verify; if not, construct via `tokio_util::sync::CancellationToken::new()`.)

- [ ] **Step 3: main run loop — use fg_agent + refresh cancel slot**

In the main run block (mod.rs ~811-850), replace `let mut agent = agent.lock().await;` and the run + read-back with the foreground agent, and refresh the cancel slot each iteration. Concretely, change:
```rust
        let (sid_for_title, _run_errored, run_cancelled) = {
            let mut agent = agent.lock().await;
```
to:
```rust
        let (sid_for_title, _run_errored, run_cancelled) = {
            let fg = match state.fg_agent().await {
                Ok(a) => a,
                Err(e) => { eprintln!("\n\x1b[31m错误:\x1b[0m {e}"); continue; }
            };
            // Refresh the Ctrl-C slot to this turn's agent token.
            if let Ok(mut slot) = current_cancel.lock() { *slot = fg.cancel_token(); }
            let mut agent = fg.lock().await;
```
(Keep the rest — `agent.run(&input).await`, the spinner, `agent.session_id()`, `agent.session()`, `drop(agent)` — unchanged; `agent` is now the foreground guard.)

And the title-generation read-back (mod.rs ~874 `let msgs = agent.lock().await.session()...`) becomes:
```rust
            let msgs = match state.fg_agent().await { Ok(a) => a, Err(_) => continue }.lock().await.session().messages().to_vec();
```

- [ ] **Step 4: /bg decoupling (handlers.rs + auto-distill in mod.rs)**

In `handlers.rs`, change `handle_bg_command`'s spawn site (handlers.rs ~405) from passing the shared agent to creating a fresh-session agent:
```rust
    // Fresh session so the background task runs decoupled from the foreground
    // (doesn't block the REPL, doesn't pollute the main conversation).
    let bg_agent = match state.manager.create_new().await {
        Ok((_id, a)) => a,
        Err(e) => { eprintln!("\x1b[31mbg 创建会话失败: {e}\x1b[0m"); return; }
    };
    let id = bg_manager.spawn(rest.to_string(), bg_agent, bg_tx.clone());
```
(`handle_bg_command` now takes `state: &ReplState` instead of `agent: &Arc<Mutex<Agent>>` — see Step 6.)

In `mod.rs` auto-distill (mod.rs ~195), same change: replace `bg_manager.spawn(task, agent.clone(), bg_tx.clone())` with a fresh-session agent:
```rust
                    match state.manager.create_new().await {
                        Ok((_id, bg_agent)) => {
                            let id = bg_manager.spawn(task, bg_agent, bg_tx.clone());
                            // ... existing eprintln about auto-distill ...
                        }
                        Err(e) => eprintln!("\x1b[31mauto-distill 创建会话失败: {e}\x1b[0m"),
                    }
```
(Keep the surrounding `should_run` check + eprintln text.)

- [ ] **Step 5: /clear + /resume via ReplState (handlers.rs)**

`/clear` (handlers.rs ~53-59): replace `agent.lock().clear_session()` with a fresh foreground session:
```rust
        "/clear" => {
            match state.new_foreground().await {
                Ok(_) => eprintln!("\x1b[36m对话已清除（新会话）。\x1b[0m"),
                Err(e) => eprintln!("\x1b[31m清除失败: {e}\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
```
`/resume` (handlers.rs ~281-): the branch currently locks the agent + `load_session_from`. Replace with `state.set_foreground(id)` (the manager revives history on next `fg_agent()`). Find the `/resume` arm; replace its agent-lock + load block with:
```rust
            state.set_foreground(id).await;
            eprintln!("\x1b[36m已切换到会话 {id}（历史将按需载入）。\x1b[0m");
```
(Remove the old `let mut a = agent.lock(); a.load_session_from(id)` lines. Keep the `/sessions` listing handler as-is — it reads session_store directly, not the agent.)

- [ ] **Step 6: handle_slash_command signature + setter sweep**

Change `handle_slash_command` (handlers.rs:6-11) signature: replace `agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>` with `state: &std::sync::Arc<ReplState>` (export `ReplState` from `chat/mod.rs` as `pub`).

**Mechanical sweep (uniform transform).** For every handler/line that did `agent.lock().await.<method>(...)` on the FOREGROUND agent, replace with the foreground agent via `state.fg_agent()`:
- Pattern: `agent.lock().await.set_mode_override(...)` / `set_sandbox(...)` / `set_permission_gate(...)` / `set_network_sandbox(...)` / `model_override()` / `reasoning_effort()` / `set_reasoning_effort(...)` / `git_workflow` reads / `session()` reads / `context_stats()` / `compact_*` etc. → `state.fg_agent().await?.lock().await.<method>(...)`.
- Site list (apply at each): `handlers.rs` `/mode`, `/agent`, `/plan`, `/model`, `/effort`, `/add-dir`, `/cost`, `/context`, `/undo`, `/diff`, `/changes`, `/discard`, `/compact`, `/webui` arms that lock the agent; and `mod.rs` setter handlers at lines ~301, 344, 488, 508, 539, 595, 620, 638, 645, 662, 671, 674, 726, 1053.
- For read-only probes that today do `agent.lock().await.X` and immediately drop the guard, the transform is `state.fg_agent().await.ok()?.lock().await.X` (or `.unwrap()`) depending on context; prefer `?` where the enclosing fn returns Result, else log+return on error.
- `/compact` already uses the lock-split `compact_plan`/`compact_apply` helpers — those call `state.fg_agent()` for both phases (the helper takes the agent; resolve it via `state.fg_agent().await?` once at the top of the `/compact` arm and pass it through). Keep the three-phase structure intact.

Because `state` is `Arc<ReplState>`, pass `state.clone()` (cheap) or `&state` into `handle_slash_command` per the call site (mod.rs:803).

- [ ] **Step 7: compile + test + commit**

Run: `cargo check -p dtcloud-code-cli --all-targets 2>&1 | tail -15` — fix until clean. Common issues: a leftover `agent` reference (replace per Step 6), `ReplState` not `pub`, unused imports (`tokio::sync::Mutex` if no longer used — but `current_sid` uses it, so keep). The `chat()` function no longer returns/uses the old `agent` local — remove it.

Run: `cargo test -p dtcloud-code-cli 2>&1 | rg 'test result|FAILED|error\['` — all green (existing tests must not regress; if a test referenced the old `AppState`/agent shape, update minimally).

Factory correctness is covered by `cargo check` (the `build` fn compiles and is type-correct) + integration via the manager during manual verification — consistent with P2/P3, which also did not add a dedicated factory unit test (the heavy provider/registry/config fixtures make a meaningful unit test low-value). Do NOT add an empty/no-op test.

Commit: `git add crates/cli/src/commands/chat/mod.rs crates/cli/src/commands/chat/handlers.rs && git commit -m "feat(chat): REPL via SessionManager — /bg decoupled (fresh session), /clear+/resume routed"`

---

### Task 2: Final verification + tech-debt doc

- [ ] **Step 1: workspace check + cli tests**

`cargo check --workspace --all-targets 2>&1 | tail -5` — clean.
`cargo test -p dtcloud-code-cli 2>&1 | rg 'test result'` — all ok, 0 failed.

- [ ] **Step 2: manual verification notes (human)**

Document: `/bg <long task>` no longer freezes the REPL (foreground can run concurrently); `/bg` exchange does NOT appear in the main conversation history; `/clear` starts a fresh conversation; `/resume <id>` revives history; Ctrl-C interrupts the current turn (incl. right after `/clear`).

- [ ] **Step 3: tech-debt doc — mark P4 complete + close §1-b**

Update `docs/REMAINING_TECH_DEBT.md` §1-b: mark P4 complete; note the whole 1-b item (Mutex<Agent> decoupling) is now resolved across all runtimes. Commit.

---

## P4 Done Definition

- REPL uses `ReplState { manager, current_sid }`; `ChatAgentFactory` (incl. git_workflow).
- `/bg` + auto-distill run on fresh sessions (decoupled); `/clear` creates fresh foreground; `/resume` switches; Ctrl-C works across switches.
- `cargo check --workspace` + `cargo test -p dtcloud-code-cli` green.
- `/bg` non-blocking + non-polluting verified manually.

## Out of scope

- `/new`/`/resume` simultaneous multi-session interaction UI (REPL is single-current-session by design).
- Anything beyond the REPL runtime.
