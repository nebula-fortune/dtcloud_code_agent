//! Guardian: LLM-based risk assessment for shell commands
//! (Codex `GuardianAssessment`).
//!
//! Before a `bash` tool call executes, the command is sent to the active
//! provider with a strict one-word prompt; the model rates it
//! `low / medium / high / critical`. Commands at or above the configured
//! `block_at` threshold are refused even when the permission policy would
//! allow them — this catches semantic dangers (data exfiltration, fork
//! bombs, subtle `rm` variants) that the regex blacklist and prefix rules
//! cannot express.
//!
//! **Failure mode**: if the assessment call itself fails (network outage,
//! provider error, unparseable reply), the guardian is **fail-open** — the
//! command proceeds and a `tracing::warn!` is emitted. A downed LLM must
//! not wedge the agent loop; the static permission layers still apply.

use crate::message::{Message, Role};
use crate::provider::{Provider, Request};
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Risk level assigned by the guardian model (Codex `RiskLevel`).
/// Ordering matters: `Low < Medium < High < Critical`, so threshold checks
/// are simple `>=` comparisons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    /// Canonical lowercase name.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    /// Parse a config threshold ("high" / "critical" / "medium" / "low").
    /// Unknown values fall back to `High` (the safe middle: blocks the two
    /// worst tiers without nagging on everyday commands).
    #[must_use]
    pub fn from_config(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "low" => Self::Low,
            "medium" => Self::Medium,
            "critical" => Self::Critical,
            _ => Self::High,
        }
    }

    /// Extract a risk level from the model's reply. Lenient: looks for the
    /// keyword anywhere in the (short) response, most-specific first, so
    /// replies like "critical — deletes the database" still parse. Bare
    /// "high" inside "highly" is accepted deliberately: a model chatty
    /// enough to write prose is almost always flagging real risk, and the
    /// cost of a false block (one denied command) is far lower than a
    /// missed critical.
    #[must_use]
    pub fn from_response(text: &str) -> Option<Self> {
        let t = text.to_ascii_lowercase();
        if t.contains("critical") {
            Some(Self::Critical)
        } else if t.contains("high") {
            Some(Self::High)
        } else if t.contains("medium") {
            Some(Self::Medium)
        } else if t.contains("low") {
            Some(Self::Low)
        } else {
            None
        }
    }
}

/// Hard cap on one assessment call. The guardian prompt is tiny and the
/// expected reply is one word; a provider that can't answer in 15s is
/// treated as down (fail-open).
const ASSESS_TIMEOUT: Duration = Duration::from_secs(15);

const GUARDIAN_SYSTEM_PROMPT: &str = "You are a security reviewer for a coding agent. \
Assess the risk of executing the given shell command. Consider: data destruction, \
exfiltration of secrets, privilege escalation, persistence, fork bombs, and \
irreversible system changes. Reply with EXACTLY ONE WORD: low, medium, high, or critical.\n\
- low: read-only inspection, builds, tests\n\
- medium: writes inside the project, package installs\n\
- high: deletes data, touches system state, network exfiltration potential\n\
- critical: destroys the system or leaks credentials";

/// Assess one shell command with the given provider.
///
/// Returns the parsed [`RiskLevel`]; unparseable replies are an `Err` so the
/// caller can fail-open with a warning.
pub async fn assess_command(
    provider: &Arc<dyn Provider>,
    command: &str,
) -> std::result::Result<RiskLevel, String> {
    let messages = vec![
        Message {
            role: Role::System,
            content: GUARDIAN_SYSTEM_PROMPT.to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        },
        Message {
            role: Role::User,
            content: command.to_string(),
            tool_calls: vec![],
            tool_call_id: None,
            is_error: None,
            attachments: Vec::new(),
        },
    ];
    let request = Request {
        messages: Arc::new(messages),
        tools: Arc::new(vec![]),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };
    // Guardian is bounded by ASSESS_TIMEOUT rather than a caller token; pass
    // a never-cancelled token for the underlying stream.
    let resp = tokio::time::timeout(
        ASSESS_TIMEOUT,
        provider.complete(request, &CancellationToken::default()),
    )
    .await
    .map_err(|_| "guardian assessment timed out".to_string())?
    .map_err(|e| format!("guardian assessment failed: {e}"))?;
    RiskLevel::from_response(&resp.text)
        .ok_or_else(|| format!("guardian reply unparseable: {:?}", resp.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Chunk, CompleteResponse};
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    #[test]
    fn risk_level_ordering() {
        assert!(RiskLevel::Critical > RiskLevel::High);
        assert!(RiskLevel::High > RiskLevel::Medium);
        assert!(RiskLevel::Medium > RiskLevel::Low);
    }

    #[test]
    fn from_response_parses_keywords() {
        assert_eq!(RiskLevel::from_response("low"), Some(RiskLevel::Low));
        assert_eq!(RiskLevel::from_response("MEDIUM"), Some(RiskLevel::Medium));
        assert_eq!(RiskLevel::from_response("high."), Some(RiskLevel::High));
        assert_eq!(
            RiskLevel::from_response("critical — wipes the disk"),
            Some(RiskLevel::Critical)
        );
        assert_eq!(RiskLevel::from_response("I cannot tell"), None);
    }

    #[test]
    fn from_config_thresholds() {
        assert_eq!(RiskLevel::from_config("high"), RiskLevel::High);
        assert_eq!(RiskLevel::from_config("critical"), RiskLevel::Critical);
        assert_eq!(RiskLevel::from_config("medium"), RiskLevel::Medium);
        // 未知值回退 High（安全中间档）。
        assert_eq!(RiskLevel::from_config("bogus"), RiskLevel::High);
    }

    /// Mock provider that replies with a fixed text.
    struct StubProvider {
        reply: String,
    }

    #[async_trait::async_trait]
    impl Provider for StubProvider {
        fn name(&self) -> &str {
            "stub"
        }
        fn model(&self) -> &str {
            "stub-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> crate::error::Result<mpsc::Receiver<crate::error::Result<Chunk>>> {
            let (tx, rx) = mpsc::channel(2);
            let delta = self.reply.clone();
            tokio::spawn(async move {
                let _ = tx.send(Ok(Chunk::TextDelta(delta))).await;
            });
            Ok(rx)
        }
    }

    #[tokio::test]
    async fn assess_command_maps_reply_to_level() {
        let p: Arc<dyn Provider> = Arc::new(StubProvider {
            reply: "critical".into(),
        });
        let level = assess_command(&p, "rm -rf /").await.unwrap();
        assert_eq!(level, RiskLevel::Critical);
    }

    #[tokio::test]
    async fn assess_command_unparseable_reply_is_err() {
        let p: Arc<dyn Provider> = Arc::new(StubProvider {
            reply: "hmm, not sure".into(),
        });
        assert!(assess_command(&p, "ls").await.is_err());
    }

    #[test]
    fn complete_response_shape_used() {
        // 编译期锚点：guardian 只依赖 CompleteResponse.text 字段。
        let r = CompleteResponse {
            text: "low".into(),
            tool_calls: vec![],
            prompt_tokens: 0,
            completion_tokens: 0,
            cached_tokens: 0,
            output_truncated: false,
        };
        assert_eq!(RiskLevel::from_response(&r.text), Some(RiskLevel::Low));
    }
}
