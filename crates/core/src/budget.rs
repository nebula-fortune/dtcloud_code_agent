//! Goal token 预算闸门（batch13，RFC goal_token_budget D2/D4，对标 Qwen
//! Code）：per-goal 累计口径（prompt+completion，跨 turn/resume 持久于
//! goals.db），与窗口制 quota（usage.jsonl）正交。
//!
//! 软着陆语义（D4）：goal turn 的每个工具轮次边界查一次；**首次越界只
//! 警告**（注入收尾指令，给模型一轮收尾机会），警告后仍继续开工才在下一
//! 边界终止本轮（[`crate::error::CoreError::BudgetExceeded`]）。`limit == 0`
//! 表示不限（默认）。
//!
//! 闸门是纯判定（无 I/O）：`spent_before` 由调用方（coordinator）在 turn
//! 入口从 goals.db 读出注入，本轮内的增量用 agent 的实时 `token_usage()`
//! 累计判定；落库由 coordinator 在 turn 边界统一做（单点写，避免每轮次
//! 都打 SQLite）。

use std::sync::atomic::{AtomicBool, Ordering};

/// 闸门对一次边界检查的裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetCheck {
    /// 未越界（或预算不限），继续。
    Ok,
    /// 首次越界：注入收尾指令，给一轮软收尾机会。
    Warn,
    /// 已警告过仍在开工：终止本轮 turn。
    Exceeded,
}

/// 一次 goal turn 的预算闸门。每个 turn 新建（spent_before 是该 turn 入口
/// 的累计快照）；`warned` 只在闸门生存期内有效——turn 结束即丢弃。
#[derive(Debug)]
pub struct BudgetGate {
    /// 预算上限（token）；`0` = 不限。
    limit: u64,
    /// turn 入口时该 goal 的已累计消耗（goals.db 读数）。
    spent_before: u64,
    warned: AtomicBool,
}

impl BudgetGate {
    #[must_use]
    pub fn new(limit: u64, spent_before: u64) -> Self {
        Self {
            limit,
            spent_before,
            warned: AtomicBool::new(false),
        }
    }

    /// 边界判定：`turn_usage` 是本轮 agent 到此刻的实时 (prompt, completion)
    /// 累计。纯函数，无锁争用（一个 gate 只被一个 turn 的一个 agent 用）。
    /// 警告是粘性的：agent 的用量累计单调不减，警告后理应只增；即便防御性
    /// 地读到回落值（不发生的形态），本 turn 内也不再放行新一轮开工。
    #[must_use]
    pub fn check(&self, turn_usage: (u32, u32)) -> BudgetCheck {
        if self.warned.load(Ordering::SeqCst) {
            return BudgetCheck::Exceeded;
        }
        if self.limit == 0 {
            return BudgetCheck::Ok;
        }
        let total = self.spent_before + u64::from(turn_usage.0) + u64::from(turn_usage.1);
        if total < self.limit {
            return BudgetCheck::Ok;
        }
        self.warned.store(true, Ordering::SeqCst);
        BudgetCheck::Warn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_limit_means_unlimited() {
        let gate = BudgetGate::new(0, 0);
        assert_eq!(gate.check((u32::MAX, u32::MAX)), BudgetCheck::Ok);
    }

    #[test]
    fn under_limit_is_ok() {
        let gate = BudgetGate::new(1_000, 600);
        assert_eq!(gate.check((100, 200)), BudgetCheck::Ok, "600+300 < 1000");
    }

    #[test]
    fn first_crossing_warns_then_exceeds() {
        let gate = BudgetGate::new(1_000, 900);
        assert_eq!(gate.check((50, 60)), BudgetCheck::Warn, "1010 ≥ 1000 首次");
        assert_eq!(gate.check((1, 1)), BudgetCheck::Exceeded, "警告后不再放行");
    }

    #[test]
    fn exact_boundary_counts_as_over() {
        let gate = BudgetGate::new(1_000, 900);
        assert_eq!(
            gate.check((100, 0)),
            BudgetCheck::Warn,
            "恰好等于上限即越界"
        );
    }

    #[test]
    fn warn_only_fires_once_even_across_many_checks() {
        let gate = BudgetGate::new(10, 0);
        assert_eq!(gate.check((10, 0)), BudgetCheck::Warn);
        assert_eq!(gate.check((0, 0)), BudgetCheck::Exceeded);
        assert_eq!(gate.check((0, 0)), BudgetCheck::Exceeded);
    }
}
