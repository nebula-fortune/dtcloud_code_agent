//! 「下一步建议」规则引擎（TUI 输入框的灰色推荐，对标 MiniMax Code 的
//! prompt suggestions——turn 结束且输入为空时显示，Tab 整句填入）。
//!
//! 首期是**确定性规则**：从本轮结果（[`TurnStatus`] / [`TurnSummary`] /
//! 上一条用户输入）推导「可能想说的下一句」，本地即时、零成本零依赖。
//! [`next_suggestion`] 是纯函数、首中即返；后续若引入模型生成（异步、需
//! 事件回传），替换 `execute_turn` 里的这一个调用点即可，渲染与键位不变。
//!
//! 设计约束：**无动作不噪声**——普通完成、无改动无命令的 turn 返回 `None`，
//! 宁可没有也不要每次都塞一条建议。文案是「用户可能想发送的话」，不是
//! 对结果的复述。

use dtcloud_code_core::agent::{TurnStatus, TurnSummary};

/// 建议文本长度上限（字符）：输入框是单逻辑行，太长会在 Wrap 下折行
/// 挤占输入区；超限按字符边界截断加省略号。
const MAX_SUGGESTION_CHARS: usize = 80;

/// 「改动较多」的文件数阈值：超过它优先推荐先通览再动手。
const MANY_FILES_CHANGED: usize = 8;

/// 一次 turn 落定后的可用信号。字段都是本轮的快照，由调用方从
/// `TuiRuntime`（`turn_status` / `turn_summary` / `agent.last_prompt`）组装。
pub(crate) struct TurnOutcome<'a> {
    pub status: TurnStatus,
    /// core 的结构化摘要（流式宿主才有；异常终止时为 None）。
    pub summary: Option<&'a TurnSummary>,
    /// 上一条用户输入（`agent.last_prompt`），turn 被取消时引用它生成
    /// 「继续刚才的任务」文案。
    pub last_prompt: Option<&'a str>,
}

/// 从本轮结果推导下一条建议。规则按序首中即返；`None` = 无建议。
#[must_use]
pub(crate) fn next_suggestion(outcome: &TurnOutcome<'_>) -> Option<String> {
    // 取消：最明确的「接着来」场景；带上原任务的前 40 字更好定位。
    if outcome.status == TurnStatus::Cancelled {
        let task = outcome
            .last_prompt
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(|p| {
                let mut head: String = p.chars().take(40).collect();
                if p.chars().count() > 40 {
                    head.push('…');
                }
                format!("：{head}")
            })
            .unwrap_or_default();
        return Some(truncate_chars(&format!("继续刚才未完成的任务{task}")));
    }
    // 失败：修复错误是唯一合理的下一步。
    if outcome.status == TurnStatus::Failed {
        return Some("分析上面的错误并修复问题".to_string());
    }
    // 其余终态（Completed）从结构化摘要推导；无摘要（异常终止）不猜。
    let summary = outcome.summary?;
    let commands = &summary.commands;
    // 最后一条 shell 命令失败：修它比做别的都急。
    if commands.last().is_some_and(|last| !last.success) {
        return Some("分析上面失败命令的输出并修复问题".to_string());
    }
    let files = summary.files_changed.len();
    if files == 0 {
        // 没改任何文件（纯问答 / 纯查询）：没有值得推荐的动作。
        return None;
    }
    let verified = commands.iter().any(|c| c.success && c.is_test);
    if files >= MANY_FILES_CHANGED {
        let verified_note = if verified {
            ""
        } else {
            "，随后跑测试验证"
        };
        return Some(truncate_chars(&format!(
            "改动较多，先用 /diff 通览全部修改{verified_note}"
        )));
    }
    if !verified {
        return Some("运行测试，验证以上修改".to_string());
    }
    // 已验证的小改动：没有值得推荐的动作——无动作不噪声。
    None
}

/// 按字符边界截断到 [`MAX_SUGGESTION_CHARS`]，超限加 `…`。
pub(crate) fn truncate_chars(text: &str) -> String {
    if text.chars().count() <= MAX_SUGGESTION_CHARS {
        return text.to_string();
    }
    let mut head: String = text.chars().take(MAX_SUGGESTION_CHARS).collect();
    head.push('…');
    head
}

/// 解析模型生成的建议文本（`[chat].model_suggestions` 的宽松解析，与
/// goal_judge 的「容忍围栏 / 前后散文」同款哲学）：
/// - 逐行找第一条非空、非代码围栏的候选；
/// - 去掉行内代码围栏、首尾成对引号与「建议：」类前缀；
/// - 截到 [`MAX_SUGGESTION_CHARS`]；空文本返回 `None`。
#[must_use]
pub(crate) fn parse_model_suggestion(text: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("```") {
            continue;
        }
        // 去行内代码围栏。
        let mut candidate = line.trim_matches('`').trim();
        // 去常见引导前缀（模型偶发写成「建议：xxx」）。
        for prefix in ["建议：", "建议:", "Suggestion:", "Suggestion: "] {
            if let Some(rest) = candidate.strip_prefix(prefix) {
                candidate = rest.trim();
            }
        }
        // 去首尾成对引号（"…"、「…」）。
        let candidate = candidate
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| {
                candidate
                    .strip_prefix('「')
                    .and_then(|s| s.strip_suffix('」'))
            })
            .unwrap_or(candidate);
        if candidate.is_empty() {
            continue;
        }
        return Some(truncate_chars(candidate));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_core::agent::TurnCommand;

    fn summary(files: usize, commands: Vec<TurnCommand>) -> TurnSummary {
        TurnSummary {
            duration_ms: 1_000,
            rounds: 1,
            tool_calls: commands.len().min(1) as u32,
            prompt_tokens: 100,
            completion_tokens: 10,
            cached_tokens: 0,
            files_changed: (0..files).map(|i| format!("src/file{i}.rs")).collect(),
            commands,
        }
    }

    fn cmd(command: &str, success: bool, is_test: bool) -> TurnCommand {
        TurnCommand {
            command: command.to_string(),
            success,
            is_test,
        }
    }

    #[test]
    fn cancelled_references_the_interrupted_task() {
        let outcome = TurnOutcome {
            status: TurnStatus::Cancelled,
            summary: None,
            last_prompt: Some("把 config 模块拆成独立 crate"),
        };
        let suggestion = next_suggestion(&outcome).expect("cancelled must suggest");
        assert!(
            suggestion.contains("继续刚才未完成的任务") && suggestion.contains("把 config 模块"),
            "{suggestion}"
        );
    }

    #[test]
    fn cancelled_without_a_prompt_falls_back_to_the_generic_line() {
        let outcome = TurnOutcome {
            status: TurnStatus::Cancelled,
            summary: None,
            last_prompt: Some("  "),
        };
        assert_eq!(
            next_suggestion(&outcome).as_deref(),
            Some("继续刚才未完成的任务")
        );
    }

    #[test]
    fn failed_turn_suggests_fixing_the_error() {
        let outcome = TurnOutcome {
            status: TurnStatus::Failed,
            summary: Some(&summary(2, vec![cmd("cargo test", false, true)])),
            last_prompt: None,
        };
        assert_eq!(
            next_suggestion(&outcome).as_deref(),
            Some("分析上面的错误并修复问题")
        );
    }

    #[test]
    fn a_failed_shell_command_wins_over_the_verify_suggestion() {
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: Some(&summary(
                3,
                vec![cmd("npm test", true, true), cmd("make", false, false)],
            )),
            last_prompt: None,
        };
        assert_eq!(
            next_suggestion(&outcome).as_deref(),
            Some("分析上面失败命令的输出并修复问题")
        );
    }

    #[test]
    fn unverified_edits_suggest_running_the_tests() {
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: Some(&summary(3, vec![cmd("git status", true, false)])),
            last_prompt: None,
        };
        assert_eq!(
            next_suggestion(&outcome).as_deref(),
            Some("运行测试，验证以上修改")
        );
    }

    #[test]
    fn many_changed_files_suggest_a_diff_review_first() {
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: Some(&summary(MANY_FILES_CHANGED, Vec::new())),
            last_prompt: None,
        };
        let suggestion = next_suggestion(&outcome).expect("many files must suggest");
        assert!(suggestion.contains("/diff"), "{suggestion}");
    }

    #[test]
    fn verified_changes_in_a_small_turn_are_silent() {
        // 改动已验证：没有值得推荐的动作——无动作不噪声。
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: Some(&summary(2, vec![cmd("cargo test", true, true)])),
            last_prompt: None,
        };
        assert_eq!(next_suggestion(&outcome), None);
    }

    #[test]
    fn a_plain_qa_turn_is_silent() {
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: Some(&summary(0, Vec::new())),
            last_prompt: None,
        };
        assert_eq!(next_suggestion(&outcome), None);
    }

    #[test]
    fn completed_without_a_summary_is_silent() {
        // 异常终止（Err 路径）没有结构化摘要：不猜，直接安静。
        let outcome = TurnOutcome {
            status: TurnStatus::Completed,
            summary: None,
            last_prompt: None,
        };
        assert_eq!(next_suggestion(&outcome), None);
    }

    #[test]
    fn long_text_is_truncated_on_char_boundaries_with_an_ellipsis() {
        // 截断是给未来接入模型生成（任意长度建议）的护栏；当前规则集里
        // 取消路径的 prompt 已限 40 字，整句不会超限——直接测截断函数。
        let long = "测".repeat(MAX_SUGGESTION_CHARS + 10);
        let truncated = truncate_chars(&long);
        assert_eq!(truncated.chars().count(), MAX_SUGGESTION_CHARS + 1);
        assert!(truncated.ends_with('…'));
        // 长度恰在上限内：原样返回，不加省略号。
        let exact = "测".repeat(MAX_SUGGESTION_CHARS);
        assert_eq!(truncate_chars(&exact), exact);
        // 取消路径的整句（含 40 字 prompt）仍在输入框单行预算内。
        let outcome = TurnOutcome {
            status: TurnStatus::Cancelled,
            summary: None,
            last_prompt: Some(&long),
        };
        let suggestion = next_suggestion(&outcome).expect("must suggest");
        assert!(
            suggestion.chars().count() <= MAX_SUGGESTION_CHARS,
            "{suggestion}"
        );
    }
}

#[cfg(test)]
mod parse_model_suggestion_tests {
    use super::*;

    #[test]
    fn takes_the_first_meaningful_line() {
        assert_eq!(
            parse_model_suggestion("运行测试，验证以上修改").as_deref(),
            Some("运行测试，验证以上修改")
        );
        assert_eq!(
            parse_model_suggestion("\n\n运行测试\n忽略这行不算——是第二行"),
            Some("运行测试".to_string())
        );
    }

    #[test]
    fn strips_fences_quotes_and_lead_in_prefixes() {
        assert_eq!(
            parse_model_suggestion("```\n「先跑一遍测试」\n```").as_deref(),
            Some("先跑一遍测试")
        );
        assert_eq!(
            parse_model_suggestion("建议：更新 README 的安装段").as_deref(),
            Some("更新 README 的安装段")
        );
        assert_eq!(
            parse_model_suggestion("Suggestion: run the tests").as_deref(),
            Some("run the tests")
        );
        assert_eq!(
            parse_model_suggestion("\"补充错误处理\"").as_deref(),
            Some("补充错误处理")
        );
    }

    #[test]
    fn caps_length_and_returns_none_for_empty_text() {
        let long = "测".repeat(100);
        let parsed = parse_model_suggestion(&long).expect("non-empty input");
        assert_eq!(parsed.chars().count(), MAX_SUGGESTION_CHARS + 1);
        assert!(parsed.ends_with('…'));
        assert_eq!(parse_model_suggestion("```\n```"), None);
        assert_eq!(parse_model_suggestion(""), None);
    }
}
