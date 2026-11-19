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
    use std::collections::HashMap;
    let msgs = agent.session().messages();
    let tool_msgs: Vec<_> = msgs.iter().filter(|m| m.role == Role::Tool).collect();
    if tool_msgs.is_empty() {
        return;
    }
    // call_id → 工具名一次建表：避免对每条工具消息各扫一遍完整历史。
    let mut tool_names: HashMap<&str, &str> = HashMap::new();
    for msg in msgs {
        for tc in &msg.tool_calls {
            tool_names.entry(tc.id.as_str()).or_insert(tc.name.as_str());
        }
    }
    // Capture at most the last 20 tool messages
    for msg in tool_msgs.iter().rev().take(20).rev() {
        let out = truncate_output(&msg.content);
        let call_id = msg.tool_call_id.as_deref().unwrap_or("?");
        let tool_name = tool_names.get(call_id).copied().unwrap_or("?");
        append_tool_output(app, tool_name, &out, msg.is_error.unwrap_or(false));
    }
}

/// 追加单条工具输出到底部面板；terminal 只收 Bash，其余进 output 面板。
pub(super) fn append_tool_output(app: &mut App, tool_name: &str, out: &str, is_error: bool) {
    use crate::tui::state::StatusState;
    // Pipe to terminal: show bash outputs
    if tool_name == "Bash" {
        app.terminal_lines
            .extend(out.lines().take(20).map(|line| format!("$ {line}")));
        // Keep last 500 lines max
        trim_front(&mut app.terminal_lines, 500);
    }
    // Show all tool results in output panel
    let status = if is_error {
        StatusState::Error
    } else {
        StatusState::Ready
    };
    app.panel_messages
        .push((format!("[{tool_name}] {out}"), status));
    trim_front(&mut app.panel_messages, 200);
}

/// 工具输出截断到 500 字节以内。先回退到字符边界：CJK 输出按字节直接切会 panic。
pub(super) fn truncate_output(content: &str) -> std::borrow::Cow<'_, str> {
    const LIMIT: usize = 500;
    if content.len() <= LIMIT {
        return std::borrow::Cow::Borrowed(content);
    }
    let cut = (0..=LIMIT)
        .rev()
        .find(|&i| content.is_char_boundary(i))
        .unwrap_or(0);
    std::borrow::Cow::Owned(format!("{}...", &content[..cut]))
}

/// 原地保留尾部 `keep` 条，替代整表克隆后切片重建。
fn trim_front<T>(items: &mut Vec<T>, keep: usize) {
    let excess = items.len().saturating_sub(keep);
    if excess > 0 {
        items.drain(..excess);
    }
}
