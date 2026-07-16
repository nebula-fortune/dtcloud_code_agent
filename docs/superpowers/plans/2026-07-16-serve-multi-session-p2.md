# serve 多 session 接线（P2）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]` checkboxes.

**Goal:** Wire the `serve` web runtime to P1's `SessionManager` — per-`session_id` agent routing (cross-session turn concurrency), per-session cancel/mode, `X-Session-Id` header protocol, `POST /api/session/new`, and minimal SPA + inline-HTML frontend that threads `session_id`.

**Architecture:** Replace `AppState`'s single `Arc<Mutex<Agent>>` with `Arc<SessionManager>`. A `ServeAgentFactory` builds a fully-configured agent per `session_id` (same gates/sandbox/subagent as today). Replace the global `CURRENT_TURN` with a per-session `JoinHandle` map. All session-bearing endpoints read `X-Session-Id` and route via `manager.get_or_create(id)`.

**Tech Stack:** Rust (axum, tokio), React/TS SPA (Vite, vitest), vanilla-JS inline HTML.

## Global Constraints

- **Do NOT modify `Agent`/`Agent::run` or P1's `SessionManager` API.** P2 only wires serve.
- `X-Session-Id` header is REQUIRED on session-bearing endpoints; missing → `400`. No implicit session creation on those endpoints.
- `POST /api/session/new` is the only session-creating endpoint (uses `SessionManager::create_new`).
- Pool cap: `SessionManager::with_max_sessions(factory, 32)`.
- Per-session cancel: `abort_turn(session_id)` aborts only that session's turn; a new turn on the same session aborts the previous (preserves today's semantics); other sessions are untouched.
- Backend tests are deterministic (real spawned sleep tasks + `is_finished()` for abort; no wall-clock assertions).
- Every backend task ends with `cargo check -p dtcloud-code-cli --all-targets` + `cargo test -p dtcloud-code-cli` green. Frontend task ends with `npm run build` + `npm test` green.

**Verified facts (use verbatim):**
- P1 API (`crates/core/src/session_manager.rs`): `pub trait AgentFactory: Send + Sync { fn build(&self, session_id: &str) -> crate::error::Result<Agent>; }`; `SessionManager::with_max_sessions(Arc<dyn AgentFactory>, usize) -> Self`; `async fn get_or_create(&self, id: &str) -> Result<Arc<Mutex<Agent>>>`; `async fn create_new(&self) -> Result<(String, Arc<Mutex<Agent>>)>`.
- `Agent::new(provider, registry, config) -> Agent` (infallible); builders return `Agent`.
- `super::build_permission_gate(&config, yolo, approval, sandbox)`, `super::build_sandbox(&config, sandbox)`, `super::build_network_sandbox(&config, sandbox)` exist (used in today's `serve()`).
- `Agent` has `session_id()`, `session()`, `run(&mut self, &str)`, `token_usage()`, `swap_chunk_sender`, `set_permission_gate`, `set_sandbox`, `set_network_sandbox`.
- SPA: `useChat()` in `webui/src/hooks/useChat.ts` calls `fetchHistory()`, `streamChat(text, signal)`, `cancelChat()` from `webui/src/lib/api.ts`; `ChatPanel` (`webui/src/components/chat/ChatPanel.tsx`) calls `useChat()`; `App.tsx` renders `<ChatPanel />`. Build: `npm run build` (= `tsc --noEmit && vite build`); test: `npm test` (= `vitest run`). Test mock at `webui/src/hooks/__tests__/useChat.test.ts`.

---

## File Structure

- **Modify** `crates/cli/src/webui.rs` — replace global `CURRENT_TURN` with per-session `TURNS` map.
- **Modify** `crates/cli/src/commands/serve.rs` — `ServeAgentFactory`, `AppState` (`agent`→`manager`), `serve()` refactor, `X-Session-Id` helper, `/api/session/new`, rewrite 5 handlers, route registration.
- **Modify** `webui/src/lib/api.ts` — session-id param + header + `newSession()`.
- **Create** `webui/src/hooks/useSession.ts` — localStorage + `newSession()` lifecycle.
- **Modify** `webui/src/hooks/useChat.ts` — `useChat(sessionId)`.
- **Modify** `webui/src/hooks/__tests__/useChat.test.ts` — pass sessionId, update mocks.
- **Modify** `webui/src/App.tsx` + `webui/src/components/chat/ChatPanel.tsx` — wire session + New button + key-remount.
- **Modify** `crates/cli/src/commands/serve.rs` inline `INDEX_HTML` — localStorage + header.

---

### Task 1: Backend — SessionManager wiring + per-session turn registry

**Files:**
- Modify: `crates/cli/src/webui.rs`, `crates/cli/src/commands/serve.rs`

**Interfaces:**
- Consumes: P1 `SessionManager`, `AgentFactory`; `Agent` accessors.
- Produces: `AppState { manager, registry, config }`, `ServeAgentFactory`, webui `set_turn/clear_turn/abort_turn(session_id)`, `POST /api/session/new`, `X-Session-Id`-aware handlers.

- [ ] **Step 1: webui.rs — per-session turn registry**

Replace the `CURRENT_TURN` block (the `static CURRENT_TURN` + `set_current_turn` + `clear_current_turn` + `abort_current_turn` functions, webui.rs:116-141) with:

```rust
/// Per-session running-turn handles. Keyed by session_id: each session can have
/// one in-flight turn; a new turn on a session aborts that session's previous
/// turn. Other sessions are untouched — this is what lets different sessions
/// run concurrently while each serializes internally.
static TURNS: Mutex<HashMap<String, tokio::task::JoinHandle<()>>> = Mutex::new(HashMap::new());

/// Record a new turn for `session_id`, aborting any previous turn for THAT
/// session only (other sessions keep running).
pub fn set_turn(session_id: &str, handle: tokio::task::JoinHandle<()>) {
    let mut guard = TURNS.lock().unwrap();
    if let Some(old) = guard.remove(session_id) {
        old.abort();
    }
    guard.insert(session_id.to_string(), handle);
}

/// Clear a session's turn handle (called when its turn completes).
pub fn clear_turn(session_id: &str) {
    TURNS.lock().unwrap().remove(session_id);
}

/// Abort the in-flight turn for `session_id`, if any (used by /api/chat/cancel).
pub fn abort_turn(session_id: &str) {
    if let Some(handle) = TURNS.lock().unwrap().remove(session_id) {
        handle.abort();
    }
}
```

`HashMap` is already imported (`use std::collections::HashMap;` at webui.rs:20). Keep the rest of webui.rs (auth, assets) unchanged.

- [ ] **Step 2: webui.rs — add turn-registry unit tests**

Append to webui.rs `#[cfg(test)] mod tests`:

```rust
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn same_session_replace_aborts_previous_turn() {
        // A previous turn on the same session must be aborted when a new one is set.
        let done1 = Arc::new(AtomicBool::new(false));
        let d1 = done1.clone();
        let h1 = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            d1.store(true, Ordering::SeqCst);
        });
        super::set_turn("s1", h1);
        // Give the scheduler a moment, then replace with a no-op handle.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let h2 = tokio::spawn(async {});
        super::set_turn("s1", h2);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!done1.load(Ordering::SeqCst), "previous same-session turn must have been aborted");
        super::clear_turn("s1");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn abort_turn_is_session_scoped() {
        // Aborting session B must not touch session A's running turn.
        let a_done = Arc::new(AtomicBool::new(false));
        let a = a_done.clone();
        let ha = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            a.store(true, Ordering::SeqCst);
        });
        super::set_turn("A", ha);
        let hb = tokio::spawn(async {});
        super::set_turn("B", hb);
        super::abort_turn("B"); // cancel only B
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(a_done.load(Ordering::SeqCst), "session A turn must survive abort of session B");
        super::clear_turn("A");
    }
```

Add the imports these tests need at the top of the test module (they likely need `use std::sync::Arc; use std::sync::atomic::{AtomicBool, Ordering}; use std::time::Duration;`). Add inside `mod tests { ... }`:
```rust
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
```

Run: `cargo test -p dtcloud-code-cli webui 2>&1 | tail -20` — expect the new turn tests PASS (existing token tests still pass).

- [ ] **Step 3: serve.rs — ServeAgentFactory + AppState + imports**

At the top of `crates/cli/src/commands/serve.rs`, add to imports:
```rust
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use dtcloud_code_core::error::{CoreError, Result as CoreResult};
```

Add the factory + new AppState (replace the existing `AppState` struct at serve.rs:7-14):
```rust
/// Builds a fully-configured agent per session_id, replicating the assembly
/// done by today's `serve()` startup. Captured deps are Arc-cloned per agent.
pub struct ServeAgentFactory {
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

impl AgentFactory for ServeAgentFactory {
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
        let mut agent = dtcloud_code_core::agent::Agent::new(
            self.provider.clone(),
            self.registry.clone(),
            agent_config,
        );
        if let Some(gate) =
            super::build_permission_gate(&self.config, self.yolo, approval_policy, sandbox_mode)
        {
            agent = agent.with_permission_gate_arc(Some(gate));
        }
        agent = agent.with_sandbox(super::build_sandbox(&self.config, sandbox_mode));
        agent = agent.with_network_sandbox(super::build_network_sandbox(&self.config, sandbox_mode));
        agent = agent.with_subagent_capability(self.provider.clone(), self.registry.clone());
        Ok(agent)
    }
}

/// Shared state for the web server: a per-session agent pool (no single global agent).
#[derive(Clone)]
pub struct AppState {
    pub manager: Arc<SessionManager>,
    pub registry: Arc<dtcloud_code_core::tool::Registry>,
    pub config: Arc<dtcloud_code_config::Config>,
}
```

- [ ] **Step 4: serve.rs — X-Session-Id helper + session/new handler**

Add (after the factory):
```rust
/// Header name carrying the session id for session-bearing endpoints.
const SESSION_HEADER: &str = "x-session-id";

/// Extract the required `X-Session-Id` header, or return a 400 error response.
fn require_session_id(headers: &axum::http::HeaderMap) -> Result<String, axum::Json<serde_json::Value>> {
    headers
        .get(SESSION_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| axum::Json(serde_json::json!({ "error": "missing X-Session-Id" })))
}

/// Create a new session. POST /api/session/new -> { "session_id": "..." }.
async fn new_session_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
) -> axum::Json<serde_json::Value> {
    match state.manager.create_new().await {
        Ok((id, _agent)) => axum::Json(serde_json::json!({ "session_id": id })),
        Err(e) => axum::Json(serde_json::json!({ "error": format!("{e}") })),
    }
}
```

Add a unit test for the helper at the bottom of serve.rs `#[cfg(test)] mod tests`:
```rust
    #[test]
    fn require_session_id_present_and_missing() {
        let mut h = axum::http::HeaderMap::new();
        assert!(require_session_id(&h).is_err(), "missing header must error");
        h.insert("x-session-id", "abc".parse().unwrap());
        assert_eq!(require_session_id(&h).unwrap(), "abc");
        // whitespace-only is treated as missing
        let mut h2 = axum::http::HeaderMap::new();
        h2.insert("x-session-id", "  ".parse().unwrap());
        assert!(require_session_id(&h2).is_err());
    }
```

- [ ] **Step 5: serve.rs — rewrite the 5 session-bearing handlers**

Replace `chat_handler` with (note: now reads the header, routes via manager, returns 400/500 on errors):
```rust
async fn chat_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let session_id = match require_session_id(&headers) {
        Ok(id) => id,
        Err(e) => return e, // 400-shaped json error
    };
    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("");
    if message.trim().is_empty() {
        return axum::Json(serde_json::json!({ "reply": "", "error": "empty message" }));
    }
    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => return axum::Json(serde_json::json!({ "reply": "", "error": format!("{e}") })),
    };
    let mut agent = agent.lock().await;
    let sid = agent.session_id().to_string();
    match agent.run(message).await {
        Ok(()) => {
            let reply = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| matches!(m.role, dtcloud_code_core::message::Role::Assistant))
                .map(|m| m.content.clone())
                .unwrap_or_default();
            let (prompt, completion) = (agent.token_usage().0, agent.token_usage().1);
            axum::Json(serde_json::json!({
                "reply": reply,
                "session_id": sid,
                "usage": { "prompt_tokens": prompt, "completion_tokens": completion }
            }))
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            axum::Json(serde_json::json!({ "reply": "", "error": "cancelled" }))
        }
        Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
            axum::Json(serde_json::json!({ "reply": "", "error": "max steps exceeded" }))
        }
        Err(e) => axum::Json(serde_json::json!({ "reply": "", "error": format!("{e}") })),
    }
}
```

Replace `history_handler` with:
```rust
async fn history_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> axum::Json<serde_json::Value> {
    let session_id = match require_session_id(&headers) {
        Ok(id) => id,
        Err(e) => return e,
    };
    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => return axum::Json(serde_json::json!({ "error": format!("{e}") })),
    };
    let agent = agent.lock().await;
    let messages: Vec<serde_json::Value> = agent
        .session()
        .messages()
        .iter()
        .filter(|m| matches!(m.role, dtcloud_code_core::message::Role::User | dtcloud_code_core::message::Role::Assistant))
        .map(|m| serde_json::json!({
            "role": match m.role {
                dtcloud_code_core::message::Role::User => "user",
                dtcloud_code_core::message::Role::Assistant => "assistant",
                _ => "system",
            },
            "content": m.content,
        }))
        .collect();
    axum::Json(serde_json::json!({ "session_id": agent.session_id(), "messages": messages }))
}
```

Replace `post_mode_handler` signature to read the header (keep the body of the `Ok(Some(preset))` arm, but operate on the per-session agent). Replace the whole function with:
```rust
async fn post_mode_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::Json<serde_json::Value> {
    let session_id = match require_session_id(&headers) {
        Ok(id) => id,
        Err(e) => return e,
    };
    let mode_name = body.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    match dtcloud_code_permission::parse_mode_command(mode_name) {
        Ok(Some(preset)) => {
            let agent = match state.manager.get_or_create(&session_id).await {
                Ok(a) => a,
                Err(e) => return axum::Json(serde_json::json!({ "ok": false, "error": format!("{e}") })),
            };
            let mut agent = agent.lock().await;
            if let Some(gate) = super::build_permission_gate(&state.config, false, preset.approval, preset.sandbox) {
                agent.set_permission_gate(Some(gate));
            }
            agent.set_sandbox(super::build_sandbox(&state.config, preset.sandbox));
            agent.set_network_sandbox(super::build_network_sandbox(&state.config, preset.sandbox));
            axum::Json(serde_json::json!({ "ok": true, "mode": preset.name, "label": preset.label() }))
        }
        Ok(None) => axum::Json(serde_json::json!({ "ok": false, "error": format!("未知模式: {mode_name}，可用: build, plan, auto, yolo") })),
        Err(e) => axum::Json(serde_json::json!({ "ok": false, "error": e })),
    }
}
```

Replace `cancel_handler` with:
```rust
async fn cancel_handler(headers: axum::http::HeaderMap) -> axum::Json<serde_json::Value> {
    if let Ok(session_id) = require_session_id(&headers) {
        crate::webui::abort_turn(&session_id);
    }
    axum::Json(serde_json::json!({ "status": "cancelled" }))
}
```

Replace the SSE `chat_stream_handler` — change its signature to take `headers`, resolve the session, route via manager, and use `set_turn`/`clear_turn(session_id)`. The new function (full):
```rust
async fn chat_stream_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Json(body): axum::extract::Json<serde_json::Value>,
) -> axum::response::Sse<
    std::pin::Pin<
        Box<
            dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>>
                + Send,
        >,
    >,
> {
    use futures::StreamExt;

    let message = body.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let session_id = match require_session_id(&headers) {
        Ok(id) => id,
        Err(_e) => {
            let stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
                Box::pin(futures::stream::iter(vec![Ok(
                    axum::response::sse::Event::default().event("error").data("missing X-Session-Id"),
                )]));
            return axum::response::Sse::new(stream);
        }
    };
    if message.trim().is_empty() {
        let stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
            Box::pin(futures::stream::iter(vec![Ok(
                axum::response::sse::Event::default().event("error").data("empty message"),
            )]));
        return axum::response::Sse::new(stream);
    }

    let agent = match state.manager.get_or_create(&session_id).await {
        Ok(a) => a,
        Err(e) => {
            let stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
                Box::pin(futures::stream::iter(vec![Ok(
                    axum::response::sse::Event::default().event("error").data(e.to_string()),
                )]));
            return axum::response::Sse::new(stream);
        }
    };

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<dtcloud_code_core::agent::StreamEvent>();
    let sid = session_id.clone();
    let handle = tokio::spawn(async move {
        let mut agent = agent.lock().await;
        let _prev_tx = agent.swap_chunk_sender(Some(tx));
        let result = agent.run(&message).await;
        agent.swap_chunk_sender(None);
        crate::webui::clear_turn(&sid);
        if let Err(e) = result {
            eprintln!("\x1b[31mSSE agent error:\x1b[0m {e}");
        }
    });
    crate::webui::set_turn(&session_id, handle);

    let stream: std::pin::Pin<Box<dyn futures::Stream<Item = Result<axum::response::sse::Event, std::convert::Infallible>> + Send>> =
        Box::pin(tokio_stream::wrappers::UnboundedReceiverStream::new(rx).map(|event| {
            let (event_type, data) = stream_event_to_sse(&event);
            Ok(axum::response::sse::Event::default().event(event_type).data(data))
        }));
    axum::response::Sse::new(stream).keep_alive(axum::response::sse::KeepAlive::default())
}
```

- [ ] **Step 6: serve.rs — refactor serve() + register /api/session/new**

In `serve()` (serve.rs:17-89), replace the agent-construction block (lines ~35-70, from `let session_id = ...` through `let state = AppState { agent, registry, config: Arc::new(config) };`) with:

```rust
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }

    let factory = Arc::new(ServeAgentFactory {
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
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 32));

    let state = AppState { manager, registry, config: Arc::new(config) };
```

(`provider`, `registry`, `provider_entry`, `config` are already bound above this block — keep those bindings. `config` is moved into `Arc::new(config)` at the end; the factory needs `config.clone()` for its own Arc. The existing code uses `&config` for `build_vision_notice` etc. before this point — keep that ordering.)

In `build_app` (serve.rs:101-114), add the new route right after `/api/chat/cancel`:
```rust
        .route("/api/session/new", post(new_session_handler))
```

- [ ] **Step 7: Verify backend compiles + tests**

Run: `cargo check -p dtcloud-code-cli --all-targets 2>&1 | tail -10` — expect clean (no errors; fix unused-import warnings, e.g. the now-unused `Mutex` import in serve.rs if `AppState` no longer uses it — but `Mutex` may still be referenced; remove only if truly unused).

Run: `cargo test -p dtcloud-code-cli 2>&1 | rg 'test result|FAILED|error\['` — expect all PASS (existing `stream_event_to_sse` + `webui` token tests + your new turn/header tests).

- [ ] **Step 8: Commit**

```bash
git add crates/cli/src/webui.rs crates/cli/src/commands/serve.rs
git commit -m "feat(serve): wire SessionManager — per-session routing, X-Session-Id, per-session turn/cancel"
```

---

### Task 2: SPA frontend — session_id threading + New Session

**Files:**
- Modify: `webui/src/lib/api.ts`, `webui/src/hooks/useChat.ts`, `webui/src/hooks/__tests__/useChat.test.ts`, `webui/src/App.tsx`, `webui/src/components/chat/ChatPanel.tsx`
- Create: `webui/src/hooks/useSession.ts`

- [ ] **Step 1: api.ts — session param + header + newSession()**

Replace `webui/src/lib/api.ts` contents with:
```ts
import type { Message, StreamEvent } from "../types";

interface HistoryResponse {
  messages: Array<{ role: string; content: string }>;
}

const SESSION_HEADER = "X-Session-Id";

/** Create a new session on the server. Returns the new session id. */
export async function newSession(): Promise<string> {
  const res = await fetch("/api/session/new", { method: "POST" });
  if (!res.ok) throw new Error(`session/new HTTP ${res.status}`);
  const data = await res.json();
  if (!data.session_id) throw new Error("session/new: no session_id");
  return data.session_id as string;
}

export async function fetchHistory(sessionId: string): Promise<Message[]> {
  try {
    const res = await fetch("/api/chat/history", { headers: { [SESSION_HEADER]: sessionId } });
    if (!res.ok) return [];
    const data: HistoryResponse = await res.json();
    const messages: Message[] = [];
    let id = 0;
    for (const msg of data.messages || []) {
      const role = msg.role === "user" || msg.role === "assistant" ? msg.role : "tool";
      if (msg.content.trim()) {
        messages.push({ role, content: msg.content, id: `h-${++id}` });
      }
    }
    return messages;
  } catch {
    return [];
  }
}

export async function* streamChat(
  sessionId: string,
  message: string,
  signal?: AbortSignal
): AsyncGenerator<StreamEvent> {
  const response = await fetch("/api/chat/stream", {
    method: "POST",
    headers: { "Content-Type": "application/json", [SESSION_HEADER]: sessionId },
    body: JSON.stringify({ message }),
    signal,
  });

  if (!response.ok) {
    yield { type: "error", data: `HTTP ${response.status}: ${response.statusText}` };
    return;
  }

  const reader = response.body!.getReader();
  const decoder = new TextDecoder();
  let buf = "";

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });

    const events = buf.split("\n\n");
    buf = events.pop() || "";

    for (const ev of events) {
      const lines = ev.split("\n");
      let eventType = "";
      let data = "";
      for (const ln of lines) {
        if (ln.startsWith("event:")) eventType = ln.slice(6).trim();
        else if (ln.startsWith("data:")) data = ln.slice(5).trim();
      }
      if (!eventType) continue;

      switch (eventType) {
        case "text": yield { type: "text", data }; break;
        case "reasoning": yield { type: "reasoning", data }; break;
        case "tool_call": yield { type: "tool_call", data: JSON.parse(data) }; break;
        case "tool_result": yield { type: "tool_result", data: JSON.parse(data) }; break;
        case "done": yield { type: "done" }; break;
        case "error": yield { type: "error", data }; break;
      }
    }
  }
}

export async function cancelChat(sessionId: string): Promise<void> {
  await fetch("/api/chat/cancel", {
    method: "POST",
    headers: { [SESSION_HEADER]: sessionId },
  }).catch(() => {});
}
```

- [ ] **Step 2: useSession.ts — localStorage lifecycle**

Create `webui/src/hooks/useSession.ts`:
```ts
import { useState, useEffect, useCallback } from "react";
import { newSession } from "../lib/api";

const STORAGE_KEY = "dtcode_session_id";

/**
 * Owns the current chat session id. On mount: reuse the id persisted in
 * localStorage (the server revives its history via get_or_create), or create a
 * new one. `startNew` creates a fresh session and persists it.
 */
export function useSession() {
  const [sessionId, setSessionId] = useState<string | null>(() =>
    localStorage.getItem(STORAGE_KEY)
  );

  useEffect(() => {
    if (sessionId) return;
    let cancelled = false;
    (async () => {
      try {
        const id = await newSession();
        if (cancelled) return;
        localStorage.setItem(STORAGE_KEY, id);
        setSessionId(id);
      } catch {
        // leave null; UI stays in a waiting state — a retry happens on next interaction
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [sessionId]);

  const startNew = useCallback(async () => {
    const id = await newSession();
    localStorage.setItem(STORAGE_KEY, id);
    setSessionId(id);
  }, []);

  return { sessionId, startNew };
}
```

- [ ] **Step 3: useChat.ts — take sessionId**

In `webui/src/hooks/useChat.ts`:
- Change signature `export function useChat()` → `export function useChat(sessionId: string)`.
- `loadHistory`: guard on empty + pass sessionId. Replace the `loadHistory` body with:
```ts
  const loadHistory = useCallback(async () => {
    if (!sessionId) return;
    const history = await fetchHistory(sessionId);
    if (history.length > 0) {
      msgId.current = history.length;
      setMessages(history);
    }
  }, [sessionId]);
```
- In `send`, guard + pass sessionId. Change the early return to:
```ts
      if (streaming || !text.trim() || !sessionId) return;
```
and change the stream call to `for await (const event of streamChat(sessionId, text, abortController.signal)) {`. Update the `useCallback` dep array to include `sessionId`: `[streaming, sessionId, startTimer, stopTimer]`.
- In `stop`, pass sessionId: `await cancelChat(sessionId);` and add `sessionId` to its dep array: `[currentAssistant, sessionId, stopTimer]`.

- [ ] **Step 4: App.tsx + ChatPanel.tsx — wire session, key-remount, New button**

In `webui/src/App.tsx`:
- Import the hook: add `import { useSession } from "./hooks/useSession";`
- Inside `App()`, add: `const { sessionId, startNew } = useSession();`
- Change `<ChatPanel />` (App.tsx:71) to:
```tsx
            <ChatPanel key={sessionId ?? "loading"} sessionId={sessionId ?? ""} onNewSession={startNew} />
```

In `webui/src/components/chat/ChatPanel.tsx`:
- Change signature to:
```tsx
export function ChatPanel({ sessionId, onNewSession }: { sessionId: string; onNewSession: () => void }) {
```
- Change `const { ... } = useChat();` → `const { ... } = useChat(sessionId);`
- In the panel header `<div>` (ChatPanel.tsx:38-43), add a New Session button before the closing `</div>`:
```tsx
        <button
          onClick={onNewSession}
          className="ml-auto text-xs px-2 py-0.5 rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
          title="新建会话"
        >
          + 新会话
        </button>
```

- [ ] **Step 5: Update useChat.test.ts**

The api mocks (`webui/src/hooks/__tests__/useChat.test.ts:5-9`) already use `vi.fn()` which accepts any args — no mock change needed. Only the two `useChat()` call sites (lines 17 and 23) need the new sessionId argument. Change both from `renderHook(() => useChat())` to:
```ts
    const { result } = renderHook(() => useChat("test-sid"));
```

- [ ] **Step 6: Verify frontend builds + tests**

Run: `cd webui && npm run build 2>&1 | tail -15` — expect build success (`tsc --noEmit` + vite build, no TS errors).
Run: `cd webui && npm test 2>&1 | tail -20` — expect vitest PASS.

- [ ] **Step 7: Commit**

```bash
git add webui/src
git commit -m "feat(webui): thread session_id (X-Session-Id header) + New Session button"
```

---

### Task 3: Inline INDEX_HTML — localStorage + header

**Files:**
- Modify: `crates/cli/src/commands/serve.rs` (the `INDEX_HTML` const)

- [ ] **Step 1: Update the inline JS to manage + send session_id**

In `serve.rs`'s `INDEX_HTML` const, in the `<script>` block:
- After `const chat = document.getElementById('chat');` and `const input = document.getElementById('input');` add:
```js
let sessionId = localStorage.getItem('dtcode_session_id') || '';
async function ensureSession() {
  if (sessionId) return;
  const r = await fetch('/api/session/new', {method:'POST'});
  const j = await r.json();
  sessionId = j.session_id || '';
  if (sessionId) localStorage.setItem('dtcode_session_id', sessionId);
}
```
- In `send()`, at the very top (before `const text = ...`), add `await ensureSession();` and make `send` `async` (it already is). Then change the `fetch('/api/chat/stream', ...)` call to include the header:
```js
    const r = await fetch('/api/chat/stream', {method:'POST', headers:{'Content-Type':'application/json','X-Session-Id':sessionId}, body:JSON.stringify({message:text})});
```
- (The inline UI has no cancel/mode/history calls that need the header; only `/api/chat/stream` is used. Leave those as-is.)

- [ ] **Step 2: Verify + commit**

Run: `cargo check -p dtcloud-code-cli 2>&1 | tail -5` — expect clean (the HTML is a string literal; just ensure no Rust syntax break from editing the const).

```bash
git add crates/cli/src/commands/serve.rs
git commit -m "feat(serve): inline INDEX_HTML threads session_id (localStorage + X-Session-Id)"
```

---

### Task 4: Final verification

- [ ] **Step 1: Whole-workspace check + cli tests**

Run: `cargo check --workspace --all-targets 2>&1 | tail -5` — expect `Finished`, no errors.
Run: `cargo test -p dtcloud-code-cli 2>&1 | rg 'test result'` — expect all ok, 0 failed.
Run: `cd webui && npm run build 2>&1 | tail -5 && npm test 2>&1 | rg 'Test Files|passed|failed'` — expect build ok + tests pass.

- [ ] **Step 2: Manual multi-session verification notes (human)**

Document (in the task report) the manual checks that can't be automated:
1. `dtcode serve`, open two browser tabs → each gets its own session (separate histories).
2. Run a long turn in tab A; tab B can send/cancel independently (B not blocked).
3. Cancel in tab A aborts only A's turn.
4. Reload a tab → conversation persists (localStorage session_id → server revives history).
5. 「新建会话」→ fresh empty conversation.

- [ ] **Step 3: Commit any final doc**

If the tech-debt doc needs a P2-complete note, update `docs/REMAINING_TECH_DEBT.md` §1-b and commit. Otherwise no commit.

---

## P2 Done Definition

- Backend: `AppState` uses `SessionManager`; `X-Session-Id` required on session-bearing endpoints; `POST /api/session/new`; per-session turn/cancel registry; `cargo test -p dtcloud-code-cli` green.
- Frontend: SPA threads session_id (header + localStorage + New button); `npm run build` + `npm test` green; inline HTML updated.
- Multi-session concurrency verified manually (per Task 4 Step 2).

## Out of scope (separate specs)

- P3 feishu (chat_id routing), P4 chat REPL (concurrent multi-agent). Session list/switch/resume UI (future).
