//! run_tui 辅助函数：活跃工具跟踪、本地 IP 探测、工具输出捕获。

use crate::tui::state::App;
use std::collections::VecDeque;

pub(crate) fn update_active_tool(
    app: &mut App,
    pending_tools: &mut VecDeque<(String, String)>,
    event: &dtcloud_code_core::agent::StreamEvent,
) {
    match event {
        dtcloud_code_core::agent::StreamEvent::ToolCall { name, id, .. } => {
            pending_tools.push_back((id.clone(), name.clone()));
            if pending_tools.len() == 1 {
                app.active_tool = Some((name.clone(), std::time::Instant::now()));
            }
        }
        dtcloud_code_core::agent::StreamEvent::ToolResult { id, .. } => {
            pending_tools.retain(|(pending_id, _)| pending_id != id);
            app.active_tool = pending_tools
                .front()
                .map(|(_, name)| (name.clone(), std::time::Instant::now()));
        }
        dtcloud_code_core::agent::StreamEvent::TurnSummary(summary) => {
            app.turn_summary = Some(summary.clone());
        }
        dtcloud_code_core::agent::StreamEvent::Done
        | dtcloud_code_core::agent::StreamEvent::Error(_) => {
            pending_tools.clear();
            app.active_tool = None;
        }
        _ => {}
    }
}

/// Capture tool outputs from the agent's session messages and pipe them to
/// the TUI's bottom panel (terminal_lines for bash output, panel_messages for
/// tool results/errors).
/// Detect the local network IP address (not loopback) for /app.
pub(crate) fn detect_local_ip() -> String {
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() && ip.is_ipv4() {
                    return ip.to_string();
                }
            }
        }
    }
    "localhost".to_string()
}

pub(crate) fn capture_tool_outputs(agent: &dtcloud_code_core::agent::Agent, app: &mut App) {
    use dtcloud_code_core::message::Role;
    let msgs = agent.session().messages();
    let tool_msgs: Vec<_> = msgs.iter().filter(|m| m.role == Role::Tool).collect();
    // Capture at most the last 20 tool messages
    for msg in tool_msgs.iter().rev().take(20).rev() {
        let out = if msg.content.len() > 500 {
            format!("{}...", &msg.content[..500])
        } else {
            msg.content.clone()
        };
        let call_id = msg.tool_call_id.as_deref().unwrap_or("?");
        // Pipe to terminal: show bash outputs
        let tool_name = find_tool_name(msgs, call_id);
        if tool_name == "Bash" {
            let mut new_lines: Vec<String> = app.terminal_lines.clone();
            for line in out.lines().take(20) {
                new_lines.push(format!("$ {}", line));
            }
            // Keep last 500 lines max
            if new_lines.len() > 500 {
                new_lines = new_lines[new_lines.len() - 500..].to_vec();
            }
            app.terminal_lines = new_lines;
        }
        // Show all tool results in output panel
        let mut msgs = app.panel_messages.clone();
        let status = if msg.is_error.unwrap_or(false) {
            crate::tui::state::StatusState::Error
        } else {
            crate::tui::state::StatusState::Ready
        };
        msgs.push((format!("[{tool_name}] {out}"), status));
        if msgs.len() > 200 {
            msgs = msgs[msgs.len() - 200..].to_vec();
        }
        app.panel_messages = msgs;
    }
}

/// Find the tool name for a given call_id from messages.
pub(super) fn find_tool_name(
    msgs: &[dtcloud_code_core::message::Message],
    call_id: &str,
) -> String {
    for msg in msgs {
        for tc in &msg.tool_calls {
            if tc.id == call_id {
                return tc.name.clone();
            }
        }
    }
    "?".to_string()
}
