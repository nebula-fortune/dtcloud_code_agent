//! 子代理运行态统一快照（15.3a，G3「三套并行状态源」收口的第一层）。
//!
//! 单向映射，不做状态合并：
//! - **inline 后台**：`agent/bg_children.rs` 注册表（进程内，随宿主消亡）；
//! - **cross-process**：`task_registry.rs` 任务表（跨进程，退出存活）。
//!
//! 消费方（serve `/api/subagents`、daemon IPC 面、15.3b 三端 UI）只认本
//! 模块的 [`SubagentSnapshot`]，不直接触达两个底层源。

use crate::agent::bg_children::{BgChild, BgChildStatus, BgChildren};
use crate::task_registry::{self, TaskRecord};
use serde::Serialize;

/// 子代理执行面。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentKind {
    /// 进程内后台（inline + bg:true）。
    InlineBg,
    /// 跨进程任务（cross_process；task-run v2 承载）。
    CrossProcess,
}

/// 统一状态词汇：Pending 只来自 registry（等待 runner 认领）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentStatus {
    Running,
    Pending,
    Done,
    Cancelled,
    Blocked,
    Error(String),
}

/// 一个后台子代理的统一快照。
#[derive(Debug, Clone, Serialize)]
pub struct SubagentSnapshot {
    pub id: String,
    pub kind: SubagentKind,
    pub role: String,
    pub status: SubagentStatus,
    pub prompt: String,
    pub result: Option<String>,
    pub tokens_prompt: Option<u32>,
    pub tokens_completion: Option<u32>,
    /// 父会话 id（inline = 所属会话；cross_process = registry 的 parent_id）。
    pub session_id: Option<String>,
    pub created_at: Option<String>,
    pub last_activity: Option<String>,
    /// cross-process：终态事件文件引用；inline 为 None（结果直接内联）。
    pub result_ref: Option<String>,
}

fn map_status(s: &BgChildStatus) -> SubagentStatus {
    match s {
        BgChildStatus::Running => SubagentStatus::Running,
        BgChildStatus::Done => SubagentStatus::Done,
        BgChildStatus::Cancelled => SubagentStatus::Cancelled,
        BgChildStatus::Error(e) => SubagentStatus::Error(e.clone()),
    }
}

/// inline 后台注册表 → 快照（session_id 由调用方挂上）。
#[must_use]
pub fn from_bg_children(session_id: &str, reg: &BgChildren) -> Vec<SubagentSnapshot> {
    reg.list()
        .into_iter()
        .map(|c: &BgChild| SubagentSnapshot {
            id: c.id.clone(),
            kind: SubagentKind::InlineBg,
            role: c.role.clone(),
            status: map_status(&c.status),
            prompt: c.prompt.clone(),
            result: c.result.clone(),
            tokens_prompt: Some(c.usage.0),
            tokens_completion: Some(c.usage.1),
            session_id: Some(session_id.to_string()),
            created_at: None,
            last_activity: None,
            result_ref: None,
        })
        .collect()
}

fn registry_status(status: &str) -> SubagentStatus {
    match status {
        "pending" => SubagentStatus::Pending,
        "running" => SubagentStatus::Running,
        "done" => SubagentStatus::Done,
        "cancelled" => SubagentStatus::Cancelled,
        "blocked" => SubagentStatus::Blocked,
        other => SubagentStatus::Error(other.to_string()),
    }
}

/// registry 任务表 → 快照（全量记录；调用方可按需过滤）。
#[must_use]
pub fn from_task_records(records: &[TaskRecord]) -> Vec<SubagentSnapshot> {
    records
        .iter()
        .map(|r: &TaskRecord| SubagentSnapshot {
            id: r.id.clone(),
            kind: SubagentKind::CrossProcess,
            role: r.type_name.clone(),
            status: registry_status(&r.status),
            // payload 是 v2 JSON（对象或双重编码字符串），提示词只留给
            // 结果引用——快照里不带 payload 原文，避免把父上下文泄给
            // 无差别读者；需要时经 result_ref 读终态事件。
            prompt: String::new(),
            result: r.error.clone(),
            tokens_prompt: r.tokens_prompt,
            tokens_completion: r.tokens_completion,
            session_id: r.parent_id.clone(),
            created_at: Some(r.created_at.clone()),
            last_activity: r.last_activity.clone(),
            result_ref: r.result_ref.clone(),
        })
        .collect()
}

/// 聚合入口：读 registry 并映射。registry 不可用（无 HOME 等）返回空——
/// inline 快照不依赖 registry，调用方应把两者拼接。
pub fn from_registry() -> Vec<SubagentSnapshot> {
    match task_registry::init_registry() {
        Ok(conn) => {
            let records = task_registry::list_tasks(&conn, None).unwrap_or_default();
            from_task_records(&records)
        }
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn inline_snapshot_maps_status_and_usage() {
        let mut reg = BgChildren::new();
        reg.insert(
            "a".into(),
            "explore".into(),
            "survey".into(),
            Default::default(),
            tokio::spawn(async {}),
        );
        reg.finish("a", BgChildStatus::Done, Some("out".into()), (10, 20));
        let snaps = from_bg_children("sess-1", &reg);
        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].kind, SubagentKind::InlineBg);
        assert_eq!(snaps[0].status, SubagentStatus::Done);
        assert_eq!(snaps[0].tokens_prompt, Some(10));
        assert_eq!(snaps[0].session_id.as_deref(), Some("sess-1"));
    }

    #[test]
    fn registry_records_map_all_statuses() {
        let mk = |status: &str| TaskRecord {
            id: "t".into(),
            type_name: "reviewer".into(),
            status: status.into(),
            payload: "{}".into(),
            parent_id: Some("sess".into()),
            session_id: None,
            error: None,
            created_at: "2026-01-01".into(),
            finished_at: None,
            tokens_prompt: Some(5),
            tokens_completion: Some(7),
            last_activity: Some("2026-01-01".into()),
            result_ref: Some("inbox/x.json".into()),
        };
        let records: Vec<TaskRecord> = [
            "pending",
            "running",
            "done",
            "cancelled",
            "blocked",
            "weird",
        ]
        .iter()
        .map(|s| mk(s))
        .collect();
        let snaps = from_task_records(&records);
        assert_eq!(snaps.len(), 6);
        assert!(matches!(snaps[0].status, SubagentStatus::Pending));
        assert!(matches!(snaps[1].status, SubagentStatus::Running));
        assert!(matches!(snaps[2].status, SubagentStatus::Done));
        assert!(matches!(snaps[3].status, SubagentStatus::Cancelled));
        assert!(matches!(snaps[4].status, SubagentStatus::Blocked));
        assert!(matches!(snaps[5].status, SubagentStatus::Error(_)));
        assert_eq!(snaps[2].tokens_completion, Some(7));
        assert_eq!(snaps[2].kind, SubagentKind::CrossProcess);
    }
}
