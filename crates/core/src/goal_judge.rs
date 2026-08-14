//! Goal/Stop judge — independent model verification of goal completion.
//!
//! Mirrors MiMo-Code's Goal / Stop Condition: after the executor reports a
//! step done, an **independent judge pass** evaluates the goal + progress log
//! and decides whether the stated objective is genuinely satisfied, guarding
//! against "optimistic early stop" where the agent declares success without
//! having finished.
//!
//! Contract:
//! - [`judge_goal_satisfied`] calls the provider once with no tools, asking
//!   for a strict JSON verdict `{"satisfied": bool, "reason": "..."}`.
//! - Parsing is lenient (tolerates code fences / leading prose): any block
//!   that decodes to an object with a boolean `satisfied` field is accepted.
//! - Any failure (provider error, non-JSON, missing field) returns `Err`.
//!   The caller ([`crate::coordinator::Coordinator`]) treats `Err` as
//!   "no verdict" and falls back to trusting the agent — judge failure must
//!   never *block* a goal from progressing, only an explicit `satisfied=true`
//!   can mark it done.
//!
//! Design note: the judge is a separate `Provider` handle, not a method on
//! `Agent`, so callers can point it at a cheaper/faster model than the
//! executor. `None` judge = disabled (legacy behaviour: agent self-declares).

use crate::error::{CoreError, Result};
use crate::goal::{Checkpoint, Goal};
use crate::message::Message;
use crate::provider::{Provider, Request};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// The judge's verdict on whether a goal is complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalJudgement {
    /// `true` = objective satisfied; the coordinator may mark the goal done.
    /// `false` = more work needed (see `reason`).
    pub satisfied: bool,
    /// Free-text justification. Surfaced to the user / next planner turn.
    pub reason: String,
}

/// System prompt instructing the judge to emit strict JSON. Kept tight to
/// minimise tokens — the judge is called every turn, so cost is recurring.
const JUDGE_SYSTEM: &str = "\
You are a strict goal-completion judge. You are given an objective and a \
progress log produced by an autonomous coding agent. Decide whether the \
objective is GENUINELY and FULLY met by the work described — not merely \
'attempted' or 'in progress'. Be skeptical: half-finished work, untested \
code, or unchecked assumptions count as NOT satisfied.\n\n\
Respond with ONLY a single JSON object on the last line, no prose before it:\n\
{\"satisfied\": <true|false>, \"reason\": \"<one short sentence>\"}";

/// Ask the judge model whether `goal` is satisfied given `checkpoints`.
///
/// Returns `Err` on any provider or parse failure (caller falls back to
/// trusting the agent). Returns `Ok(GoalJudgement{ satisfied: false, .. })`
/// only when the model explicitly and successfully said "not satisfied".
pub async fn judge_goal_satisfied(
    provider: &Arc<dyn Provider>,
    goal: &Goal,
    checkpoints: &[Checkpoint],
) -> Result<GoalJudgement> {
    let user_prompt = build_user_prompt(goal, checkpoints);
    let request = Request {
        messages: Arc::new(vec![
            Message::system(JUDGE_SYSTEM),
            Message::user(user_prompt),
        ]),
        tools: Arc::new(Vec::new()),
        model: None,
        reasoning_effort: None,
    };
    // The judge has no caller-provided cancel source; pass a never-cancelled
    // token (the coordinator treats judge failure as "no verdict" anyway).
    let resp = provider
        .complete(request, &CancellationToken::default())
        .await?;
    parse_verdict(&resp.text)
}

/// Build the user-turn prompt carrying the objective + progress log.
fn build_user_prompt(goal: &Goal, checkpoints: &[Checkpoint]) -> String {
    let mut out = format!("## Objective\n{}\n\n## Progress log", goal.description);
    if checkpoints.is_empty() {
        out.push_str("\n(no checkpoints yet — judge based on the objective alone)");
    } else {
        for ck in checkpoints {
            out.push_str(&format!("\n{}. {}", ck.seq, ck.summary));
        }
    }
    out.push_str(
        "\n\nIs the objective fully met by the work above? \
         Reply with the JSON verdict only.",
    );
    out
}

/// Lenient parser: finds the last `{...}` block in the text and decodes it.
/// Tolerates ```json fences and trailing prose, but requires an explicit
/// boolean `satisfied` field — anything ambiguous is treated as a hard parse
/// failure (returns `Err`), never a silent `satisfied=true`.
fn parse_verdict(text: &str) -> Result<GoalJudgement> {
    let blob = extract_last_json_object(text)
        .ok_or_else(|| CoreError::ToolError(format!("judge returned no JSON object: {text}")))?;
    let value: serde_json::Value = serde_json::from_str(blob)
        .map_err(|e| CoreError::ToolError(format!("judge JSON parse failed: {e}; raw={blob}")))?;
    let obj = value
        .as_object()
        .ok_or_else(|| CoreError::ToolError("judge JSON is not an object".into()))?;
    let satisfied = obj
        .get("satisfied")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| CoreError::ToolError("judge JSON missing boolean 'satisfied'".into()))?;
    let reason = obj
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Ok(GoalJudgement { satisfied, reason })
}

/// Return the substring of the last balanced `{...}` top-level object in
/// `text`, accounting for string escapes (so a `}` inside a JSON string does
/// not prematurely close the scan). `None` if no balanced object found.
fn extract_last_json_object(text: &str) -> Option<&str> {
    // Track string state so braces inside JSON string literals don't affect
    // depth. Record the `{` position when we open a *top-level* object
    // (depth 0→1); when its matching `}` closes (depth 1→0) we save the pair.
    // Scanning continues so a trailing second object overwrites the candidate.
    // NB: cannot use `rfind('{')` naively — a `{` inside a string literal
    // would be mistaken for the object start.
    let bytes = text.as_bytes();
    let mut depth: i32 = 0;
    let mut in_string = false;
    let mut escape = false;
    let mut top_open: Option<usize> = None;
    let mut last_pair: Option<(usize, usize)> = None;

    for (i, &b) in bytes.iter().enumerate() {
        if in_string {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => {
                if depth == 0 {
                    top_open = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                if depth == 0 {
                    // Unbalanced `}` with no opener; give up.
                    return None;
                }
                depth -= 1;
                if depth == 0 {
                    if let Some(start) = top_open.take() {
                        last_pair = Some((start, i));
                    }
                }
            }
            _ => {}
        }
    }

    last_pair.map(|(start, end)| &text[start..=end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_clean_json_satisfied() {
        let j = parse_verdict(r#"{"satisfied": true, "reason": "all tests pass"}"#).unwrap();
        assert_eq!(
            j,
            GoalJudgement {
                satisfied: true,
                reason: "all tests pass".into()
            }
        );
    }

    #[test]
    fn parse_clean_json_not_satisfied() {
        let j = parse_verdict(r#"{"satisfied": false, "reason": "tests not run"}"#).unwrap();
        assert!(!j.satisfied);
        assert_eq!(j.reason, "tests not run");
    }

    #[test]
    fn parse_tolerates_code_fence() {
        let raw = "Here is my verdict:\n```json\n{\"satisfied\": true, \"reason\": \"ok\"}\n```\n";
        let j = parse_verdict(raw).unwrap();
        assert!(j.satisfied);
    }

    #[test]
    fn parse_tolerates_leading_prose() {
        let raw = "I think the goal is done.\n{\"satisfied\": true, \"reason\": \"x\"}";
        assert!(parse_verdict(raw).unwrap().satisfied);
    }

    #[test]
    fn parse_missing_reason_defaults_empty() {
        let j = parse_verdict(r#"{"satisfied": true}"#).unwrap();
        assert!(j.satisfied);
        assert_eq!(j.reason, "");
    }

    #[test]
    fn parse_string_satisfied_rejected() {
        // "satisfied": "true" (string, not bool) → hard error, never silently
        // treated as satisfied. Guards against a model that hedges.
        let err = parse_verdict(r#"{"satisfied": "true"}"#).unwrap_err();
        assert!(matches!(err, CoreError::ToolError(_)));
    }

    #[test]
    fn parse_missing_satisfied_rejected() {
        let err = parse_verdict(r#"{"reason": "maybe"}"#).unwrap_err();
        assert!(matches!(err, CoreError::ToolError(_)));
    }

    #[test]
    fn parse_no_json_rejected() {
        assert!(parse_verdict("the goal looks done to me").is_err());
    }

    #[test]
    fn parse_brace_inside_string_does_not_confuse_depth() {
        // A `}` inside the reason string must not close the object early.
        let raw = r#"{"satisfied": true, "reason": "see function foo() { bar }"}"#;
        let j = parse_verdict(raw).unwrap();
        assert!(j.satisfied);
        assert_eq!(j.reason, "see function foo() { bar }");
    }

    #[test]
    fn parse_last_object_wins_when_multiple() {
        let raw = "{\"satisfied\": false, \"reason\": \"draft\"}\n{\"satisfied\": true, \"reason\": \"final\"}";
        let j = parse_verdict(raw).unwrap();
        assert!(j.satisfied);
        assert_eq!(j.reason, "final");
    }

    #[test]
    fn build_user_prompt_includes_objective_and_checkpoints() {
        let goal = Goal {
            id: "g1".into(),
            description: "ship feature X".into(),
            status: crate::goal::GoalStatus::Active,
            created_at: "t".into(),
        };
        let cks = vec![Checkpoint {
            seq: 1,
            summary: "wrote code".into(),
            created_at: "t1".into(),
        }];
        let p = build_user_prompt(&goal, &cks);
        assert!(p.contains("ship feature X"));
        assert!(p.contains("1. wrote code"));
        assert!(p.contains("JSON verdict"));
    }

    #[test]
    fn build_user_prompt_empty_checkpoints() {
        let goal = Goal {
            id: "g1".into(),
            description: "obj".into(),
            status: crate::goal::GoalStatus::Active,
            created_at: "t".into(),
        };
        let p = build_user_prompt(&goal, &[]);
        assert!(p.contains("no checkpoints yet"));
    }
}
