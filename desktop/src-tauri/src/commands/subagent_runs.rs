//! Desktop 内嵌子代理的运行态注册表（15.3b，G3「三套并行状态源」的 desktop 端）。
//!
//! `subagent_run` 改为真后台（!301 语义）：spawn 即登记，命令立即返回 id；
//! 完成/失败/取消回填状态与 usage。`subagents_list` 聚合本表 + task_registry
//! （cross-process，含 15.3a 的 usage/result_ref 列）；`subagent_cancel`
//! 单条取消——inline 走 cancel token，cross-process 走 15.2a 的取消标记文件。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use tokio_util::sync::CancellationToken;

/// 一条 desktop 内嵌子代理运行记录。
#[derive(Debug, Clone)]
pub struct SubagentRun {
    pub id: String,
    pub agent_name: String,
    pub task: String,
    /// running | done | error | cancelled
    pub status: String,
    pub result: Option<String>,
    pub error: Option<String>,
    pub tokens_prompt: Option<u32>,
    pub tokens_completion: Option<u32>,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub(crate) cancel: CancellationToken,
}

fn runs() -> &'static Mutex<HashMap<String, SubagentRun>> {
    static RUNS: OnceLock<Mutex<HashMap<String, SubagentRun>>> = OnceLock::new();
    RUNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// spawn 前登记（状态 running）。同 id 重复登记覆盖——调用方用 uuid。
pub fn register(id: String, agent_name: String, task: String, cancel: CancellationToken) {
    let run = SubagentRun {
        id: id.clone(),
        agent_name,
        task,
        status: "running".into(),
        result: None,
        error: None,
        tokens_prompt: None,
        tokens_completion: None,
        started_at: now_iso(),
        finished_at: None,
        cancel,
    };
    if let Ok(mut map) = runs().lock() {
        map.insert(id, run);
    }
}

/// 终态回填（done/error/cancelled）。
pub fn finish(
    id: &str,
    status: &str,
    result: Option<String>,
    error: Option<String>,
    tokens_prompt: Option<u32>,
    tokens_completion: Option<u32>,
) {
    if let Ok(mut map) = runs().lock() {
        if let Some(run) = map.get_mut(id) {
            run.status = status.to_string();
            run.result = result;
            run.error = error;
            run.tokens_prompt = tokens_prompt;
            run.tokens_completion = tokens_completion;
            run.finished_at = Some(now_iso());
        }
    }
}

/// 协作取消：trip cancel token（agent.run 观察自身令牌返回），状态由
/// 运行任务经 [`finish`] 落 cancelled。未知 id 或已非 running 返回 false。
pub fn cancel(id: &str) -> bool {
    if let Ok(mut map) = runs().lock() {
        if let Some(run) = map.get_mut(id) {
            if run.status == "running" {
                run.cancel.cancel();
                return true;
            }
        }
    }
    false
}

/// 快照（list 用；cancel token 不外泄）。
pub fn list() -> Vec<SubagentRun> {
    runs()
        .lock()
        .map(|map| map.values().cloned().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_finish_cancel_lifecycle() {
        let id = "test-run-1".to_string();
        register(
            id.clone(),
            "search".into(),
            "do".into(),
            CancellationToken::new(),
        );
        let snapshot = list().into_iter().find(|r| r.id == id).expect("registered");
        assert_eq!(snapshot.status, "running");
        assert!(snapshot.finished_at.is_none());

        assert!(cancel(&id), "running 可取消");
        finish(&id, "cancelled", None, None, None, None);
        let snapshot = list()
            .into_iter()
            .find(|r| r.id == id)
            .expect("still there");
        assert_eq!(snapshot.status, "cancelled");
        assert!(snapshot.finished_at.is_some());
        // 终态后重复取消是 no-op。
        assert!(!cancel(&id));
    }

    #[test]
    fn finish_records_usage() {
        let id = "test-run-2".to_string();
        register(
            id.clone(),
            "reviewer".into(),
            "review".into(),
            CancellationToken::new(),
        );
        finish(&id, "done", Some("out".into()), None, Some(11), Some(22));
        let snapshot = list().into_iter().find(|r| r.id == id).expect("registered");
        assert_eq!(snapshot.tokens_prompt, Some(11));
        assert_eq!(snapshot.tokens_completion, Some(22));
        assert_eq!(snapshot.result.as_deref(), Some("out"));
    }
}
