//! Goal token 预算闸门（batch13，RFC goal_token_budget D2/D4，对标 Qwen
//! Code）：per-goal 累计口径（prompt+completion，跨 turn/resume 持久于
//! goals.db），与窗口制 quota（usage.jsonl）正交。
//!
//! 软着陆语义（D4）：goal turn 的 executor 在每个**仍带工具调用**的轮次
//! 边界查一次；首次越界只警告（本轮工具不执行、补合成结果 + 注入收尾
//! 指令，给模型一轮收尾机会），警告后的那一轮仍在要工具才终止 turn
//! （[`crate::error::CoreError::BudgetExceeded`]）。`limit == 0` 表示不限
//! （默认）。
//!
//! 闸门是纯判定（无 I/O）：`spent_before` 由调用方（coordinator）注入，
//! 本轮增量用 agent 的实时 [`crate::agent::Agent::token_usage`] 与挂闸时的
//! 基线做差得到——该读数是 Agent **生命周期累计**（`run()` 不重置），直接
//! 加到已落库的累计上会把之前的 turn 重复计入。落库由 coordinator 在 turn
//! 边界统一做（单点写，避免每个轮次都打 SQLite）。

use std::sync::atomic::{AtomicBool, Ordering};

/// 闸门对一次边界检查的裁决。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetCheck {
    /// 未越界（或预算不限），照常执行本轮工具。
    Ok,
    /// 首次越界：本轮工具不执行，注入收尾指令。
    Warn,
    /// 已警告过仍在要工具：终止本轮 turn。
    Exceeded,
}

/// 一次 goal turn 的预算闸门。每个 turn 新建；`warned` 只在闸门生存期内
/// 有效——turn 结束由 coordinator 摘除。
#[derive(Debug)]
pub struct BudgetGate {
    /// 预算上限（token）；`0` = 不限。
    limit: u64,
    /// 不含 executor 本轮用量的已花总额：goals.db 累计 + 本轮先行消耗
    /// （planner）。
    spent_before: u64,
    /// 挂闸时 executor 的生命周期累计读数 `(prompt, completion)`。
    agent_baseline: (u32, u32),
    warned: AtomicBool,
}

impl BudgetGate {
    /// `agent_usage_now` 是挂闸这一刻 executor 的 `token_usage()`。
    #[must_use]
    pub fn new(limit: u64, spent_before: u64, agent_usage_now: (u32, u32)) -> Self {
        Self {
            limit,
            spent_before,
            agent_baseline: agent_usage_now,
            warned: AtomicBool::new(false),
        }
    }

    /// 边界判定：`agent_usage_now` 是 executor 此刻的生命周期累计，减去
    /// 基线即本轮用量。警告是粘性的：警告后本 turn 内不再放行新的工具轮。
    #[must_use]
    pub fn check(&self, agent_usage_now: (u32, u32)) -> BudgetCheck {
        if self.is_warned() {
            return BudgetCheck::Exceeded;
        }
        if self.limit == 0 {
            return BudgetCheck::Ok;
        }
        let turn_usage = u64::from(agent_usage_now.0.saturating_sub(self.agent_baseline.0))
            + u64::from(agent_usage_now.1.saturating_sub(self.agent_baseline.1));
        if self.spent_before.saturating_add(turn_usage) < self.limit {
            return BudgetCheck::Ok;
        }
        self.warned.store(true, Ordering::SeqCst);
        BudgetCheck::Warn
    }

    /// 本 turn 是否已发过越界警告（收尾轮据此直接结束，不再进入
    /// verify / auto-eval 的系统追加轮）。
    #[must_use]
    pub fn is_warned(&self) -> bool {
        self.warned.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_limit_means_unlimited() {
        let gate = BudgetGate::new(0, 0, (0, 0));
        assert_eq!(gate.check((u32::MAX, u32::MAX)), BudgetCheck::Ok);
        assert!(!gate.is_warned());
    }

    #[test]
    fn under_limit_executes_tools_normally() {
        let gate = BudgetGate::new(1_000, 600, (0, 0));
        assert_eq!(gate.check((100, 200)), BudgetCheck::Ok, "600+300 < 1000");
        assert!(!gate.is_warned());
    }

    #[test]
    fn lifetime_usage_is_rebased_so_earlier_turns_are_not_double_counted() {
        // 挂闸时 executor 的生命周期读数已是 900（之前的 turn 花的，其中
        // 700 已在 goals.db 累计里）。只有基线之上的部分算本轮。
        let gate = BudgetGate::new(1_000, 700, (900, 0));
        assert_eq!(gate.check((1_020, 30)), BudgetCheck::Ok, "700 + 150 = 850");
        assert_eq!(gate.check((1_100, 30)), BudgetCheck::Ok, "700 + 230 = 930");
        assert_eq!(
            gate.check((1_200, 0)),
            BudgetCheck::Warn,
            "700 + 300 = 1000 越界"
        );
    }

    #[test]
    fn first_crossing_warns_once_then_sticks() {
        let gate = BudgetGate::new(1_000, 900, (0, 0));
        assert_eq!(gate.check((50, 60)), BudgetCheck::Warn, "900+110 首次越界");
        assert!(gate.is_warned());
        assert_eq!(
            gate.check((51, 61)),
            BudgetCheck::Exceeded,
            "警告后不再放行"
        );
        assert_eq!(
            gate.check((0, 0)),
            BudgetCheck::Exceeded,
            "读数回落也不撤警告"
        );
    }

    #[test]
    fn exact_boundary_counts_as_over() {
        let gate = BudgetGate::new(1_000, 900, (0, 0));
        assert_eq!(
            gate.check((100, 0)),
            BudgetCheck::Warn,
            "恰好等于上限即越界"
        );
    }

    #[test]
    fn each_gate_has_its_own_warning_state() {
        let first = BudgetGate::new(10, 0, (0, 0));
        assert_eq!(first.check((10, 0)), BudgetCheck::Warn);
        let next_turn = BudgetGate::new(10, 0, (10, 0));
        assert!(!next_turn.is_warned(), "新 turn 的闸门不继承上一轮的警告");
        assert_eq!(next_turn.check((10, 0)), BudgetCheck::Ok, "基线上零增量");
        assert_eq!(next_turn.check((20, 0)), BudgetCheck::Warn);
    }
}
