//! Background session manager: run agent tasks in background tokio tasks.

use crate::agent::Agent;

use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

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

/// Background session manager (max 16 slots).
pub struct BgManager {
    sessions: HashMap<usize, BgSession>,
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

        let agent_clone = agent.clone();
        let prompt_clone = prompt.clone();

        tokio::spawn(async move {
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

        id
    }

    /// Update session status.
    pub fn update_status(&mut self, id: usize, status: BgStatus) {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.status = status;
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

    /// Drop a session.
    pub fn drop(&mut self, id: usize) -> bool {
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
}
