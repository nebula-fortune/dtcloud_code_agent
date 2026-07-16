//! Per-session agent pool: one `Arc<Mutex<Agent>>` per session_id so different
//! sessions run turns concurrently (each session still serializes internally).
//! See `docs/superpowers/specs/2026-07-16-session-manager-design.md`.

use crate::agent::Agent;
use crate::error::Result;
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
            if let Some(arc) = state.agents.get(session_id).cloned() {
                state
                    .last_access
                    .insert(session_id.to_string(), Instant::now());
                return Ok(arc);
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
            // Test-only: widen the race window so concurrent get_or_create
            // callers overlap their build phase and the double-check's discard
            // branch is genuinely exercised. Real runtimes' factories don't sleep.
            std::thread::sleep(std::time::Duration::from_millis(20));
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn get_or_create_race_shares_one_agent() {
        // Concurrent first-requests for one id: the design allows duplicate
        // factory.build() calls (creation runs outside the map lock), but the
        // double-check guarantees exactly ONE agent is inserted and every
        // racer observes it. The build() sleep widens the window so the
        // discard branch actually fires.
        let factory = Arc::new(CountingFactory::new());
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
        // True invariant: one shared agent, regardless of how many builds ran.
        for a in &arcs[1..] {
            assert!(Arc::ptr_eq(&arcs[0], a), "all racers must share one agent");
        }
        assert_eq!(mgr.ids().await.len(), 1, "exactly one session in the pool");
        assert!(factory.builds() >= 1, "at least one build happened");
    }
}
