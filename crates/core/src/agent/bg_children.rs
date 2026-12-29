//! 进程内后台子代理注册表（15.2b，D-01 OD-1「进程内 tokio::spawn」）。
//!
//! 与 [`crate::bg_session::BgManager`] 的分工：BgManager 是**宿主**（REPL/
//! serve）持有的用户级后台会话面；`BgChildren` 挂在父 [`Agent`](super::Agent)
//! 上，管理 `subagent` 工具 `bg:true` 产出的子代理——父取消联动、并发上限、
//! 结果回填。跨进程后台（`cross_process` + `bg`）不进本表：它由 task-run
//! v2 进程承载（退出存活），状态走 task_registry / inbox 事件（15.3a 统一状态源）。

use std::collections::HashMap;

use tokio_util::sync::CancellationToken;

/// 后台子代理状态。
#[derive(Debug, Clone, PartialEq)]
pub enum BgChildStatus {
    Running,
    Done,
    Cancelled,
    Error(String),
}

/// 一个后台子代理的登记项。`cancel` 是子 Agent 自己的取消令牌——取消走
/// 协作路径（agent.run 观察自身令牌返回 Cancelled），不 abort 句柄。
#[derive(Debug)]
pub struct BgChild {
    pub id: String,
    /// 角色与任务指令：15.3a 状态源统一时供 /tasks 与 serve API 展示。
    #[allow(dead_code)]
    pub role: String,
    #[allow(dead_code)]
    pub prompt: String,
    pub status: BgChildStatus,
    /// 完成后的最终回复（provenance 包裹由 spawn 侧生成后回填）。
    pub result: Option<String>,
    /// (prompt_tokens, completion_tokens)。
    pub usage: (u32, u32),
    pub(crate) cancel: CancellationToken,
    /// 运行中的 tokio 任务句柄；完成回填时被取走丢弃（任务已结束，
    /// join 无意义——不 abort 就不会泄漏）。
    pub(crate) handle: Option<tokio::task::JoinHandle<()>>,
}

/// 父 Agent 持有的后台子代理表。锁内不做任何 `.await`。
#[derive(Debug, Default)]
pub struct BgChildren {
    children: HashMap<String, BgChild>,
}

impl BgChildren {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一个刚 spawn 的后台子代理。
    pub fn insert(
        &mut self,
        id: String,
        role: String,
        prompt: String,
        cancel: CancellationToken,
        handle: tokio::task::JoinHandle<()>,
    ) {
        let child = BgChild {
            id: id.clone(),
            role,
            prompt,
            status: BgChildStatus::Running,
            result: None,
            usage: (0, 0),
            cancel,
            handle: Some(handle),
        };
        self.children.insert(id, child);
    }

    /// 运行中数量（并发上限判据）。
    #[must_use]
    pub fn count_running(&self) -> usize {
        self.children
            .values()
            .filter(|c| c.status == BgChildStatus::Running)
            .count()
    }

    /// 终态回填（运行任务收尾时调用）。
    pub fn finish(
        &mut self,
        id: &str,
        status: BgChildStatus,
        result: Option<String>,
        usage: (u32, u32),
    ) {
        if let Some(child) = self.children.get_mut(id) {
            child.status = status;
            child.result = result;
            child.usage = usage;
            child.handle = None;
        }
    }

    /// 协作取消一个子代理。未知 id 或已非 Running 返回 false。
    /// （15.3a 状态源统一前的保留 API——单条取消入口届时接 /tasks。）
    #[allow(dead_code)]
    pub fn cancel(&mut self, id: &str) -> bool {
        let Some(child) = self.children.get_mut(id) else {
            return false;
        };
        if child.status != BgChildStatus::Running {
            return false;
        }
        child.cancel.cancel();
        true
    }

    /// 父取消联动：取消全部 Running 子代理。
    pub fn cancel_all(&mut self) -> usize {
        let mut n = 0;
        for child in self.children.values_mut() {
            if child.status == BgChildStatus::Running {
                child.cancel.cancel();
                n += 1;
            }
        }
        n
    }

    /// 取走全部运行句柄（调用方在锁外 await——锁内不做任何 `.await`）。
    pub fn take_handles(&mut self) -> Vec<tokio::task::JoinHandle<()>> {
        self.children
            .values_mut()
            .filter_map(|c| c.handle.take())
            .collect()
    }

    /// 取消全部并等待运行句柄收敛（宿主优雅退出用）。
    /// 生产路径走 `Agent::shutdown_bg_children`（cancel_all + take_handles），
    /// 本方法保留给测试与 15.3a 的宿主接线。
    #[allow(dead_code)]
    pub async fn shutdown(&mut self) {
        self.cancel_all();
        let handles = self.take_handles();
        for handle in handles {
            let _ = handle.await;
        }
    }

    #[must_use]
    #[allow(dead_code)] // 15.3a 状态源统一前的保留 API
    pub fn get(&self, id: &str) -> Option<&BgChild> {
        self.children.get(id)
    }

    /// 按 id 稳定排序的清单（展示用）。
    #[must_use]
    pub fn list(&self) -> Vec<&BgChild> {
        let mut v: Vec<&BgChild> = self.children.values().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// 清理终态条目（展示面只关心 Running/最近完成时调用）。
    #[allow(dead_code)] // 15.3a 状态源统一前的保留 API
    pub fn retain_running(&mut self) {
        self.children
            .retain(|_, c| c.status == BgChildStatus::Running);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn count_running_and_cancel_all() {
        let mut reg = BgChildren::new();
        reg.insert(
            "a".into(),
            "r".into(),
            "p".into(),
            CancellationToken::new(),
            tokio::spawn(async {}),
        );
        reg.insert(
            "b".into(),
            "r".into(),
            "p".into(),
            CancellationToken::new(),
            tokio::spawn(async {}),
        );
        reg.finish("b", BgChildStatus::Done, Some("ok".into()), (1, 2));
        assert_eq!(reg.count_running(), 1);
        assert_eq!(reg.cancel_all(), 1, "只联动还在 Running 的");
        assert_eq!(reg.get("a").unwrap().status, BgChildStatus::Running);
        assert!(reg.get("b").unwrap().result.as_deref() == Some("ok"));
        assert_eq!(reg.get("b").unwrap().usage, (1, 2));
    }

    #[tokio::test]
    async fn cancel_unknown_and_shutdown() {
        let mut reg = BgChildren::new();
        assert!(!reg.cancel("nope"));
        reg.insert(
            "a".into(),
            "r".into(),
            "p".into(),
            CancellationToken::new(),
            tokio::spawn(async {}),
        );
        reg.shutdown().await;
        assert!(reg.get("a").unwrap().handle.is_none());
        // shutdown 后句柄已取走，重复调用安全。
        reg.shutdown().await;
    }

    #[tokio::test]
    async fn retain_running_drops_terminal() {
        let mut reg = BgChildren::new();
        reg.insert(
            "a".into(),
            "r".into(),
            "p".into(),
            CancellationToken::new(),
            tokio::spawn(async {}),
        );
        reg.finish("a", BgChildStatus::Cancelled, None, (0, 0));
        reg.retain_running();
        assert!(reg.get("a").is_none());
    }
}
