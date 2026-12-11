//! 会话运行态注册表：并行（PR3）的地基。
//!
//! 现状是单一 `AppState.chat_cancel_token` + 单一 `session_id`：取消会串台，
//! 也无法回答「哪个会话在跑」。本模块把这两件事拆到**会话维度**：
//!
//! - 每个会话一条 [`SessionRuntime`]：自己的取消令牌、状态、开始时间
//! - 注册表本身不持有 agent（agent 仍每次 `chat_send` 重建），只持有取消令牌
//!   的克隆与状态——CancellationToken clone 之间共享状态，因此 `chat_cancel`
//!   触发后 core 的 turn 循环/流式读取/工具执行都会响应
//!
//! 本阶段（3a）只做「地基」：行为对单会话用户完全等价（只有一条记录），
//! 但取消已经按会话隔离，`session_runtime_list` 也能如实回答运行态。
//! 真正并行（每会话 agent 实例 + 并发上限）与 worktree 隔离在 3b/3c。

use std::collections::HashMap;
use std::time::Instant;

/// 一次 turn 的运行态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// 没有在跑的 turn。
    Idle,
    /// 正在跑。
    Running,
    /// 并发已满，排队等空位（不是失败）。
    Queued,
    /// 上一轮成功结束。
    Done,
    /// 上一轮失败或被取消。
    Failed,
}

impl SessionStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Queued => "queued",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

/// 单个会话的运行态记录。
#[derive(Debug, Clone)]
pub struct SessionRuntime {
    pub cancel: tokio_util::sync::CancellationToken,
    pub status: SessionStatus,
    pub started_at: Option<Instant>,
}

impl Default for SessionRuntime {
    fn default() -> Self {
        Self {
            cancel: tokio_util::sync::CancellationToken::new(),
            status: SessionStatus::Idle,
            started_at: None,
        }
    }
}

/// 会话 id → 运行态。
pub type SessionRuntimeMap = HashMap<String, SessionRuntime>;

/// 用**调用方已有的**取消令牌登记开跑。
///
/// 生产路径用它：agent 自己持有令牌（core 的 turn 循环/流式读取/工具执行都
/// 监听那份），注册表只保存同一个令牌的克隆——取消时触发一次，agent 侧立即可见。
pub fn begin_turn_with(
    map: &mut SessionRuntimeMap,
    session_id: &str,
    cancel: tokio_util::sync::CancellationToken,
) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.cancel = cancel;
    runtime.status = SessionStatus::Running;
    runtime.started_at = Some(Instant::now());
}

/// 结束一轮并写入终态。
pub fn finish_turn(map: &mut SessionRuntimeMap, session_id: &str, status: SessionStatus) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.status = status;
    runtime.started_at = None;
}

/// 并发已满时标记排队：**不是失败**，等拿到空位后由 `begin_turn_with` 改回 running。
pub fn mark_queued(map: &mut SessionRuntimeMap, session_id: &str) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.status = SessionStatus::Queued;
    runtime.started_at = None;
}

/// 取消某会话当前 turn；返回是否确有在跑的轮次。
pub fn cancel_turn(map: &mut SessionRuntimeMap, session_id: &str) -> bool {
    match map.get(session_id) {
        Some(runtime) if runtime.status == SessionStatus::Running => {
            runtime.cancel.cancel();
            true
        }
        _ => false,
    }
}

/// 供前端读取的运行态快照：`(session_id, status, elapsed_secs)`。
#[must_use]
pub fn snapshot(map: &SessionRuntimeMap) -> Vec<(String, &'static str, Option<u64>)> {
    map.iter()
        .map(|(id, runtime)| {
            (
                id.clone(),
                runtime.status.as_str(),
                runtime.started_at.map(|t| t.elapsed().as_secs()),
            )
        })
        .collect()
}

/// 会话运行态列表：前端据此显示「运行中 / 完成 / 失败」徽标。
///
/// 本增量只提供数据源；UI 接入在下一增量（与事件按会话路由一起做，否则徽标
/// 会先于路由出现，容易被误读成「已经能并行」）。
#[tauri::command]
pub async fn session_runtime_list(
    state: tauri::State<'_, super::state::AppState>,
) -> Result<Vec<serde_json::Value>, String> {
    let map = state.runtime.lock().await;
    Ok(snapshot(&map)
        .into_iter()
        .map(|(id, status, elapsed)| {
            serde_json::json!({
                "session_id": id,
                "status": status,
                "elapsed_secs": elapsed,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个新令牌并按**生产同款**路径登记（`begin_turn_with`），
    /// 让测试覆盖真实调用形状而不是另造入口。
    fn start(map: &mut SessionRuntimeMap, id: &str) -> tokio_util::sync::CancellationToken {
        let token = tokio_util::sync::CancellationToken::new();
        begin_turn_with(map, id, token.clone());
        token
    }

    #[test]
    fn begin_turn_marks_running_and_returns_fresh_token() {
        let mut map = SessionRuntimeMap::new();
        let first = start(&mut map, "s1");
        assert_eq!(map["s1"].status, SessionStatus::Running);
        assert!(!first.is_cancelled());

        // 同一会话再开一轮 → 换新令牌：取消**旧**令牌不得影响当前登记的那份。
        // （CancellationToken 不实现 PartialEq，所以用「取消旧的不生效」来验证
        // 确实换了新令牌，这比比较地址更能说明真实语义。）
        let second = start(&mut map, "s1");
        first.cancel();
        assert!(
            !map["s1"].cancel.is_cancelled(),
            "旧令牌的取消不得影响新一轮"
        );
        assert!(!second.is_cancelled());
    }

    #[test]
    fn cancel_targets_only_the_requested_session() {
        let mut map = SessionRuntimeMap::new();
        let a = start(&mut map, "a");
        let b = start(&mut map, "b");

        assert!(cancel_turn(&mut map, "a"));
        assert!(a.is_cancelled(), "a 的令牌必须被触发");
        assert!(!b.is_cancelled(), "取消 a 不得波及 b");
    }

    #[test]
    fn cancel_of_idle_session_reports_false() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "s");
        finish_turn(&mut map, "s", SessionStatus::Done);
        assert!(!cancel_turn(&mut map, "s"), "没有在跑的轮次");
        assert!(!cancel_turn(&mut map, "missing"));
    }

    #[test]
    fn finish_turn_records_terminal_status_and_clears_start() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "s");
        assert!(map["s"].started_at.is_some());
        finish_turn(&mut map, "s", SessionStatus::Failed);
        assert_eq!(map["s"].status, SessionStatus::Failed);
        assert!(map["s"].started_at.is_none());
    }

    #[test]
    fn mark_queued_is_not_terminal() {
        // 并发满时排队的会话不是失败：拿到空位后必须能改回 running。
        let mut map = SessionRuntimeMap::new();
        mark_queued(&mut map, "s");
        assert_eq!(map["s"].status, SessionStatus::Queued);
        assert!(map["s"].started_at.is_none(), "排队中没有开始时间");

        let _ = start(&mut map, "s");
        assert_eq!(map["s"].status, SessionStatus::Running);
        assert!(map["s"].started_at.is_some());
    }

    #[test]
    fn snapshot_exposes_status_for_frontend() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "running");
        start(&mut map, "done");
        finish_turn(&mut map, "done", SessionStatus::Done);

        let rows = snapshot(&map);
        let status_of = |id: &str| {
            rows.iter()
                .find(|(row_id, _, _)| row_id == id)
                .map(|(_, status, _)| *status)
                .unwrap()
        };
        assert_eq!(status_of("running"), "running");
        assert_eq!(status_of("done"), "done");
    }
}
