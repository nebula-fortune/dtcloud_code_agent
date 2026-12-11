//! ACP 权限往返：把 Agent 的 `Approver` 调用变成 `session/request_permission`
//! （batch14 RFC S3 / D5 / D5b）。
//!
//! 方向与 MCP 相反：这里是 **agent → client 的请求**。宿主回包后由主循环按
//! id 配对，再把结果交回 [`Approver`]。
//!
//! 三条硬约束（对照 dsh-acp 的 `approval/request` 实现）：
//! 1. **只发一次性选项**：`allow-once` / `reject-once`，绝不向未知客户端
//!    暴露「永久允许」；`Approval::AllowSession` / `AllowAlways` 在这一层
//!    不可达，模型也不会因此获得跨调用授权。
//! 2. **fail-closed**：宿主不响应、连接断开、回包形状不认识，一律 `Deny`。
//! 3. **先冲 update 再弹框**：调用方（主循环）负责在发请求前 flush 已排队的
//!    `session/update`，否则宿主会先看到权限弹窗、后看到触发它的工具卡片。

use async_trait::async_trait;
use dtcloud_code_permission::{Approval, Approver};
use serde_json::Value;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// 权限请求的选项 id（与 ACP 的 option kind 一一对应）。
pub(super) const OPTION_ALLOW_ONCE: &str = "allow-once";
pub(super) const OPTION_REJECT_ONCE: &str = "reject-once";

/// 宿主不响应时的等待上限；超时按 `Deny` 处理（fail-closed）。
pub(super) const PERMISSION_TIMEOUT: Duration = Duration::from_secs(300);

/// 一次待宿主裁决的权限请求。
pub(super) struct PermissionAsk {
    pub tool: String,
    pub subject: String,
    pub read_only: bool,
    pub reply: oneshot::Sender<Approval>,
}

/// Approver 与主循环之间的通道：Approver 只发问，主循环负责写协议与配对回包。
#[derive(Clone)]
pub(super) struct PermissionBroker {
    tx: mpsc::UnboundedSender<PermissionAsk>,
}

impl PermissionBroker {
    pub(super) fn channel() -> (Self, mpsc::UnboundedReceiver<PermissionAsk>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self { tx }, rx)
    }

    #[cfg(test)]
    fn closed() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        drop(rx);
        Self { tx }
    }
}

/// 把工具调用权限交给 ACP 宿主裁决。
pub(super) struct AcpApprover {
    broker: PermissionBroker,
    timeout: Duration,
}

impl AcpApprover {
    pub(super) fn new(broker: PermissionBroker) -> Self {
        Self {
            broker,
            timeout: PERMISSION_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_timeout(broker: PermissionBroker, timeout: Duration) -> Self {
        Self { broker, timeout }
    }
}

#[async_trait]
impl Approver for AcpApprover {
    async fn prompt(&self, tool_name: &str, subject: &str, read_only: bool) -> Approval {
        let (reply, rx) = oneshot::channel();
        let ask = PermissionAsk {
            tool: tool_name.to_string(),
            subject: subject.to_string(),
            read_only,
            reply,
        };
        if self.broker.tx.send(ask).is_err() {
            // 主循环已经退出：没有裁决通道，按拒绝处理。
            return Approval::Deny;
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(approval)) => approval,
            _ => Approval::Deny,
        }
    }
}

/// 宿主的 `session/request_permission` 响应 → 本仓 `Approval`。
///
/// 只认 `{outcome:{outcome:"selected",optionId:"allow-once"}}`；`reject-once`、
/// `{outcome:"cancelled"}`、未知 optionId、形状不对，全部 `Deny`。
pub(super) fn outcome_to_approval(result: &Value) -> Approval {
    let outcome = result.get("outcome").unwrap_or(&Value::Null);
    match outcome.get("outcome").and_then(Value::as_str) {
        Some("selected")
            if outcome.get("optionId").and_then(Value::as_str) == Some(OPTION_ALLOW_ONCE) =>
        {
            Approval::AllowOnce
        }
        _ => Approval::Deny,
    }
}

/// `session/request_permission` 的 params。
///
/// `toolCall` 至少要有 id；这里额外带上 title/kind/status/rawInput，宿主才能
/// 在弹窗里说清"要批准什么"（`subject` 是本仓 Gate 给的人类可读对象）。
pub(super) fn permission_params(
    session_id: &str,
    tool_call_id: &str,
    tool: &str,
    subject: &str,
    read_only: bool,
) -> Value {
    serde_json::json!({
        "sessionId": session_id,
        "toolCall": {
            "toolCallId": tool_call_id,
            "title": tool,
            "kind": if read_only { "read" } else { "edit" },
            "status": "pending",
            "rawInput": { "subject": subject }
        },
        "options": [
            { "optionId": OPTION_ALLOW_ONCE, "name": "Allow once", "kind": "allow_once" },
            { "optionId": OPTION_REJECT_ONCE, "name": "Reject", "kind": "reject_once" }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_allow_once_maps_to_allow_once() {
        let result = serde_json::json!({
            "outcome": { "outcome": "selected", "optionId": OPTION_ALLOW_ONCE }
        });
        assert_eq!(outcome_to_approval(&result), Approval::AllowOnce);
    }

    #[test]
    fn everything_else_fails_closed() {
        for result in [
            serde_json::json!({ "outcome": { "outcome": "selected", "optionId": OPTION_REJECT_ONCE } }),
            serde_json::json!({ "outcome": { "outcome": "cancelled" } }),
            // 未知 optionId（宿主自己编的）不能当成允许
            serde_json::json!({ "outcome": { "outcome": "selected", "optionId": "allow-always" } }),
            // 形状不对
            serde_json::json!({}),
            serde_json::json!(null),
        ] {
            assert_eq!(outcome_to_approval(&result), Approval::Deny, "{result}");
        }
    }

    #[test]
    fn params_offer_only_one_shot_options() {
        let params = permission_params("sess-1", "perm-1", "write_file", "a.txt", false);
        assert_eq!(params["sessionId"], "sess-1");
        assert_eq!(params["toolCall"]["toolCallId"], "perm-1");
        assert_eq!(params["toolCall"]["title"], "write_file");
        assert_eq!(params["toolCall"]["kind"], "edit");
        assert_eq!(params["toolCall"]["rawInput"]["subject"], "a.txt");
        let options = params["options"].as_array().expect("options");
        assert_eq!(options.len(), 2, "只发一次性选项");
        assert_eq!(options[0]["kind"], "allow_once");
        assert_eq!(options[1]["kind"], "reject_once");
        assert!(
            !options.iter().any(|o| o["kind"] == "allow_always"),
            "绝不暴露永久允许"
        );
    }

    #[tokio::test]
    async fn approver_round_trips_the_host_decision() {
        let (broker, mut asks) = PermissionBroker::channel();
        let approver = AcpApprover::with_timeout(broker, Duration::from_secs(5));

        let host = tokio::spawn(async move {
            let ask = asks.recv().await.expect("ask");
            assert_eq!(ask.tool, "write_file");
            assert_eq!(ask.subject, "a.txt");
            assert!(!ask.read_only);
            ask.reply.send(Approval::AllowOnce).expect("reply");
        });

        let decision = approver.prompt("write_file", "a.txt", false).await;
        assert_eq!(decision, Approval::AllowOnce);
        host.await.expect("host task");
    }

    #[tokio::test]
    async fn timeout_denies() {
        let (broker, _asks) = PermissionBroker::channel();
        let approver = AcpApprover::with_timeout(broker, Duration::from_millis(20));
        // 主循环没有回包 → 超时 → Deny
        assert_eq!(
            approver.prompt("Bash", "rm -rf /", false).await,
            Approval::Deny
        );
    }

    #[tokio::test]
    async fn closed_broker_denies_without_hanging() {
        let approver = AcpApprover::new(PermissionBroker::closed());
        assert_eq!(approver.prompt("Bash", "ls", true).await, Approval::Deny);
    }
}
