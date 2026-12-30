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

/// Read-only snapshot of session pool health. Returned by
/// [`SessionManager::stats`] and serialised as JSON for the
/// `/api/admin/stats` HTTP endpoint.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SessionStats {
    /// Total agents currently in the pool (idle + busy).
    pub total_sessions: usize,
    /// Agents currently running a turn (lock held by another task).
    pub busy_sessions: usize,
    /// Agents parked in the pool, lock acquirable.
    pub idle_sessions: usize,
    /// Configured cap; `None` = unbounded.
    pub max_sessions: Option<usize>,
}

/// 会话池中的实时状态；持久层元数据由 session_store 提供。
#[derive(Debug, Clone, serde::Serialize)]
pub struct RuntimeSessionInfo {
    pub id: String,
    pub status: &'static str,
    pub model: String,
}

struct PoolState {
    agents: HashMap<String, Arc<Mutex<Agent>>>,
    last_access: HashMap<String, Instant>,
    /// 每会话的后台子代理注册表（15.3a）：Agent 构造时登记其
    /// `bg_children` Arc——读取子代理状态无需抓 Agent 锁（运行中的
    /// 会话也能看到自己的后台子代理）。
    bg_children: HashMap<String, Arc<std::sync::Mutex<crate::agent::bg_children::BgChildren>>>,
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
                bg_children: HashMap::new(),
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

    /// 快照当前池中的运行态，不等待正在执行的 turn。
    pub async fn runtime_sessions(&self) -> Vec<RuntimeSessionInfo> {
        let state = self.state.lock().await;
        state
            .agents
            .iter()
            .map(|(id, agent)| match agent.try_lock() {
                Ok(agent) => RuntimeSessionInfo {
                    id: id.clone(),
                    status: "idle",
                    model: agent.effective_model().to_string(),
                },
                Err(_) => RuntimeSessionInfo {
                    id: id.clone(),
                    status: "running",
                    model: String::new(),
                },
            })
            .collect()
    }

    /// Whether the pool currently holds an agent for `session_id`.
    /// Read-only membership check — unlike `get_or_create` it never builds
    /// an agent, so read endpoints can report 404 for unknown sessions.
    pub async fn contains(&self, session_id: &str) -> bool {
        self.state.lock().await.agents.contains_key(session_id)
    }

    /// Aggregate health snapshot for the `/api/admin/stats` endpoint and
    /// any future ops monitoring. Read-only — locks the pool briefly to
    /// count live agents and report the configured cap, then returns
    /// without holding the lock across any I/O.
    ///
    /// `idle` = agents whose lock is currently acquirable (i.e. no turn in
    /// flight); `busy` = the complement. The split lets a monitoring
    /// dashboard distinguish "100 sessions parked" from "100 sessions
    /// actively burning tokens" — same `len`, very different ops story.
    pub async fn stats(&self) -> SessionStats {
        let state = self.state.lock().await;
        let total = state.agents.len();
        let mut busy = 0usize;
        for arc in state.agents.values() {
            if arc.try_lock().is_err() {
                busy += 1;
            }
        }
        SessionStats {
            total_sessions: total,
            busy_sessions: busy,
            idle_sessions: total.saturating_sub(busy),
            max_sessions: self.max_sessions,
        }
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
        // Build + revive off the async worker: factory.build is cheap, but
        // load_session_from does blocking SQLite I/O (session_store). Run both
        // on spawn_blocking so concurrent first-touches of distinct ids don't
        // stall tokio workers on the shared connection mutex.
        let factory = Arc::clone(&self.factory);
        let id_owned = session_id.to_string();
        let agent = tokio::task::spawn_blocking(move || -> Result<Agent> {
            let mut agent = factory.build(&id_owned)?;
            if let Err(e) = agent.load_session_from(&id_owned) {
                tracing::warn!(error = %e, session_id = %id_owned, "session history revive failed; starting fresh");
            }
            Ok(agent)
        })
        .await
        .map_err(|e| CoreError::ToolError(format!("session build task failed: {e}")))?;
        let agent = agent?;
        let arc = Arc::new(Mutex::new(agent));
        // Re-check: a concurrent creator may have inserted one already.
        let mut state = self.state.lock().await;
        if let Some(existing) = state.agents.get(session_id) {
            return Ok(Arc::clone(existing)); // discard our build
        }
        self.ensure_capacity(&mut state).await;
        // 登记 bg_children：通过 try_lock 在建会话瞬间抓一次 Arc（此时代理
        // 必然空闲——刚构建还未交出）。抓不到不影响会话创建。
        if let Ok(agent_ref) = arc.try_lock() {
            state.bg_children.insert(
                session_id.to_string(),
                std::sync::Arc::clone(&agent_ref.bg_children),
            );
        }
        state
            .agents
            .insert(session_id.to_string(), Arc::clone(&arc));
        state
            .last_access
            .insert(session_id.to_string(), Instant::now());
        Ok(arc)
    }

    /// 取消一个后台子代理（15.3b WebUI 取消端点落点）：遍历各会话注册表。
    /// 返回是否命中 inline 运行；false 时调用方可回退 cross-process 标记。
    pub async fn cancel_subagent(&self, id: &str) -> bool {
        let registries: Vec<Arc<std::sync::Mutex<crate::agent::bg_children::BgChildren>>> = {
            let state = self.state.lock().await;
            state.bg_children.values().cloned().collect()
        };
        for reg in registries {
            if let Ok(mut reg) = reg.lock() {
                if reg.cancel(id) {
                    return true;
                }
            }
        }
        false
    }

    /// 子代理运行态统一快照（15.3a）：inline 后台（各会话注册表）+
    /// cross-process（task_registry 全量）。运行中的会话照样可读——
    /// 注册表 Arc 已脱离 Agent 锁。
    pub async fn subagent_snapshots(&self) -> Vec<crate::subagent_state::SubagentSnapshot> {
        let registries: Vec<(
            String,
            Arc<std::sync::Mutex<crate::agent::bg_children::BgChildren>>,
        )> = {
            let state = self.state.lock().await;
            state
                .bg_children
                .iter()
                .map(|(k, v)| (k.clone(), std::sync::Arc::clone(v)))
                .collect()
        };
        let mut snaps = Vec::new();
        for (session_id, reg) in registries {
            if let Ok(reg) = reg.lock() {
                snaps.extend(crate::subagent_state::from_bg_children(&session_id, &reg));
            }
        }
        // cross-process 读独立 SQLite（阻塞）→ spawn_blocking。
        let cross = tokio::task::spawn_blocking(crate::subagent_state::from_registry)
            .await
            .unwrap_or_default();
        snaps.extend(cross);
        snaps
    }

    /// Create a brand-new session: generate a fresh random id, build + pool the
    /// agent, and return `(id, agent)`. The caller (web UI / REPL) keeps the id.
    pub async fn create_new(&self) -> Result<(String, Arc<Mutex<Agent>>)> {
        let id = crate::session_store::new_session_id();
        let arc = self.get_or_create(&id).await?;
        Ok((id, arc))
    }

    /// Hot-swap the provider on every pooled agent（设置中心切换模型的运行时半场）。
    ///
    /// 锁序纪律：先在池锁内收集 agent 句柄、释放池锁后再逐个 `set_provider`——
    /// 绝不跨 per-agent 锁持有池锁（`get_or_create` 的慢路径以相反顺序拿锁，
    /// 反向持锁会死锁）。正忙（turn 进行中）的 agent 不阻塞端点：为其派生一个
    /// 后台任务等当前轮锁释放后替换，下一条消息即走新 provider；空闲 agent
    /// 立即替换。`Agent::set_provider` 会顺带清掉旧 provider 的 `model_override`。
    pub async fn swap_provider(&self, provider: Arc<dyn crate::provider::Provider>) {
        let handles: Vec<Arc<Mutex<Agent>>> = {
            let state = self.state.lock().await;
            state.agents.values().cloned().collect()
        };
        for agent in handles {
            // 空闲：立即替换。借用（guard）在 if-let 块结束即释放，
            // 之后才能把 agent move 进忙会话的补换任务。
            if let Ok(mut idle) = agent.try_lock() {
                idle.set_provider(Arc::clone(&provider));
                continue;
            }
            // busy：turn 结束后补换（句柄由任务持有，agent 被逐出池也只是
            // 孤儿 Arc 多活一会儿，替换无害）。
            let p = Arc::clone(&provider);
            tokio::spawn(async move {
                agent.lock().await.set_provider(p);
            });
        }
    }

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
                .filter(|(id, _)| state.agents.get(*id).is_some_and(|a| a.try_lock().is_ok()))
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

    /// Drop an idle session from the pool (keeps its persisted history in the
    /// store). Returns false if the session is absent or a turn is live on it.
    /// Live turns hold their own Arc clone, so a turn finishing after evict
    /// keeps its agent alive until it drops — evict never drops a live agent.
    /// "Busy" means no lock is currently held — a caller holding an `Arc` but
    /// not yet locked is considered idle (a sub-µs window; persistence stays
    /// safe via transactional appends).
    pub async fn evict(&self, session_id: &str) -> bool {
        let mut state = self.state.lock().await;
        if let Some(arc) = state.agents.get(session_id) {
            if arc.try_lock().is_ok() {
                state.agents.remove(session_id);
                state.last_access.remove(session_id);
                state.bg_children.remove(session_id);
                return true;
            }
        }
        false
    }

    /// Fully remove a session: evict from the pool and delete its persisted
    /// history. Returns false (and deletes nothing) if a turn is live on it.
    /// Best-effort under concurrent access: a racing get_or_create could
    /// rebuild the agent between evict and the store delete.
    pub async fn delete(&self, session_id: &str) -> bool {
        if !self.evict(session_id).await {
            return false; // busy or absent — caller may retry
        }
        let id = session_id.to_string();
        let _ =
            tokio::task::spawn_blocking(move || crate::session_store::delete_session(&id)).await;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentConfig;
    use crate::message::Message;
    use crate::provider::{MockProvider, Provider};
    use crate::tool::Registry;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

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
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 1,
                system_prompt: String::new(),
                session_id: session_id.to_string(),
                max_subagent_depth: 0,
                context_window: 0,
                auto_mode: false,
                cache_warming: false,
                quota: Default::default(),
                guardian: Default::default(),
                verify: Default::default(),
            };
            Ok(Agent::new(provider, registry, config))
        }
    }

    #[tokio::test]
    async fn contains_reflects_pool_membership() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        assert!(!mgr.contains("s1").await, "absent before creation");
        let _ = mgr.get_or_create("s1").await.unwrap();
        assert!(mgr.contains("s1").await, "present after get_or_create");
        assert!(mgr.evict("s1").await);
        assert!(!mgr.contains("s1").await, "absent again after evict");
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

    #[tokio::test]
    async fn get_or_create_revives_persisted_history() {
        // Unique id against session_store. 测试构建下 session_store 的
        // `with_db` 被重定向到测试进程共享的临时库（见
        // `session_store::effective_db_path`），seed/revive/cleanup 都落在
        // 那里——本测试在 tokio 线程、revive 在 `spawn_blocking` 线程，
        // 线程局部注入覆盖不到跨线程写者，所以这里依赖进程级 fallback，
        // 用唯一 id 避免与并行测试串扰。
        let sid = format!("sm-revive-{}", crate::session_store::new_session_id());
        crate::session_store::append_message(&sid, &Message::user("hello-from-store"))
            .expect("seed append");
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create(&sid).await.unwrap();
        let g = agent.lock().await;
        let contents: Vec<&str> = g
            .session()
            .messages()
            .iter()
            .map(|m| m.content.as_str())
            .collect();
        assert!(
            contents.contains(&"hello-from-store"),
            "revived session must contain the persisted message: {contents:?}"
        );
        drop(g);
        let _ = crate::session_store::delete_session(&sid);
    }

    #[tokio::test]
    async fn runtime_sessions_reports_busy_and_idle_without_waiting() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("runtime-state").await.unwrap();

        let idle = mgr.runtime_sessions().await;
        assert_eq!(idle[0].status, "idle");
        assert_eq!(idle[0].model, "mock-model");

        let guard = agent.lock().await;
        let running = mgr.runtime_sessions().await;
        assert_eq!(running[0].status, "running");
        drop(guard);
    }

    #[tokio::test]
    async fn create_new_returns_distinct_ids_and_agents() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let (id1, a1) = mgr.create_new().await.unwrap();
        let (id2, a2) = mgr.create_new().await.unwrap();
        assert_ne!(id1, id2, "new sessions get distinct ids");
        assert!(!Arc::ptr_eq(&a1, &a2), "new sessions get distinct agents");
        assert_eq!(mgr.ids().await.len(), 2);
    }

    #[tokio::test]
    async fn evict_idle_session_succeeds() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let _ = mgr.get_or_create("idle").await.unwrap();
        assert!(mgr.evict("idle").await, "idle session must evict");
        assert!(mgr.ids().await.is_empty());
    }

    #[tokio::test]
    async fn evict_busy_session_is_skipped() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("busy").await.unwrap();
        let _guard = agent.lock().await; // simulate a live turn
        assert!(!mgr.evict("busy").await, "busy session must not evict");
        assert_eq!(mgr.ids().await.len(), 1, "busy session stays in pool");
    }

    #[tokio::test]
    async fn capacity_evicts_oldest_idle_and_allows_overshoot_when_busy() {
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

    #[tokio::test]
    async fn different_sessions_do_not_contend() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("a").await.unwrap();
        let b = mgr.get_or_create("b").await.unwrap();

        // Hold session A's lock (simulate a live turn)…
        let _a_guard = a.lock().await;
        // …session B's lock must be acquirable without delay (no global contention).
        let b_guard = tokio::time::timeout(Duration::from_millis(50), b.lock()).await;
        assert!(
            b_guard.is_ok(),
            "different sessions must not contend on one another"
        );
    }

    #[tokio::test]
    async fn same_session_serializes() {
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("a").await.unwrap();

        // Hold the lock…
        let _a_guard = a.lock().await;
        // …a second acquire on the SAME session must wait (time out).
        let again = tokio::time::timeout(Duration::from_millis(50), a.lock()).await;
        assert!(
            again.is_err(),
            "same session must serialize (second lock should wait)"
        );
    }

    #[tokio::test]
    async fn turn_outlives_evict_via_arc_clone() {
        // A live turn holds an Arc clone; evict must not drop the agent mid-turn.
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let agent = mgr.get_or_create("live").await.unwrap();
        let _guard = agent.lock().await; // turn in progress
        assert!(!mgr.evict("live").await, "can't evict mid-turn");
        // The Arc clone keeps the agent alive regardless:
        drop(_guard);
        assert!(mgr.evict("live").await, "evictable once idle");
    }

    #[tokio::test]
    async fn stats_reports_total_busy_idle_and_max() {
        // Cap=2 so we can pin down the max field. Seed two idle agents.
        let mgr = SessionManager::with_max_sessions(Arc::new(CountingFactory::new()), 2);
        let _ = mgr.get_or_create("a").await.unwrap();
        let _ = mgr.get_or_create("b").await.unwrap();

        // Before any turn: total=2, busy=0, idle=2.
        let s0 = mgr.stats().await;
        assert_eq!(s0.total_sessions, 2);
        assert_eq!(s0.busy_sessions, 0);
        assert_eq!(s0.idle_sessions, 2);
        assert_eq!(s0.max_sessions, Some(2));

        // Hold one lock → that agent moves to busy.
        let a = mgr.get_or_create("a").await.unwrap();
        let _g = a.lock().await;
        let s1 = mgr.stats().await;
        assert_eq!(s1.total_sessions, 2);
        assert_eq!(s1.busy_sessions, 1);
        assert_eq!(s1.idle_sessions, 1);

        // Cap=None → unbounded.
        let unbounded = SessionManager::new(Arc::new(CountingFactory::new()));
        let s2 = unbounded.stats().await;
        assert_eq!(s2.max_sessions, None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn swap_provider_updates_idle_and_busy_agents() {
        // 工厂默认产 mock-model；切换后所有会话的下一条消息应走 other-model。
        let mgr = SessionManager::new(Arc::new(CountingFactory::new()));
        let a = mgr.get_or_create("a").await.unwrap();
        let b = mgr.get_or_create("b").await.unwrap();
        assert_eq!(a.lock().await.effective_model(), "mock-model");
        assert_eq!(b.lock().await.effective_model(), "mock-model");

        // b 正忙（持有锁模拟 turn 进行中）：swap 不得阻塞端点。
        let guard = b.lock().await;
        let next: Arc<dyn Provider> = Arc::new(MockProvider::new("mock", "other-model"));
        // swap_provider 不返回结果；用 timeout 断言它在忙会话下立即返回。
        let swapped = mgr.swap_provider(next);
        assert!(
            tokio::time::timeout(Duration::from_millis(500), swapped)
                .await
                .is_ok(),
            "swap_provider 不应被忙会话阻塞"
        );
        // a（空闲）已立即替换。
        assert_eq!(a.lock().await.effective_model(), "other-model");
        // b 仍是旧模型——当前轮尚未结束。
        assert_eq!(guard.effective_model(), "mock-model");
        drop(guard);
        // b 的补换任务在锁释放后异步完成。
        for _ in 0..50 {
            if b.lock().await.effective_model() == "other-model" {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("忙会话在轮次结束后未补换新 provider");
    }
}
