//! 自动驾驶（`/autopilot`）：turn 落定后的推荐**不再等 Tab**，直接作为下一轮
//! 输入执行；每轮落定后把本轮的自动提交推上远端，直到推不动为止。
//!
//! 链的驱动在 [`super::runtime::TuiRuntime::run_autopilot`]；本模块只放
//! **可独立测试的决策逻辑**——停止条件矩阵与推送结果的通知文案。git 的
//! 自动提交本身早已存在（`GitWorkflow::commit_auto`，Aider 路线：每次写
//! 工具调用后按路径外科提交），autopilot 只补「推送」与「接续」两环。
//!
//! 停止条件（做到不能做为止）：
//! - 建议 `None`：本轮链完成（模式保持 on，下一条用户消息开启新链）；
//! - turn 失败：失败后的自动重试是无界烧 token，停链交还用户；
//! - turn 被取消（Esc / Ctrl-C）：用户接管信号，停链；
//! - 轮数上限（`/autopilot max <N>`，默认 [`super::state::AUTOPILOT_DEFAULT_MAX_TURNS`]）；
//! - 建议以 `/` 开头：斜杠命令走不同的权限面，不自动执行。

use dtcloud_code_core::agent::{TurnStatus, TurnSummary};
use dtcloud_code_core::git_workflow::PushOutcome;

/// 一轮 turn 落定后的链决策。
pub(crate) enum AutoAction {
    /// 以该建议作为下一轮输入继续链。
    Run(String),
    /// 停链，向会话追加这条说明（None = 静默停）。
    Stop(Option<&'static str>),
}

/// 链内每次迭代前调用：该继续跑还是停。`status` 是刚落定的 turn 终态，
/// `suggestion` 是 `execute_turn` 收尾生成的建议（可被用户打字失效）。
#[must_use]
pub(crate) fn autopilot_next(
    status: TurnStatus,
    suggestion: Option<&str>,
    turns_done: u32,
    max_turns: u32,
) -> AutoAction {
    // 用户接管信号：停链，且清掉「继续刚才未完成的任务」这条建议——
    // 用户刚刚亲手取消的就是这个任务，不该再推荐继续它。
    if status == TurnStatus::Cancelled {
        return AutoAction::Stop(Some("♾ turn 被取消，自动驾驶已停止。"));
    }
    // 失败后的自动重试是无界烧 token；修完用户可用 /autopilot on 继续。
    if status == TurnStatus::Failed {
        return AutoAction::Stop(Some("♾ turn 失败，自动驾驶已停止（处理后重新开启即可）。"));
    }
    if turns_done >= max_turns {
        return AutoAction::Stop(Some(
            "♾ 达到轮数上限，自动驾驶停止（/autopilot max <N> 调整上限）。",
        ));
    }
    let Some(suggestion) = suggestion else {
        // 无建议 = 推不动了：本轮链完成。模式保持 on。
        return AutoAction::Stop(Some("♾ 自动驾驶：没有更多建议，本轮链完成。"));
    };
    if suggestion.starts_with('/') {
        // 斜杠命令走不同的权限面，不自动执行；交还用户手动决定。
        return AutoAction::Stop(None);
        // 说明由调用方在停链时拼（带具体命令名）。
    }
    AutoAction::Run(suggestion.to_string())
}

/// 推送结果 → 会话通知。`None` = 静默（UpToDate / 环境不适用不刷屏）。
#[must_use]
pub(crate) fn push_note(outcome: &PushOutcome) -> Option<String> {
    match outcome {
        PushOutcome::Pushed(note) => Some(format!("♾ ⇪ 已推送 {note}")),
        // push 失败不中断链：提交已在本地，远端问题事后补推即可。
        PushOutcome::Failed(err) => Some(format!("♾ ⇪ 推送失败：{err}（提交已在本地）")),
        PushOutcome::RefusedDefaultBranch(branch) => Some(format!(
            "♾ ⇪ 当前在 {branch}，不自动 push（提交已在本地）；请确认后手动推送。"
        )),
        PushOutcome::UpToDate | PushOutcome::Skipped(_) => None,
    }
}

/// 失败 / 取消之外的 turn 是否值得把 HEAD 推上去（纯函数便于测试：
/// 只有 Completed 才推；Failed/Cancelled 链将停止，不推）。
#[must_use]
pub(crate) fn should_push_after(status: TurnStatus, summary: Option<&TurnSummary>) -> bool {
    status == TurnStatus::Completed && summary.is_some_and(|s| !s.files_changed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_suggestion_runs_next() {
        assert!(matches!(
            autopilot_next(TurnStatus::Completed, Some("运行测试"), 0, 10),
            AutoAction::Run(s) if s == "运行测试"
        ));
    }

    #[test]
    fn cancellation_stops_the_chain_and_would_not_suggest_continuing() {
        let action = autopilot_next(TurnStatus::Cancelled, Some("继续刚才未完成的任务"), 1, 10);
        assert!(matches!(action, AutoAction::Stop(Some(msg)) if msg.contains("取消")));
    }

    #[test]
    fn a_failed_turn_stops_the_chain() {
        let action = autopilot_next(TurnStatus::Failed, Some("分析上面的错误并修复问题"), 1, 10);
        assert!(matches!(action, AutoAction::Stop(Some(msg)) if msg.contains("失败")));
    }

    #[test]
    fn the_turn_cap_stops_the_chain() {
        let action = autopilot_next(TurnStatus::Completed, Some("运行测试"), 10, 10);
        assert!(matches!(action, AutoAction::Stop(Some(msg)) if msg.contains("上限")));
    }

    #[test]
    fn no_suggestion_means_the_chain_is_done_but_the_mode_stays() {
        // 文案必须说清「链完成」而非「模式关闭」——下一条用户消息会再开链。
        let action = autopilot_next(TurnStatus::Completed, None, 2, 10);
        assert!(matches!(action, AutoAction::Stop(Some(msg)) if msg.contains("本轮链完成")));
    }

    #[test]
    fn slash_command_suggestions_are_never_auto_executed() {
        let action = autopilot_next(TurnStatus::Completed, Some("/diff 通览全部修改"), 1, 10);
        assert!(matches!(action, AutoAction::Stop(None)));
    }

    #[test]
    fn push_notes_are_visible_only_for_meaningful_outcomes() {
        assert_eq!(
            push_note(&PushOutcome::Pushed("work → (2 commits)".into())).as_deref(),
            Some("♾ ⇪ 已推送 work → (2 commits)")
        );
        assert!(push_note(&PushOutcome::Failed("connection reset".into()))
            .unwrap()
            .contains("提交已在本地"));
        assert!(
            push_note(&PushOutcome::RefusedDefaultBranch("master".into()))
                .unwrap()
                .contains("master")
        );
        assert_eq!(push_note(&PushOutcome::UpToDate), None);
        assert_eq!(push_note(&PushOutcome::Skipped("no remote".into())), None);
    }

    #[test]
    fn push_happens_only_for_completed_turns_with_changes() {
        let summary = TurnSummary {
            duration_ms: 1,
            rounds: 1,
            tool_calls: 1,
            prompt_tokens: 1,
            completion_tokens: 1,
            cached_tokens: 0,
            files_changed: vec!["a.rs".into()],
            commands: Vec::new(),
        };
        assert!(should_push_after(TurnStatus::Completed, Some(&summary)));
        assert!(!should_push_after(TurnStatus::Completed, None));
        assert!(!should_push_after(TurnStatus::Failed, Some(&summary)));
        assert!(!should_push_after(TurnStatus::Cancelled, Some(&summary)));
    }
}
