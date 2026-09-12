//! `run_tui`：TUI 事件循环主入口与 agent 集成。
//!
//! 本函数只做编排：终端初始化（raw mode + 备用屏 + 鼠标捕获）→
//! 构建运行上下文（`TuiRuntime`，见 `runtime.rs`）→ auto-distill 触发 →
//! 主事件循环。按键/事件处理在 `runtime.rs`，slash 命令在 `commands.rs`。

use super::runtime::TuiRuntime;
use super::TuiConfig;
use crate::tui::app_config::{build_tui_config, TerminalGuard};
use crossterm::terminal::{enable_raw_mode, EnterAlternateScreen};
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::{Arc, Mutex};

pub async fn run_tui(cfg: TuiConfig) -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    crossterm::execute!(stdout, EnterAlternateScreen)?;
    crossterm::execute!(stdout, crossterm::event::EnableMouseCapture)?;
    let _guard = TerminalGuard; // 守卫在作用域结束（含 ? 提前返回）时还原终端
    let backend = CrosstermBackend::new(stdout);
    let terminal = Terminal::new(backend)?;
    // Wrap terminal in Arc<Mutex> so the thinking-indicator redraw task can
    // share it. The main loop locks it poison-tolerantly via into_inner().
    let shared_terminal = Arc::new(Mutex::new(terminal));

    let setup = build_tui_config(cfg, shared_terminal);
    let mut runtime = TuiRuntime::new(setup);
    runtime.trigger_auto_distill().await;
    runtime.run().await?;

    // LSP 池收口：退出前优雅关全部 server 子进程（防泄漏——池持有 stdin 管道，
    // 不显式关会在进程硬退后留下孤儿 rust-analyzer/typescript-server）。
    dtcloud_code_tool_builtin::shutdown_lsp_pool().await;

    // 终端还原由 _guard 的 Drop 保证。
    Ok(())
}
