# feishu 多 session 接线（P3）Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development or superpowers:executing-plans. Steps use `- [ ]` checkboxes.

**Goal:** Wire the `feishu` webhook runtime to P1's `SessionManager`, routing by Feishu `chat_id` so different chats run turns concurrently while each chat serializes internally. Preserve the existing inline `run` + `response_url` reply behavior.

**Architecture:** `FeishuAppState.agent: Arc<Mutex<Agent>>` → `manager: Arc<SessionManager>`. A `FeishuAgentFactory` builds a configured agent per `chat_id` (same gates/sandbox/subagent + webhooks as today). `message_handler` resolves `chat_id` → `get_or_create` → locks that chat's agent → runs → replies.

**Tech Stack:** Rust (axum, tokio). No frontend.

## Global Constraints

- **Do NOT modify `Agent`/`Agent::run` or P1's `SessionManager` API.** P3 only wires feishu (single file: `crates/cli/src/commands/feishu.rs`).
- session_id = Feishu `event.message.chat_id`; missing → `"feishu-default"` (never unbounded session creation).
- Pool cap: `SessionManager::with_max_sessions(factory, 64)`.
- Preserve existing reply behavior (inline `run` + `reply_via_response_url`); the webhook-timeout issue is pre-existing and out of scope.
- Every task ends with `cargo check -p dtcloud-code-cli --all-targets` + `cargo test -p dtcloud-code-cli` green.

**Verified facts (use verbatim):**
- P1 API: `pub trait AgentFactory: Send + Sync { fn build(&self, session_id: &str) -> crate::error::Result<Agent>; }`; `SessionManager::with_max_sessions(Arc<dyn AgentFactory>, usize)`; `async fn get_or_create(&self, id: &str) -> Result<Arc<Mutex<Agent>>>`.
- `feishu.rs` is `crate::commands::feishu`; it uses `super::build_permission_gate`, `super::build_sandbox`, `super::build_network_sandbox`, `super::default_system_prompt`, `super::build_vision_notice`, and `crate::commands::build_webhooks`.
- `FeishuEvent::parse` reads `payload["event"]["message"]` for `msg_type`/`message_id`/`content`. Feishu `im.message.receive_v1` puts `chat_id` at `event.message.chat_id`.
- `feishu.rs` currently has NO `#[cfg(test)]` module (we add one).

---

## File Structure

- **Modify** `crates/cli/src/commands/feishu.rs` only — `FeishuEvent` (+`chat_id` field + parse), `FeishuAgentFactory`, `FeishuAppState` (`agent`→`manager`), `feishu()` refactor, `message_handler` routing, new tests module.

---

### Task 1: feishu.rs — chat_id routing via SessionManager

**Files:**
- Modify: `crates/cli/src/commands/feishu.rs`

**Interfaces:**
- Consumes: P1 `SessionManager`, `AgentFactory`; `Agent` accessors.
- Produces: `FeishuAgentFactory`, `FeishuAppState { manager, creds, client }`, `FeishuEvent.chat_id`.

- [ ] **Step 1: imports + FeishuEvent.chat_id**

At the top of `feishu.rs`, add (alongside existing `use std::sync::Arc; use tokio::sync::Mutex;`):
```rust
use dtcloud_code_core::session_manager::{AgentFactory, SessionManager};
use dtcloud_code_core::error::Result as CoreResult;
```
(`tokio::sync::Mutex` will become unused after the AppState change — remove it in Step 4 if the compiler warns.)

Add a `chat_id` field to `struct FeishuEvent` (feishu.rs:113-121), after `message_id`:
```rust
    /// The chat_id — used as the session key (one agent per Feishu chat/DM).
    pub chat_id: String,
```

In `FeishuEvent::parse` (feishu.rs:124-195), extract `chat_id` from `message.get("chat_id")` with the `"feishu-default"` fallback. Add near the `message_id` extraction:
```rust
        let chat_id = message
            .get("chat_id")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "feishu-default".to_string());
```
And include it in the returned `Self { message_text, msg_type, message_id, chat_id }`.

- [ ] **Step 2: FeishuAgentFactory + AppState**

Add (after the `FeishuAppState` struct definition at feishu.rs:32-39 — but you'll REPLACE that struct, so place the factory just above the new AppState):

```rust
/// Builds a fully-configured agent per chat_id, replicating today's `feishu()`
/// startup assembly (incl. webhooks, which the serve factory does not carry).
pub struct FeishuAgentFactory {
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

impl AgentFactory for FeishuAgentFactory {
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
        agent = agent.with_webhooks(crate::commands::build_webhooks(&self.config));
        Ok(agent)
    }
}

/// Shared state for the Feishu webhook server: a per-chat agent pool.
#[derive(Clone)]
pub struct FeishuAppState {
    pub manager: Arc<SessionManager>,
    #[allow(dead_code)] // 飞书 tenant-token 回复路径（WIP）
    pub creds: FeishuCreds,
    pub client: reqwest::Client,
}
```
(This replaces the old `FeishuAppState { agent, creds, client }`.)

- [ ] **Step 3: message_handler — route by chat_id**

In `message_handler` (feishu.rs:281-359), replace the block:
```rust
    // Run the agent.
    let mut agent = state.agent.lock().await;
    let session_id = agent.session_id().to_string();

    let result = agent.run(message).await;
```
with:
```rust
    // Route by Feishu chat_id: each chat/DM gets its own agent (cross-chat
    // concurrent, same-chat serialized). Reply behavior is unchanged.
    let chat_id = event.chat_id.clone();
    let agent = match state.manager.get_or_create(&chat_id).await {
        Ok(a) => a,
        Err(e) => {
            return axum::Json(serde_json::json!({
                "status": "error",
                "error": format!("session create failed: {e}"),
            }));
        }
    };
    let mut agent = agent.lock().await;
    let session_id = agent.session_id().to_string();

    let result = agent.run(message).await;
```
(Keep the rest of the handler — the `reply` match and the `response_url` reply block — unchanged.)

- [ ] **Step 4: feishu() — build factory + manager**

In `feishu()` (feishu.rs:416-460), replace the agent-construction block (from `let session_id = dtcloud_code_core::session_store::new_session_id();` through `let agent = Arc::new(Mutex::new(agent));` and the `let state = FeishuAppState { agent, creds: feishu_creds, client: http_client };`) with:

```rust
    let mut system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(
        &super::default_system_prompt(),
    );
    let vision_notice = super::build_vision_notice(&config, &provider_entry);
    if !vision_notice.is_empty() {
        system_prompt.push_str("\n\n");
        system_prompt.push_str(&vision_notice);
    }

    let factory = Arc::new(FeishuAgentFactory {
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
    let manager = Arc::new(SessionManager::with_max_sessions(factory, 64));

    let http_client = reqwest::Client::new();
    let state = FeishuAppState {
        manager,
        creds: feishu_creds,
        client: http_client,
    };
```

(`provider`, `registry`, `provider_entry`, `config`, `feishu_creds` are bound above — keep those. `http_client` was created just before the old state; this moves it into the block. If `tokio::sync::Mutex` is now unused, remove its `use`.)

- [ ] **Step 5: parse unit test**

Append a tests module at the end of `feishu.rs` (the file currently has none):
```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_extracts_chat_id() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "chat_id": "oc_test_chat_123",
                    "msg_type": "text",
                    "content": "{\"text\":\"hello\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(ev.chat_id, "oc_test_chat_123");
        assert_eq!(ev.message_text, "hello");
    }

    #[test]
    fn parse_missing_chat_id_falls_back_to_default() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "msg_type": "text",
                    "content": "{\"text\":\"hi\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(ev.chat_id, "feishu-default", "missing chat_id must fall back");
    }

    #[test]
    fn parse_empty_chat_id_falls_back_to_default() {
        let payload = serde_json::json!({
            "event": {
                "message": {
                    "chat_id": "",
                    "msg_type": "text",
                    "content": "{\"text\":\"hi\"}",
                }
            }
        });
        let ev = FeishuEvent::parse(&payload);
        assert_eq!(ev.chat_id, "feishu-default");
    }
}
```

- [ ] **Step 6: Verify + commit**

Run: `cargo check -p dtcloud-code-cli --all-targets 2>&1 | tail -8` — clean (fix any unused-import warning, e.g. `tokio::sync::Mutex`).
Run: `cargo test -p dtcloud-code-cli 2>&1 | rg 'test result|FAILED|error\[' | tail -6` — all green (existing tests + 3 new parse tests).

```bash
git add crates/cli/src/commands/feishu.rs
git commit -m "feat(feishu): route by chat_id via SessionManager (cross-chat concurrent turns)"
```

---

### Task 2: Final verification

- [ ] **Step 1: whole-workspace check + cli tests**

Run: `cargo check --workspace --all-targets 2>&1 | tail -5` — expect `Finished`, no errors.
Run: `cargo test -p dtcloud-code-cli 2>&1 | rg 'test result'` — expect all ok, 0 failed.

- [ ] **Step 2: manual verification notes (human)**

Document (in the task report) the manual checks: two different Feishu chats send messages concurrently → neither blocks the other; the same chat's rapid messages serialize (one turn at a time); each chat retains its own context across messages.

- [ ] **Step 3: update tech-debt doc**

Update `docs/REMAINING_TECH_DEBT.md` §1-b to mark P3 complete; commit.

---

## P3 Done Definition

- `feishu.rs`: `FeishuEvent.chat_id` (+fallback), `FeishuAgentFactory`, `FeishuAppState.manager`, `feishu()` builds factory+manager, `message_handler` routes by chat_id.
- `cargo check --workspace` + `cargo test -p dtcloud-code-cli` green; 3 new parse tests pass.
- Cross-chat concurrency verified manually.

## Out of scope (separate spec)

- P4 chat REPL (concurrent multi-agent). Feishu webhook-timeout/tenant-token reply path (separate enhancement).
