//! TUI event handling.

use crossterm::event::{self, Event as CrosstermEvent, KeyEvent, KeyEventKind, MouseEvent};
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

/// 只有「按下」才算一次输入；松开事件不算。
///
/// Windows 的控制台总会把按键的按下与松开各送一条记录，crossterm 自 0.26
/// 起如实上报为 [`KeyEventKind::Release`]。不过滤会让每个键生效两次：打字
/// 重复、Tab 接受建议后又切了模式、Esc / Ctrl+C「两秒内再按一次才退出」的
/// 保护被一次按键的按下 + 松开击穿（2026-11-28 在 ConPTY 下实测复现）。
/// Unix 上只有显式开启 kitty 协议的 `REPORT_EVENT_TYPES` 才会出现松开事件，
/// 一并挡掉。按住不放的自动重复仍是 [`KeyEventKind::Press`]（Unix 的
/// [`KeyEventKind::Repeat`] 同理），照常算输入。
///
/// 所有读按键的地方（事件循环、审批浮层的直读）都必须经过它。
#[must_use]
pub fn is_key_press(key: &KeyEvent) -> bool {
    key.kind != KeyEventKind::Release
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
                    if !is_key_press(&key) {
                        continue;
                    }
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

#[cfg(test)]
mod tests {
    use super::is_key_press;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

    #[test]
    fn release_is_not_a_key_press() {
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        assert!(!is_key_press(&release));
    }

    #[test]
    fn press_and_repeat_are_key_presses() {
        // 按住不放的自动重复必须照常算输入（长按退格连删依赖它）。
        for kind in [KeyEventKind::Press, KeyEventKind::Repeat] {
            let key = KeyEvent::new_with_kind(KeyCode::Backspace, KeyModifiers::NONE, kind);
            assert!(is_key_press(&key), "{kind:?}");
        }
        assert!(is_key_press(&KeyEvent::new(
            KeyCode::Enter,
            KeyModifiers::NONE
        )));
    }
}
