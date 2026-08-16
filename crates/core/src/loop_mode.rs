//! Repeating task mode (`/loop`) — 对标 AtomCode `/loop` 命令。
//!
//! `/loop <prompt>` runs the agent on a task repeatedly:
//! - Each turn: agent processes the prompt → completes → loop back
//! - `/loop stop` halts the current loop
//! - `/loop status` shows current loop state
//!
//! The loop manager is a per-session singleton that tracks whether a loop is
//! active and how many iterations have run. Max iterations and an auto-stop
//! predicate prevent runaway infinite loops.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

/// Per-session loop state. Shared via `Arc` so both the REPL/TUI event loop
/// and the background agent runner can read/write it.
pub struct LoopState {
    pub active: AtomicBool,
    pub iterations: AtomicU32,
    pub max_iterations: u32,
    pub prompt: String,
    pub stop_requested: AtomicBool,
}

impl Default for LoopState {
    fn default() -> Self {
        Self {
            active: AtomicBool::new(false),
            iterations: AtomicU32::new(0),
            max_iterations: 0,
            prompt: String::new(),
            stop_requested: AtomicBool::new(false),
        }
    }
}

impl LoopState {
    pub fn new(prompt: String, max_iterations: u32) -> Self {
        Self {
            active: AtomicBool::new(true),
            iterations: AtomicU32::new(0),
            max_iterations: if max_iterations == 0 {
                100
            } else {
                max_iterations.min(100)
            },
            prompt,
            stop_requested: AtomicBool::new(false),
        }
    }

    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::Relaxed);
        self.active.store(false, Ordering::Relaxed);
    }

    pub fn should_continue(&self) -> bool {
        if self.stop_requested.load(Ordering::Relaxed) {
            return false;
        }
        if !self.active.load(Ordering::Relaxed) {
            return false;
        }
        let iter = self.iterations.load(Ordering::Relaxed);
        iter < self.max_iterations
    }

    pub fn next_iteration(&self) -> u32 {
        self.iterations.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn status_line(&self) -> String {
        let iter = self.iterations.load(Ordering::Relaxed);
        let active = self.active.load(Ordering::Relaxed);
        let stopped = self.stop_requested.load(Ordering::Relaxed);
        if stopped {
            format!(
                "Loop stopped at iteration {iter}/{max}",
                max = self.max_iterations
            )
        } else if active {
            format!(
                "Loop running: iteration {iter}/{max} — \"{prompt}\"",
                prompt = self.prompt,
                max = self.max_iterations
            )
        } else {
            format!(
                "Loop completed: {iter}/{max} iterations for \"{prompt}\"",
                prompt = self.prompt,
                max = self.max_iterations
            )
        }
    }
}

/// A lightweight, default-constructible loop state holder for shared use
/// in `ReplState`. The inner `Option` allows the `/loop` handler to set it
/// afresh, and `/loop stop` / `/loop status` read it via `Arc` clone.
#[derive(Default)]
pub struct LoopHandle {
    pub state: std::sync::RwLock<Option<Arc<LoopState>>>,
}

impl LoopHandle {
    pub fn set_active(&self, prompt: String, max_iterations: u32) -> Arc<LoopState> {
        // 防 prompt-injection 风格的「在循环未结束时反复发 /loop 新 prompt」
        // 导致的孤儿循环：先 request_stop 旧的（即便 /loop stop 没被显式调过，
        // 也要让旧 Arc 的 should_continue() 返回 false，bg task 自然退出），
        // 再换上新的。
        if let Some(prev) = self.get() {
            prev.request_stop();
        }
        let ls = Arc::new(LoopState::new(prompt, max_iterations));
        // 中毒恢复（into_inner）：写锁内只有一次 Option 赋值，中毒后恢复
        // 比级联 panic 更安全（/loop 句柄不该因一次 panic 永久不可用）。
        *self.state.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&ls));
        ls
    }

    pub fn get(&self) -> Option<Arc<LoopState>> {
        self.state
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn request_stop(&self) {
        if let Some(ls) = self.get() {
            ls.request_stop();
        }
    }

    pub fn status_line(&self) -> String {
        match self.get() {
            Some(ls) => ls.status_line(),
            None => "No active loop".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loop_state_new_is_active() {
        let ls = LoopState::new("test".into(), 10);
        assert!(ls.active.load(Ordering::Relaxed));
        assert!(!ls.stop_requested.load(Ordering::Relaxed));
        assert_eq!(ls.max_iterations, 10);
        assert_eq!(ls.iterations.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn loop_clamps_max_iterations() {
        let ls = LoopState::new("test".into(), 500);
        assert_eq!(ls.max_iterations, 100);
    }

    #[test]
    fn loop_should_continue_and_stop() {
        let ls = LoopState::new("test".into(), 3);
        assert!(ls.should_continue());
        assert_eq!(ls.next_iteration(), 1);
        assert!(ls.should_continue());
        assert_eq!(ls.next_iteration(), 2);
        assert!(ls.should_continue());
        assert_eq!(ls.next_iteration(), 3);
        assert!(!ls.should_continue());
    }

    #[test]
    fn loop_stop_request_stops() {
        let ls = LoopState::new("test".into(), 10);
        assert!(ls.should_continue());
        ls.request_stop();
        assert!(!ls.should_continue());
    }

    #[test]
    fn loop_status_line() {
        let ls = LoopState::new("do the thing".into(), 5);
        let status = ls.status_line();
        assert!(status.contains("do the thing"));
        assert!(status.contains("0/5"));
    }

    #[test]
    fn loop_handle_default() {
        let lh = LoopHandle::default();
        assert_eq!(lh.status_line(), "No active loop");
    }

    #[test]
    fn loop_handle_set_and_get() {
        let lh = LoopHandle::default();
        let ls = lh.set_active("fix bugs".into(), 3);
        assert_eq!(ls.max_iterations, 3);
        assert!(lh.get().is_some());
        assert!(lh.status_line().contains("fix bugs"));
    }

    /// 防孤儿循环：用户连续发两次 `/loop`（不同 prompt），第一次的 bg task
    /// 必须能收到停机信号——否则它会继续跑、并和第二个循环争同一 session。
    #[test]
    fn loop_handle_set_active_stops_previous_loop() {
        let lh = LoopHandle::default();
        let ls1 = lh.set_active("first".into(), 10);
        assert!(ls1.should_continue(), "first loop 启动后应继续");

        // 第二次 /loop：handle 应该让 ls1 停下来（孤儿保护）
        let ls2 = lh.set_active("second".into(), 5);
        assert!(
            !ls1.should_continue(),
            "set_active(2nd) 应让旧 Arc stop_requested=true"
        );
        assert!(ls2.should_continue(), "新 loop 应继续");
        // handle 当前状态是新 loop
        assert_eq!(lh.get().unwrap().prompt, "second");
        // 但 ls1（被旧 bg task 持有的 Arc）已 stop
        assert!(ls1.stop_requested.load(Ordering::Relaxed));
    }
}
