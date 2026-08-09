//! app 模块单元测试：活跃工具推进与侧栏交互。

#[cfg(test)]
mod active_tool_tests {
    use super::super::helpers::update_active_tool;
    use crate::tui::state::App;
    use dtcloud_code_core::agent::StreamEvent;
    use std::collections::VecDeque;

    fn tool_call(name: &str, id: &str) -> StreamEvent {
        StreamEvent::ToolCall {
            name: name.to_string(),
            id: id.to_string(),
            arguments: "{}".to_string(),
        }
    }

    fn tool_result(name: &str, id: &str) -> StreamEvent {
        StreamEvent::ToolResult {
            name: name.to_string(),
            id: id.to_string(),
            result: String::new(),
            success: true,
        }
    }

    #[test]
    fn active_tool_advances_through_parallel_calls() {
        let mut app = App::new();
        let mut pending = VecDeque::new();

        update_active_tool(&mut app, &mut pending, &tool_call("read_file", "1"));
        update_active_tool(&mut app, &mut pending, &tool_call("bash", "2"));
        assert_eq!(
            app.active_tool.as_ref().map(|(name, _)| name.as_str()),
            Some("read_file")
        );

        update_active_tool(&mut app, &mut pending, &tool_result("read_file", "1"));
        assert_eq!(
            app.active_tool.as_ref().map(|(name, _)| name.as_str()),
            Some("bash")
        );

        update_active_tool(&mut app, &mut pending, &tool_result("bash", "2"));
        assert!(app.active_tool.is_none());
        assert!(pending.is_empty());
    }

    #[test]
    fn done_clears_all_pending_tools() {
        let mut app = App::new();
        let mut pending = VecDeque::new();
        update_active_tool(&mut app, &mut pending, &tool_call("bash", "1"));

        update_active_tool(&mut app, &mut pending, &StreamEvent::Done);

        assert!(app.active_tool.is_none());
        assert!(pending.is_empty());
    }

    #[test]
    fn turn_summary_is_retained_for_post_turn_rendering() {
        let mut app = App::new();
        let mut pending = VecDeque::new();
        let summary = dtcloud_code_core::agent::TurnSummary {
            duration_ms: 1_200,
            rounds: 2,
            tool_calls: 1,
            prompt_tokens: 800,
            completion_tokens: 200,
            cached_tokens: 400,
            files_changed: vec!["src/agent.rs".into()],
            commands: vec![dtcloud_code_core::agent::TurnCommand {
                command: "cargo test -p core".into(),
                success: true,
                is_test: true,
            }],
        };

        update_active_tool(
            &mut app,
            &mut pending,
            &StreamEvent::TurnSummary(summary.clone()),
        );

        assert_eq!(app.turn_summary, Some(summary));
    }
}

#[cfg(test)]
mod sidebar_interaction_tests {
    use super::super::mouse::handle_sidebar_click;
    use crate::tui::state::{App, SidebarMode};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    #[test]
    fn ctrl_b_toggles_sidebar_without_intermediate_duplicate_state() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;

        app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        assert_eq!(app.sidebar_mode, SidebarMode::Hidden);

        app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));
        assert_eq!(app.sidebar_mode, SidebarMode::Full);
    }

    #[test]
    fn ctrl_b_hides_sidebar_and_returns_focus_to_input() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.file_explorer_focused = true;
        app.file_search_query = "main".to_string();
        app.all_files = vec!["src/main.rs".to_string()];

        app.handle_key(KeyEvent::new(KeyCode::Char('b'), KeyModifiers::CONTROL));

        assert_eq!(app.sidebar_mode, SidebarMode::Hidden);
        assert!(!app.file_explorer_focused);
        assert!(app.file_search_query.is_empty());
    }

    #[test]
    fn enter_on_filtered_file_inserts_context_and_returns_to_input() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.file_explorer_focused = true;
        app.file_search_query = "target".to_string();
        app.all_files = vec!["src/main.rs".to_string(), "src/target.rs".to_string()];
        app.expanded_dirs.insert("src".to_string());

        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert_eq!(app.input, "@src/target.rs ");
        assert_eq!(app.cursor_pos, app.input.len());
        assert!(!app.file_explorer_focused);
        assert!(app.file_search_query.is_empty());
    }

    #[test]
    fn hash_picker_uses_fuzzy_match_and_remembers_selection() {
        let mut app = App::new();
        app.all_files = vec!["src/main.rs".to_string(), "src/file_context.rs".to_string()];

        app.handle_key(KeyEvent::new(KeyCode::Char('#'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert_eq!(app.input, "#src/file_context.rs ");
        assert_eq!(app.file_picker.recent, vec!["src/file_context.rs"]);

        app.handle_key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::NONE));
        assert_eq!(app.file_picker.matches, vec!["src/file_context.rs"]);
    }

    #[test]
    fn clicking_sidebar_file_inserts_context() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = vec!["README.md".to_string()];

        handle_sidebar_click(&mut app, 5, 3, 120, 24);

        assert_eq!(app.input, "@README.md ");
        assert!(app.input_focused);
        assert!(!app.file_explorer_focused);
    }

    #[test]
    fn clicking_sidebar_directory_expands_it() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = vec!["src/main.rs".to_string()];

        handle_sidebar_click(&mut app, 5, 3, 120, 24);

        assert!(app.expanded_dirs.contains("src"));
        assert!(app.file_explorer_focused);
        assert!(!app.input_focused);
    }
}
