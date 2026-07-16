# SessionManager (P1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add `core::session_manager::SessionManager` — a per-session agent pool (`HashMap<SessionId, Arc<Mutex<Agent>>>`) so different sessions run turns concurrently while each session serializes internally, without changing `Agent::run(&mut self)`.

**Architecture:** Replace the single global `Arc<Mutex<Agent>>` (shared across all sessions in a runtime) with a pool that hands out one `Arc<Mutex<Agent>>` per session_id. Callers keep today's pattern (`mgr.get_or_create(id).await?.lock().await.run(...)`); only the lock granularity changes. Build/revive uses double-checked locking so concurrent first-requests for one id create exactly one agent.

**Tech Stack:** Rust, tokio (`tokio::sync::Mutex`, `tokio::task::spawn_blocking`), existing `crate::session_store`, existing `crate::agent::Agent`.

## Global Constraints

- **Do NOT modify `Agent` or `Agent::run`.** P1 is purely additive in `core::session_manager`.
- Follow existing patterns: `Result`/`CoreError` from `crate::error`; session_store calls wrapped in `spawn_blocking` where they'd block; best-effort persistence never fails the agent (matches `persist_message`/memory crate philosophy).
- Persistence is **zero-change**: `Agent::persist_message` already keys by `config.session_id`. The factory just sets `config.session_id = id`.
- Tests must be **deterministic** (no wall-clock-timing flakiness): use `tokio::time::timeout` to assert lock-acquisition latency, `AtomicU32` to count builds.
- One combined `tokio::sync::Mutex<PoolState>` guards both the agent map and last-access map atomically (refinement of the spec's two-mutex sketch — public API unchanged).
- Every task ends with `cargo test -p dtcloud-code-core <module>` green + a commit.

**Key facts already verified (use these exact signatures):**
- `Agent::new(provider: Arc<dyn Provider>, registry: Arc<Registry>, config: AgentConfig) -> Agent` (`crates/core/src/agent/mod.rs`).
- `AgentConfig { max_steps, system_prompt, session_id, max_subagent_depth, context_window, auto_mode }`.
- `agent.load_session_from(id: &str) -> Result<()>` (revives history; preserves system prompt; no-op on empty) — `agent/mod.rs:1728`.
- `session_store::new_session_id() -> String`, `session_store::delete_session(id: &str) -> std::io::Result<()>`.
- Test helpers: `crate::provider::MockProvider::new("mock", "mock-model")`, `crate::tool::Registry::new()`.

---

## File Structure

- **Create** `crates/core/src/session_manager.rs` — `AgentFactory` trait, `SessionManager`, `PoolState`. All P1 logic + tests live here.
- **Modify** `crates/core/src/lib.rs` — add `pub mod session_manager;`.

No other files change in P1.

---

### Task 1: Scaffold + `AgentFactory` trait + `get_or_create` (identity & race)

**Files:**
- Create: `crates/core/src/session_manager.rs`
- Modify: `crates/core/src/lib.rs:27` (insert module declaration)

**Interfaces:**
- Produces: `pub trait AgentFactory { fn build(&self, session_id: &str) -> Result<Agent>; }`, `pub struct SessionManager`, `SessionManager::new(factory) -> Self`, `SessionManager::with_max_sessions(factory, max) -> Self`, `pub async fn get_or_create(&self, session_id: &str) -> Result<Arc<Mutex<Agent>>>`, `pub async fn ids(&self) -> Vec<String>`.
- Consumes: `crate::agent::Agent`, `crate::error::{CoreError, Result}`, `crate::session_store`.

- [ ] **Step 1: Write the failing tests (identity + race)**

Create `crates/core/src/session_manager.rs` with the test module first (implementation stubs will be filled in Step 3):

```rust
//! Per-session agent pool: one `Arc<Mutex<Agent>>` per session_id so different
//! sessions run turns concurrently (each session still serializes internally).
//! See `docs/superpowers/specs/2026-07-16-session-manager-design.md`.

use crate::agent::Agent;
use crate::error::{CoreError, Result};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::Mutex;

/// Each runtime supplies this to build a fully-configured agent bound to
/// `session_id` (gates, webhooks, git_workflow, shared Arc'd provider/registry).
/// Only sets `config.session_id`; revival of persisted history is the manager's
/// job (done in Task 2 via `load_session_from`).
pub trait AgentFactory: Send + Sync {
    fn build(&self, session_id: &str) -> Result<Agent>;
}

struct PoolState {
    agents: HashMap<String, Arc<Mutex<Agent>>>,
    last_access: HashMap<String, Instant>,
}

pub struct SessionManager {
    factory: Arc<dyn AgentFactory>,
    state: Mutex<PoolState>,
    max_sessions: Option<usize>,
}

impl SessionManager {
    pub fn new(factory: Arc<dyn AgentFactory>) -> Self {
        Self {
            factory,
            state: Mutex::new(PoolState {
                agents: HashMap::new(),
                last_access: HashMap::new(),
            }),
            max_sessions: None,
        }
    }

    pub fn with_max_sessions(factory: Arc<dyn AgentFactory>, max: usize) -> Self {
        let mut mgr = Self::new(factory);
        mgr.max_sessions = Some(max);
        mgr
    }

    pub async fn ids(&self) -> Vec<String> {
        self.state.lock().await.agents.keys().cloned().collect()
    }

    pub async fn get_or_create(&self, session_id: &str) -> Result<Arc<Mutex<Agent>>> {
        // Fast path under the lock.
        {
            let mut state = self.state.lock().await;
            if let Some(arc) = state.agents.get(session_id) {
                state
                    .last_access
                    .insert(session_id.to_string(), Instant::now());
                return Ok(Arc::clone(arc));
            }
        }
        // Slow path (rare — once per session lifetime): build outside the lock.
        let agent = self.factory.build(session_id)?;
        let arc = Arc::new(Mutex::new(agent));
        // Re-check: a concurrent creator may have inserted one already.
        let mut state = self.state.lock().await;
        if let Some(existing) = state.agents.get(session_id) {
            return Ok(Arc::clone(existing)); // discard our build
        }
        state
            .agents
            .insert(session_id.to_string(), Arc::clone(&arc));
        state
            .last_access
            .insert(session_id.to_string(), Instant::now());
        Ok(arc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentConfig;
    use crate::provider::{MockProvider, Provider};
    use crate::tool::Registry;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Test factory: builds a minimal mock agent, counts builds for the race test.
    struct CountingFactory {
        builds: AtomicU32,
    }

    impl CountingFactory {
        fn new() -> Self {
            Self {
                builds: AtomicU32::new(0),
            }
        }
        fn builds(&self) -> u32 {
            self.builds.load(Ordering::SeqCst)
        }
    }

    impl AgentFactory for CountingFactory {
        fn build(&self, session_id: &str) -> Result<Agent> {
            self.builds.fetch_add(1, Ordering::SeqCst);
            let provider: Arc<dyn Provider> = Arc::new(MockProvider::new("mock", "mock-model"));
            let registry = Arc::new(Registry::new());
            let config = AgentConfig {
                max_steps: 1,
                system_prompt: String::new(),
                session_id: session_id.to_string(),
                max_subagent_depth: 0,
                context_window: 0,
                auto_mode: false,
            };
            Ok(Agent::new(provider, registry, config))
        }
    }

    #[tokio::test]
    async fn get_or_create_returns_same_arc_for_same_id() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("s1").await.unwrap();
        let b = mgr.get_or_create("s1").await.unwrap();
        assert!(
            Arc::ptr_eq(&a, &b),
            "same id must return identical Arc (no second agent)"
        );
        assert_eq!(mgr.ids().await.len(), 1);
    }

    #[tokio::test]
    async fn get_or_create_race_builds_exactly_once() {
        // Concurrent first-requests for one id must create exactly one agent
        // (the double-check prevents history-diverging duplicate builds), and
        // every racer must observe that single agent.
        let factory = Arc::new(CountingFactory::new());
        // SessionManager isn't Clone, so share one via Arc<SessionManager>.
        let mgr = Arc::new(SessionManager::new(factory.clone()));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let mgr = mgr.clone();
            handles.push(tokio::spawn(async move {
                mgr.get_or_create("race").await.unwrap()
            }));
        }
        let mut arcs = Vec::new();
        for h in handles {
            arcs.push(h.await.unwrap());
        }
        assert_eq!(
            factory.builds(),
            1,
            "concurrent first-requests must build exactly once"
        );
        for a in &arcs[1..] {
            assert!(
                Arc::ptr_eq(&arcs[0], a),
                "all racers must share one agent"
            );
        }
    }
}
```
- [ ] **Step 2: Register the module**

Add the module to `crates/core/src/lib.rs`. Insert after line 38 (`pub mod session;`):

```rust
pub mod session_manager;
```

- [ ] **Step 3: Run the tests**

Run: `cargo test -p dtcloud-code-core session_manager 2>&1 | tail -20`
Expected: both tests PASS (identity + race-builds-once, all racers share one agent).

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/session_manager.rs crates/core/src/lib.rs
git commit -m "feat(core): SessionManager skeleton + get_or_create (identity & race invariants)"
```

---

### Task 2: `create_new` + history revival

**Files:**
- Modify: `crates/core/src/session_manager.rs` (add `create_new`, wire revival into `get_or_create`)

**Interfaces:**
- Produces: `pub async fn create_new(&self) -> Result<(String, Arc<Mutex<Agent>>)>`.
- Consumes: `session_store::new_session_id`, `Agent::load_session_from`.

- [ ] **Step 1: Wire revival into `get_or_create` (best-effort, never fail the request)**

In `get_or_create`, change the slow-path build line from:

```rust
        let agent = self.factory.build(session_id)?;
        let arc = Arc::new(Mutex::new(agent));
```

to:

```rust
        let mut agent = self.factory.build(session_id)?;
        // Revive persisted history for this session (best-effort: a store error
        // degrades to a fresh session, never fails get_or_create). Mirrors the
        // existing `/resume` path. Creation is rare, so one sync read here is
        // acceptable; load_session_from is no-op on an empty store.
        if let Err(e) = agent.load_session_from(session_id) {
            tracing::warn!(error = %e, session_id, "session history revive failed; starting fresh");
        }
        let arc = Arc::new(Mutex::new(agent));
```

- [ ] **Step 2: Write the failing test for revival**

Add to the `tests` module (uses an isolated HOME so session_store writes a temp DB — the established pattern from `memory_tools` tests). First add the imports at the top of the `tests` module:

```rust
    use crate::message::Message;
    use std::sync::Mutex as StdMutex;
```

Then the helper + test:

```rust

    // Serialize HOME override across tests so the temp session_store DB doesn't race.
    static HOME_LOCK: StdMutex<()> = StdMutex::new(());

    struct ScopedHome {
        _guard: std::sync::MutexGuard<'static, ()>,
        prev: Option<String>,
        path: std::path::PathBuf,
    }

    impl ScopedHome {
        fn new(label: &str) -> Self {
            let guard = HOME_LOCK.lock().unwrap_or_else(|p| p.into_inner());
            let mut p = std::env::temp_dir().join(format!(
                "dtcloud-sm-{}-{}-{}",
                label,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            let _ = std::fs::create_dir_all(&p);
            p.push(".dtcloud-code");
            let _ = std::fs::create_dir_all(&p);
            let prev = std::env::var("HOME").ok();
            std::env::set_var("HOME", &p);
            Self {
                _guard: guard,
                prev,
                path: p,
            }
        }
    }

    impl Drop for ScopedHome {
        fn drop(&mut self) {
            match &self.prev {
                Some(v) => std::env::set_var("HOME", v),
                None => std::env::remove_var("HOME"),
            }
            let _ = std::fs::remove_dir_all(self.path.parent().unwrap());
        }
    }

    #[tokio::test]
    async fn get_or_create_revives_persisted_history() {
        let _h = ScopedHome::new("revive");
        // Pre-seed session_store for id "persisted".
        crate::session_store::append_message("persisted", &Message::user("hello-from-store"))
            .unwrap();

        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("persisted").await.unwrap();
        let g = agent.lock().await;
        let contents: Vec<&str> = g.session().messages().iter().map(|m| m.content.as_str()).collect();
        assert!(
            contents.contains(&"hello-from-store"),
            "revived session must contain the persisted message: {contents:?}"
        );
    }
```

- [ ] **Step 3: Run the revival test to verify it passes**

Run: `cargo test -p dtcloud-code-core session_manager::tests::get_or_create_revives_persisted_history 2>&1 | tail -20`
Expected: PASS. (If it fails, confirm `load_session_from` is being called — it should be, from Step 1.)

- [ ] **Step 4: Implement `create_new`**

Add this method to `impl SessionManager` (after `get_or_create`):

```rust
    /// Create a brand-new session: generate a fresh random id, build + pool the
    /// agent, and return `(id, agent)`. The caller (web UI / REPL) keeps the id.
    pub async fn create_new(&self) -> Result<(String, Arc<Mutex<Agent>>)> {
        let id = crate::session_store::new_session_id();
        let arc = self.get_or_create(&id).await?;
        Ok((id, arc))
    }
```

- [ ] **Step 5: Write + run the `create_new` test**

Add to the `tests` module:

```rust
    #[tokio::test]
    async fn create_new_returns_distinct_ids_and_agents() {
        let _h = ScopedHome::new("create");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let (id1, a1) = mgr.create_new().await.unwrap();
        let (id2, a2) = mgr.create_new().await.unwrap();
        assert_ne!(id1, id2, "new sessions get distinct ids");
        assert!(!Arc::ptr_eq(&a1, &a2), "new sessions get distinct agents");
        assert_eq!(mgr.ids().await.len(), 2);
    }
```

Run: `cargo test -p dtcloud-code-core session_manager 2>&1 | tail -20`
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/core/src/session_manager.rs
git commit -m "feat(core): SessionManager create_new + best-effort history revival"
```

---

### Task 3: `evict` + capacity (`ensure_capacity`) + `delete`

**Files:**
- Modify: `crates/core/src/session_manager.rs`

**Interfaces:**
- Produces: `pub async fn evict(&self, session_id: &str) -> bool`, `pub async fn delete(&self, session_id: &str) -> bool`, private `async fn ensure_capacity(&self, state: &mut PoolState)`.
- Consumes: `session_store::delete_session`.

- [ ] **Step 1: Wire `ensure_capacity` into `get_or_create`'s insert**

In `get_or_create`, just before `state.agents.insert(...)` (the new-session branch), call the capacity guard. Add the private method first:

```rust
    /// If the pool is at capacity, evict the oldest *idle* (lockable) session.
    /// All-busy ⇒ allow a temporary overshoot rather than interrupting a live turn.
    async fn ensure_capacity(&self, state: &mut PoolState) {
        let Some(max) = self.max_sessions else {
            return;
        };
        while state.agents.len() >= max {
            // Oldest session whose agent is currently lockable (idle).
            let victim = state
                .last_access
                .iter()
                .filter(|(id, _)| state.agents.get(*id).map_or(false, |a| a.try_lock().is_ok()))
                .min_by_key(|(_, t)| *t)
                .map(|(id, _)| id.clone());
            match victim {
                Some(id) => {
                    state.agents.remove(&id);
                    state.last_access.remove(&id);
                }
                None => break, // everyone busy → tolerate overshoot
            }
        }
    }
```

Then in `get_or_create`, change the new-session branch to:

```rust
        if let Some(existing) = state.agents.get(session_id) {
            return Ok(Arc::clone(existing)); // discard our build
        }
        self.ensure_capacity(&mut state).await;
        state
            .agents
            .insert(session_id.to_string(), Arc::clone(&arc));
        state
            .last_access
            .insert(session_id.to_string(), Instant::now());
        Ok(arc)
```

- [ ] **Step 2: Implement `evict`**

Add to `impl SessionManager`:

```rust
    /// Drop an idle session from the pool (keeps its persisted history in the
    /// store). Returns false if the session is absent or a turn is live on it.
    /// Live turns hold their own Arc clone, so a turn finishing after evict
    /// keeps its agent alive until it drops — evict never drops a live agent.
    pub async fn evict(&self, session_id: &str) -> bool {
        let mut state = self.state.lock().await;
        if let Some(arc) = state.agents.get(session_id) {
            if arc.try_lock().is_ok() {
                state.agents.remove(session_id);
                state.last_access.remove(session_id);
                return true;
            }
        }
        false
    }
```

- [ ] **Step 3: Implement `delete`**

Add to `impl SessionManager`:

```rust
    /// Fully remove a session: evict from the pool and delete its persisted
    /// history. Returns false (and deletes nothing) if a turn is live on it.
    pub async fn delete(&self, session_id: &str) -> bool {
        if !self.evict(session_id).await {
            return false; // busy or absent — caller may retry
        }
        let id = session_id.to_string();
        let _ = tokio::task::spawn_blocking(move || crate::session_store::delete_session(&id))
            .await;
        true
    }
```

- [ ] **Step 4: Write the eviction tests**

Add to the `tests` module:

```rust
    #[tokio::test]
    async fn evict_idle_session_succeeds() {
        let _h = ScopedHome::new("evict-idle");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let _ = mgr.get_or_create("idle").await.unwrap();
        assert!(mgr.evict("idle").await, "idle session must evict");
        assert!(mgr.ids().await.is_empty());
    }

    #[tokio::test]
    async fn evict_busy_session_is_skipped() {
        let _h = ScopedHome::new("evict-busy");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("busy").await.unwrap();
        let _guard = agent.lock().await; // simulate a live turn
        assert!(!mgr.evict("busy").await, "busy session must not evict");
        assert_eq!(mgr.ids().await.len(), 1, "busy session stays in pool");
    }

    #[tokio::test]
    async fn capacity_evicts_oldest_idle_and_allows_overshoot_when_busy() {
        let _h = ScopedHome::new("capacity");
        let mgr = SessionManager::with_max_sessions(Arc::new(CountingFactory::new()), 2);

        // Fill to capacity with idle sessions.
        let _ = mgr.get_or_create("a").await.unwrap();
        let _ = mgr.get_or_create("b").await.unwrap();
        // Adding a third evicts the oldest idle ("a").
        let _ = mgr.get_or_create("c").await.unwrap();
        let ids = mgr.ids().await;
        assert!(ids.contains(&"c".to_string()), "new session present");
        assert!(!ids.contains(&"a".to_string()), "oldest idle evicted");

        // Now hold locks on the two present sessions and add a fourth while busy.
        let b = mgr.get_or_create("b").await.unwrap();
        let c = mgr.get_or_create("c").await.unwrap();
        let _b_guard = b.lock().await;
        let _c_guard = c.lock().await;
        let _ = mgr.get_or_create("d").await.unwrap(); // nothing idle to evict
        assert!(
            mgr.ids().await.len() >= 3,
            "temporary overshoot allowed when all sessions busy"
        );
    }
```

- [ ] **Step 5: Run the eviction tests**

Run: `cargo test -p dtcloud-code-core session_manager 2>&1 | tail -25`
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add crates/core/src/session_manager.rs
git commit -m "feat(core): SessionManager evict/delete + idle-LRU capacity guard"
```

---

### Task 4: Concurrency invariants (cross-session parallel, same-session serialize) + final verification

**Files:**
- Modify: `crates/core/src/session_manager.rs` (tests only)

**Interfaces:**
- Consumes: everything from Tasks 1–3.

- [ ] **Step 1: Write deterministic cross-session + same-session tests**

Add to the `tests` module. These use `tokio::time::timeout` (not wall-clock deltas) so they're deterministic:

```rust
    use std::time::Duration;

    #[tokio::test]
    async fn different_sessions_do_not_contend() {
        let _h = ScopedHome::new("xsession");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("a").await.unwrap();
        let b = mgr.get_or_create("b").await.unwrap();

        // Hold session A's lock (simulate a live turn)…
        let _a_guard = a.lock().await;
        // …session B's lock must be acquirable without delay (no global contention).
        let b_guard =
            tokio::time::timeout(Duration::from_millis(50), b.lock()).await;
        assert!(b_guard.is_ok(), "different sessions must not contend on one another");
    }

    #[tokio::test]
    async fn same_session_serializes() {
        let _h = ScopedHome::new("ssession");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("a").await.unwrap();

        // Hold the lock…
        let _a_guard = a.lock().await;
        // …a second acquire on the SAME session must wait (time out).
        let again =
            tokio::time::timeout(Duration::from_millis(50), a.lock()).await;
        assert!(again.is_err(), "same session must serialize (second lock should wait)");
    }

    #[tokio::test]
    async fn turn_outlives_evict_via_arc_clone() {
        // A live turn holds an Arc clone; evict must not drop the agent mid-turn.
        let _h = ScopedHome::new("outlive");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("live").await.unwrap();
        let _guard = agent.lock().await; // turn in progress
        assert!(!mgr.evict("live").await, "can't evict mid-turn");
        // The Arc clone keeps the agent alive regardless:
        drop(_guard);
        assert!(mgr.evict("live").await, "evictable once idle");
    }
```

- [ ] **Step 2: Run the full session_manager test suite**

Run: `cargo test -p dtcloud-code-core session_manager 2>&1 | tail -25`
Expected: all PASS (identity, race, revive, create_new, evict-idle, evict-busy, capacity, xsession, ssession, outlive).

- [ ] **Step 3: Full workspace check + core tests**

Run: `cargo check --workspace --all-targets 2>&1 | tail -5`
Expected: `Finished` with no errors.

Run: `cargo test -p dtcloud-code-core 2>&1 | rg 'test result'`
Expected: all `test result: ok` lines, 0 failed.

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/session_manager.rs
git commit -m "test(core): SessionManager concurrency invariants (cross-session parallel, same-session serialize)"
```

---

## P1 Done Definition

- `core::session_manager::{SessionManager, AgentFactory}` shipped, exported from `lib.rs`.
- All Task 1–4 tests green; `cargo check --workspace --all-targets` clean; `cargo test -p dtcloud-code-core` green.
- `Agent` and `Agent::run` untouched.
- No runtime wired to the manager yet (that's P2–P4) — production behavior unchanged.

## Out of scope (separate specs)

- **P2 serve**: session_id HTTP protocol + web UI tracking + per-session turn/cancel registry (replace the global `webui::CURRENT_TURN`).
- **P3 feishu**: route by Feishu `chat_id`/`open_id`.
- **P4 chat REPL**: `/new` + `/resume` as real concurrent agents.
