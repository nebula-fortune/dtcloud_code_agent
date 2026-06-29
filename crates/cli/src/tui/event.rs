//! TUI event handling.

use crossterm::event::{self, Event as CrosstermEvent, KeyEvent, MouseEvent};
use std::time::Duration;
use tokio::sync::mpsc;

/// Internal event type.
pub enum Event {
    #[allow(dead_code)]
    Key(KeyEvent),
    #[allow(dead_code)]
    Mouse(MouseEvent),
    #[allow(dead_code)]
    Resize(u16, u16),
    #[allow(dead_code)]
    Tick,
}

/// Spawn a task that polls crossterm events and sends them to a channel.
pub fn spawn_event_loop(tx: mpsc::UnboundedSender<Event>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        loop {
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
                    Ok(CrosstermEvent::Resize(w, h)) => {
                        if tx.send(Event::Resize(w, h)).is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    })
}
