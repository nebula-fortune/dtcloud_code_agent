//! End-to-end tests for the @ file reference picker in the TUI.
//!
//! Drives `App::handle_key` directly (no real TTY) to verify the full
//! state machine: '@' opens the picker, typing filters matches, Enter
//! splices the chosen path in place of '@<query>', and Esc / empty
//! Backspace strip '@<query>' from the input buffer.
//!
//! These tests also act as a regression test for the bug fixed in the
//! companion commit, where Enter/Esc cleared picker state but left the
//! '@<query>' text in `App.input`.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use dtcloud_code_cli::tui::state::App;

/// Convenience: build a KeyEvent with no modifiers.
fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// Type a single character by feeding handle_key a Char key event.
fn type_char(app: &mut App, c: char) {
    let _ = app.handle_key(key(KeyCode::Char(c)));
}

fn sample_files() -> Vec<String> {
    vec![
        "src/main.rs".to_string(),
        "src/lib.rs".to_string(),
        "Cargo.toml".to_string(),
    ]
}

fn app_with_files() -> App {
    let mut app = App::new();
    app.all_files = sample_files();
    app
}

#[test]
fn at_opens_picker() {
    let mut app = app_with_files();
    type_char(&mut app, 'h');
    type_char(&mut app, '@');

    assert!(app.file_picker.active, "picker should be active after '@'");
    // anchor points at the '@' itself (byte offset 1, just after the 'h').
    assert_eq!(app.picker_anchor, Some(1), "anchor should point at '@'");
    assert!(app.file_picker.query.is_empty());
    // 'h' and '@' are both in input; cursor sits after '@'.
    assert_eq!(app.input, "h@");
    assert_eq!(app.cursor_pos, 2);
}

#[test]
fn picker_typing_filters_matches() {
    let mut app = app_with_files();
    type_char(&mut app, '@');
    type_char(&mut app, 'm');
    type_char(&mut app, 'a');

    // After "ma" the picker should have matched "src/main.rs" via the
    // existing substring filter.
    assert!(
        app.file_picker.matches.iter().any(|m| m == "src/main.rs"),
        "expected 'src/main.rs' in matches, got: {:?}",
        app.file_picker.matches
    );
    assert_eq!(app.input, "@ma");
    assert_eq!(app.cursor_pos, 3);
}

#[test]
fn picker_enter_inserts_path_and_strips_query() {
    let mut app = app_with_files();
    type_char(&mut app, 'h');
    type_char(&mut app, '@');
    type_char(&mut app, 'm');
    type_char(&mut app, 'a');

    let _ = app.handle_key(key(KeyCode::Enter));

    assert!(
        !app.file_picker.active,
        "picker should be closed after Enter"
    );
    assert!(app.picker_anchor.is_none(), "anchor should be cleared");

    // '@ma' must be GONE; the shared cross-client '@path ' syntax replaces it.
    assert!(
        !app.input.contains("@ma"),
        "@ma should be stripped, got: {:?}",
        app.input
    );
    assert!(
        app.input.contains("@src/main.rs "),
        "expected chosen path insertion, got: {:?}",
        app.input
    );
    // 'h' before '@' is preserved.
    assert!(app.input.starts_with('h'), "got: {:?}", app.input);
    assert_eq!(app.input, "h@src/main.rs ");
    assert_eq!(app.cursor_pos, app.input.len());
}

#[test]
fn picker_esc_cancels_and_strips_query() {
    let mut app = app_with_files();
    type_char(&mut app, 'h');
    type_char(&mut app, '@');
    type_char(&mut app, 'm');
    type_char(&mut app, 'a');

    let _ = app.handle_key(key(KeyCode::Esc));

    assert!(!app.file_picker.active);
    assert!(app.picker_anchor.is_none());
    assert_eq!(
        app.input, "h",
        "expected only the pre-'@' text, got: {:?}",
        app.input
    );
    assert_eq!(app.cursor_pos, 1);
}

#[test]
fn picker_backspace_on_empty_exits() {
    let mut app = app_with_files();
    type_char(&mut app, '@');

    let _ = app.handle_key(key(KeyCode::Backspace));

    assert!(
        !app.file_picker.active,
        "Backspace on empty query should close picker"
    );
    assert!(app.picker_anchor.is_none(), "anchor should be cleared");
    // '@' is stripped.
    assert_eq!(app.input, "", "got: {:?}", app.input);
    assert_eq!(app.cursor_pos, 0);
}
