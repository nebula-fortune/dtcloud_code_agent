//! Background session manager: run agent tasks in background tokio tasks.

use crate::agent::Agent;

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// A background session slot.
#[derive(Debug, Clone)]
pub struct BgSession {
    pub id: usize,
    pub prompt: String,
    pub status: BgStatus,
}

/// Background session status.
#[derive(Debug, Clone, PartialEq)]
pub enum BgStatus {
    Running,
    Done,
    Error(String),
}

/// A running background task's handles, kept so the manager can cancel or
/// join it instead of leaking a detached `JoinHandle`.
struct BgTask {
    handle: tokio::task::JoinHandle<()>,
    /// The agent's cancellation token, captured at spawn time (the agent
    /// mutex is held by the running task afterwards, so it cannot be fetched
    /// later without deadlocking against the run). `None` when the lock was
    /// contended at spawn — cancel then falls back to abort-only.
    cancel: Option<CancellationToken>,
}

/// Background session manager (max 16 slots).
pub struct BgManager {
    sessions: HashMap<usize, BgSession>,
    tasks: HashMap<usize, BgTask>,
    next_id: usize,
}

impl Default for BgManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BgManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            sessions: HashMap::new(),
            tasks: HashMap::new(),
            next_id: 1,
        }
    }

    /// Spawn a background agent task.
    pub fn spawn(
        &mut self,
        prompt: String,
        agent: Arc<Mutex<Agent>>,
        tx: tokio::sync::mpsc::UnboundedSender<(usize, BgStatus)>,
    ) -> usize {
        let id = self.next_id;
        self.next_id += 1;

        self.sessions.insert(
            id,
            BgSession {
                id,
                prompt: prompt.clone(),
                status: BgStatus::Running,
            },
        );

        // Capture the cancel token while the agent lock is still free; once
        // the task starts it holds the lock for the whole run.
        let cancel = agent.try_lock().ok().map(|a| a.cancel_token());

        let agent_clone = agent.clone();
        let prompt_clone = prompt.clone();

        let handle = tokio::spawn(async move {
            let result = {
                let mut agent = agent_clone.lock().await;
                agent.run(&prompt_clone).await
            };
            let status = match result {
                Ok(()) => BgStatus::Done,
                Err(e) => BgStatus::Error(format!("{e}")),
            };
            let _ = tx.send((id, status));
        });

        self.tasks.insert(id, BgTask { handle, cancel });

        id
    }

    /// Cancel a running session: trip the agent's cancellation token
    /// (cooperative — the provider stream/tool loop observes it) and abort
    /// the task as a backstop so the slot never hangs. Returns `false` when
    /// the id is unknown or the session already finished.
    pub fn cancel(&mut self, id: usize) -> bool {
        let Some(session) = self.sessions.get_mut(&id) else {
            return false;
        };
        if session.status != BgStatus::Running {
            return false;
        }
        session.status = BgStatus::Error("cancelled".into());
        if let Some(task) = self.tasks.remove(&id) {
            if let Some(token) = &task.cancel {
                token.cancel();
            }
            task.handle.abort();
        }
        true
    }

    /// Shut the manager down: cancel every running session and join its
    /// task, so process/REPL exit never leaks detached agent runs.
    pub async fn shutdown(&mut self) {
        let tasks: Vec<(usize, BgTask)> = self.tasks.drain().collect();
        for (id, task) in tasks {
            if let Some(token) = &task.cancel {
                token.cancel();
            }
            if let Some(session) = self.sessions.get_mut(&id) {
                if session.status == BgStatus::Running {
                    session.status = BgStatus::Error("cancelled".into());
                }
            }
            // Join after cancelling so a cooperative agent exits through its
            // own Cancelled path; an aborted/finished handle resolves
            // immediately. JoinErrors (abort/panic) are expected on cancel.
            let _ = task.handle.await;
        }
    }

    /// Update session status.
    pub fn update_status(&mut self, id: usize, status: BgStatus) {
        if let Some(session) = self.sessions.get_mut(&id) {
            let finished = status != BgStatus::Running;
            session.status = status;
            if finished {
                // Terminal status arrived over the completion channel: the
                // task is done (or about to be), drop its handle entry.
                self.tasks.remove(&id);
            }
        }
    }

    /// List all background sessions.
    #[must_use]
    pub fn list(&self) -> Vec<&BgSession> {
        let mut sessions: Vec<_> = self.sessions.values().collect();
        sessions.sort_by_key(|s| s.id);
        sessions
    }

    /// Get a session by id.
    #[must_use]
    pub fn get(&self, id: usize) -> Option<&BgSession> {
        self.sessions.get(&id)
    }

    /// Drop a session. A still-running task is cancelled and aborted so the
    /// agent run does not leak past its session slot.
    pub fn drop(&mut self, id: usize) -> bool {
        if let Some(task) = self.tasks.remove(&id) {
            if let Some(token) = &task.cancel {
                token.cancel();
            }
            task.handle.abort();
        }
        self.sessions.remove(&id).is_some()
    }

    /// Check if at capacity.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.sessions.len() >= 16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentConfig;
    use crate::provider::{Chunk, MockProvider, Provider, Request};
    use crate::tool::Registry;
    use std::time::Duration;

    fn make_agent(provider: Arc<dyn Provider>) -> Agent {
        Agent::new(
            provider,
            Arc::new(Registry::new()),
            AgentConfig {
                bg_concurrency: 4,
                allow_nested_bg: false,
                max_steps: 1,
                ..Default::default()
            },
        )
    }

    /// A provider whose stream stays open until cancelled, so the background
    /// task remains `Running` until the manager cancels it.
    struct HungProvider;

    #[async_trait::async_trait]
    impl Provider for HungProvider {
        fn name(&self) -> &str {
            "hung"
        }
        fn model(&self) -> &str {
            "hung-model"
        }
        async fn stream(
            &self,
            _request: Request,
            cancel: CancellationToken,
        ) -> crate::error::Result<tokio::sync::mpsc::Receiver<crate::error::Result<Chunk>>>
        {
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            // Hold the sender until cancellation so `drain_stream` never sees
            // a channel close on its own.
            tokio::spawn(async move {
                cancel.cancelled().await;
                drop(tx);
            });
            Ok(rx)
        }
    }

    #[test]
    fn test_bg_manager_new() {
        let m = BgManager::new();
        assert!(m.list().is_empty());
        assert!(!m.is_full());
        assert!(m.get(1).is_none());
    }

    #[test]
    fn test_bg_manager_drop_nonexistent() {
        let mut m = BgManager::new();
        assert!(!m.drop(99));
    }

    #[test]
    fn test_bg_manager_cancel_nonexistent() {
        let mut m = BgManager::new();
        assert!(!m.cancel(99));
    }

    #[test]
    fn test_bg_manager_update_status_nonexistent() {
        let mut m = BgManager::new();
        m.update_status(99, BgStatus::Done); // should not panic
        assert!(m.list().is_empty());
    }

    #[test]
    fn test_bg_status_equality() {
        assert_eq!(BgStatus::Running, BgStatus::Running);
        assert_eq!(BgStatus::Done, BgStatus::Done);
        assert_eq!(BgStatus::Error("x".into()), BgStatus::Error("x".into()));
        assert_ne!(BgStatus::Running, BgStatus::Done);
    }

    #[test]
    fn test_bg_manager_not_full() {
        let m = BgManager::new();
        assert!(!m.is_full());
    }

    #[test]
    fn test_bg_session_debug() {
        let s = BgSession {
            id: 1,
            prompt: "test".into(),
            status: BgStatus::Running,
        };
        let debug = format!("{s:?}");
        assert!(debug.contains("test"));
    }

    #[tokio::test]
    async fn spawn_completes_and_reports_done() {
        let mut m = BgManager::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = Arc::new(Mutex::new(make_agent(Arc::new(MockProvider::new(
            "mock",
            "mock-model",
        )))));
        let id = m.spawn("hello".into(), agent, tx);
        assert_eq!(m.get(id).unwrap().status, BgStatus::Running);

        let (done_id, status) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .expect("completion within 10s")
            .expect("channel open");
        assert_eq!(done_id, id);
        assert_eq!(status, BgStatus::Done);

        // Terminal status removes the task handle; a finished session cannot
        // be cancelled.
        m.update_status(id, status);
        assert!(!m.cancel(id));
        m.shutdown().await;
    }

    #[tokio::test]
    async fn cancel_running_session_marks_and_stops_it() {
        let mut m = BgManager::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = Arc::new(Mutex::new(make_agent(Arc::new(HungProvider))));
        let id = m.spawn("hang".into(), agent, tx);

        assert!(m.cancel(id));
        assert_eq!(
            m.get(id).unwrap().status,
            BgStatus::Error("cancelled".into())
        );
        // Second cancel is a no-op (no longer Running).
        assert!(!m.cancel(id));
        // shutdown joins the aborted handle without hanging.
        m.shutdown().await;
    }

    #[tokio::test]
    async fn drop_running_session_aborts_task() {
        let mut m = BgManager::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = Arc::new(Mutex::new(make_agent(Arc::new(HungProvider))));
        let id = m.spawn("hang".into(), agent, tx);
        assert!(m.drop(id));
        assert!(m.get(id).is_none());
        m.shutdown().await;
    }

    #[tokio::test]
    async fn shutdown_cancels_and_joins_running_tasks() {
        let mut m = BgManager::new();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = Arc::new(Mutex::new(make_agent(Arc::new(HungProvider))));
        let id = m.spawn("hang".into(), agent, tx);
        m.shutdown().await;
        assert_eq!(
            m.get(id).unwrap().status,
            BgStatus::Error("cancelled".into())
        );
    }
}
