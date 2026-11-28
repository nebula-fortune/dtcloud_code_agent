//! TUI event handling.

use crossterm::event::{self, Event as CrosstermEvent, KeyEvent, MouseEvent};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Internal event type.
pub enum Event {
    Key(KeyEvent),
    Mouse(MouseEvent),
    /// 模型生成的「下一步建议」到达（后台任务 → UI；见
    /// `app/suggestion.rs::parse_model_suggestion` 与 runtime 的生成挂点）。
    Suggestion(String),
}

/// Spawn a task that polls crossterm events and sends them to a channel.
///
/// `pause` is checked at the top of every iteration: when set (by the TUI
/// approval modal), this loop skips its `event::poll` call entirely, yielding
/// crossterm's single event source to the modal's blocking keypress read.
/// Without this coordination the two threads race and silently lose events.
pub fn spawn_event_loop(
    tx: mpsc::UnboundedSender<Event>,
    pause: Arc<AtomicBool>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || loop {
        if pause.load(Ordering::SeqCst) {
            // Modal owns crossterm; back off briefly so we don't spin.
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        // Poll with a small timeout so we can also send ticks.
        if event::poll(Duration::from_millis(100)).unwrap_or(false) {
            match event::read() {
                Ok(CrosstermEvent::Key(key)) => {
                    if tx.send(Event::Key(key)).is_err() {
                        break;
                    }
                }
                Ok(CrosstermEvent::Mouse(mouse)) => {
                    if tx.send(Event::Mouse(mouse)).is_err() {
                        break;
                    }
                }
                Ok(CrosstermEvent::Resize(_, _)) => {}
                _ => {}
            }
        }
    })
}
