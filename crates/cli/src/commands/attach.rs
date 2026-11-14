//! daemon attach 客户端的 CLI 薄封装（Batch 7.2 M4，RFC §3.1「IPC 客户端
//! 放 crates/core——供 Tauri command 复用」）。
//!
//! 实现（HTTP-over-IPC 传输、chunked/SSE 解析、[`AttachClient`]）已下沉
//! `dtcloud_code_core::daemon_client`，Desktop 与 CLI 共用；本模块只保留
//! CLI REPL 侧的终端渲染（attach 模式 turn 流事件的 stderr 输出）。

pub(crate) use dtcloud_code_core::daemon_client::{AttachClient, AttachEvent};

/// attach 模式的 turn 渲染：与本地 agent 的 stderr 输出逐格式对齐
/// （dispatch.rs：▶ 工具调用 / ✓✗ 结果 / 文本 delta 直印）。
pub fn render_attach_event(event: &AttachEvent) {
    use dtcloud_code_core::agent_utils::{format_args_pretty, truncate_result};
    match event {
        AttachEvent::TextDelta(delta) => eprint!("{delta}"),
        AttachEvent::ReasoningDelta(_) => {
            // 与 serve/本地 verbose 路径一致：reasoning 是诊断侧信道，
            // REPL 默认不展示（TUI verbose 才展示）。
        }
        AttachEvent::ToolCall {
            name, arguments, ..
        } => {
            eprintln!("\n\x1b[1;36m▶ {name}\x1b[0m");
            eprintln!("  \x1b[90m{}\x1b[0m", format_args_pretty(arguments));
        }
        AttachEvent::ToolResult {
            result, success, ..
        } => {
            let rendered = truncate_result(result, 500);
            if *success {
                eprintln!("  \x1b[32m✓\x1b[0m {rendered}");
            } else {
                eprintln!("  \x1b[31m✗\x1b[0m {result}");
            }
        }
        AttachEvent::Failover { from, to, reason } => {
            eprintln!("\x1b[33m[model failover] {from} → {to} ({reason})\x1b[0m");
        }
        AttachEvent::Routed { to, tier, .. } => {
            eprintln!("\x1b[90m[model routed] → {to} ({tier})\x1b[0m");
        }
        // phase 是协调器阶段标记（plan/execute），REPL 终端渲染暂不展示。
        AttachEvent::TurnSummary(_)
        | AttachEvent::Phase { .. }
        | AttachEvent::Done
        | AttachEvent::Error(_) => {}
    }
}
