//! TUI approval modal: renders inline during an agent turn to gate `Ask`
//! decisions.
//!
//! ## Why a separate approver (not the main ratatui loop)
//!
//! The main event loop in `crate::app::run_tui` calls
//! `run_agent_turn(&mut agent, …).await` and stays parked on that future until
//! the turn finishes — it does NOT drain its `rx` channel while the agent is
//! running. A permission `Ask` fires from inside that turn (via
//! [`dtcloud_code_core::agent::Agent::execute_tool`]). So the approval prompt
//! has to resolve itself; it cannot hand control back to the main loop.
//!
//! ## Why a pause flag
//!
//! Crossterm exposes one global event source on Unix. The spawned event loop
//! in `crate::event` continuously calls `event::poll` / `event::read`. If
//! this approver polled for a keypress at the same time, the two threads would
//! race and one of them would silently swallow the event. The shared
//! [`AtomicBool`] pause flag makes the event loop yield crossterm for the
//! (sub-second) lifetime of a modal.
//!
//! ## Rendering
//!
//! The modal is drawn directly via crossterm (not via ratatui's `Frame`)
//! because ratatui's `Terminal` is owned by `run_tui` and not cheaply
//! shareable across the `spawn_blocking` boundary. We position the modal at
//! the bottom of the screen; ratatui's next `draw` after the turn resumes
//! overwrites it, so no explicit cleanup is needed.

use async_trait::async_trait;
use dtcloud_code_permission::{Approval, Approver};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Approver that renders a modal in the TUI's alternate screen and reads a
/// single keypress. One instance is shared by every gate the TUI builds
/// (initial gate + any `/mode`-switched gates); they all reuse the same
/// [`Self::pause`] flag so the event loop only has one owner to coordinate
/// with.
pub struct TuiApprover {
    /// Shared with the event loop. `true` while a modal is on screen.
    pub pause: Arc<AtomicBool>,
}

impl TuiApprover {
    #[must_use]
    pub fn new(pause: Arc<AtomicBool>) -> Self {
        Self { pause }
    }
}

#[async_trait]
impl Approver for TuiApprover {
    async fn prompt(&self, tool_name: &str, subject: &str, read_only: bool) -> Approval {
        // Pause the event loop so it stops competing for crossterm events.
        // It checks this flag at the top of every poll cycle, so the wait is
        // bounded by one `Duration::from_millis(100)` iteration.
        self.pause.store(true, Ordering::SeqCst);

        // Move the actual I/O onto a blocking thread: crossterm's `poll` /
        // `read` are synchronous, and the modal text is written via blocking
        // stdout writes.
        let tool_name = tool_name.to_owned();
        let subject = subject.to_owned();
        let res =
            tokio::task::spawn_blocking(move || prompt_blocking(&tool_name, &subject, read_only))
                .await;

        // Hand crossterm back to the event loop regardless of outcome.
        self.pause.store(false, Ordering::SeqCst);

        res.unwrap_or(Approval::Deny)
    }
}

/// Blocking inner: render the modal, read one key. Kept as a free `fn` so the
/// `spawn_blocking` closure stays small and the rendering is auditable in one
/// place.
fn prompt_blocking(tool_name: &str, subject: &str, read_only: bool) -> Approval {
    use crossterm::{
        cursor::{MoveTo, RestorePosition, SavePosition},
        execute,
        style::Print,
        terminal::{Clear, ClearType},
    };
    use std::io::stdout;

    // Position the modal at the bottom of the visible area so it overlays the
    // status bar without disturbing the chat transcript above.
    let (_cols, rows) = crossterm::terminal::size().unwrap_or((80, 24));
    let top = rows.saturating_sub(4);
    let kind = if read_only { "read" } else { "write" };

    // Truncate the subject to keep the modal to a fixed 3-line footprint —
    // long bash commands would otherwise wrap and bleed past the area we
    // clear on each render.
    let subj_display: String = if subject.chars().count() > 80 {
        format!("{}…", subject.chars().take(79).collect::<String>())
    } else {
        subject.to_string()
    };

    let _ = execute!(
        stdout(),
        SavePosition,
        MoveTo(0, top),
        Clear(ClearType::FromCursorDown),
        Print(format!(
            "\x1b[1;33m⚠ 需要授权:\x1b[0m \x1b[1m{tool_name}\x1b[0m ({kind})\n\r  {subj_display}\n\r  \x1b[1m1\x1b[0m=一次  \x1b[1m2\x1b[0m=会话  \x1b[1m3\x1b[0m=始终  \x1b[1m4\x1b[0m/其他=拒绝"
        )),
        RestorePosition,
    );

    // Read a single key. 200ms poll cadence keeps this responsive without
    // busy-waiting; Ctrl+C still aborts the process via SIGINT.
    loop {
        if crossterm::event::poll(std::time::Duration::from_millis(200)).unwrap_or(false) {
            if let Ok(crossterm::event::Event::Key(k)) = crossterm::event::read() {
                // 只认按下：否则这次按键的松开事件会留在队列里，浮层关闭后被
                // 主循环当成又敲了一次（Windows 上每个键都有松开事件）。
                if !super::event::is_key_press(&k) {
                    continue;
                }
                use crossterm::event::KeyCode::*;
                // Enter defaults to "allow once" (matches the original
                // `read_line` prompt's `[1]` default).
                let approval = match k.code {
                    Char('1') | Enter => Approval::AllowOnce,
                    Char('2') => Approval::AllowSession,
                    Char('3') => Approval::AllowAlways,
                    _ => Approval::Deny,
                };
                // 抹掉刚绘制的授权浮层。agent turn 在返回后还会继续运行
                //（可能随后又弹出新的授权），若不清屏，残留的"需要授权"
                // 文字会让用户误以为还需要再次输入。底部状态栏会在 ratatui
                // 本轮 turn 结束后的下一次 draw 中重绘。
                let _ = execute!(
                    stdout(),
                    SavePosition,
                    MoveTo(0, top),
                    Clear(ClearType::FromCursorDown),
                    RestorePosition,
                );
                return approval;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_flag_round_trip() {
        let pause = Arc::new(AtomicBool::new(false));
        let a = TuiApprover::new(pause.clone());
        // Just exercise construction and the pause accessor; the full prompt
        // path needs a real TTY and is covered by manual testing.
        assert!(!a.pause.load(Ordering::SeqCst));
        a.pause.store(true, Ordering::SeqCst);
        assert!(a.pause.load(Ordering::SeqCst));
    }
}
