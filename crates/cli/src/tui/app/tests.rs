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

    #[test]
    fn file_tree_cache_tracks_query_and_expansion() {
        let mut app = App::new();
        app.all_files = vec![
            "src/main.rs".to_string(),
            "src/lib.rs".to_string(),
            "README.md".to_string(),
        ];

        // 初始折叠：根层有 src，但不显示其子文件。
        let collapsed = app.file_tree_entries();
        assert!(collapsed.iter().any(|(_, name, ..)| name.as_str() == "src"));
        assert!(!collapsed
            .iter()
            .any(|(_, name, ..)| name.as_str() == "main.rs"));

        // 展开目录后缓存失效，子文件出现在列表里。
        app.set_dir_expanded("src", true);
        let expanded = app.file_tree_entries();
        assert!(expanded
            .iter()
            .any(|(_, name, ..)| name.as_str() == "main.rs"));

        // 修改搜索词后缓存失效，只保留匹配项。
        app.mutate_file_search(|q| q.push_str("readme"));
        let filtered = app.file_tree_entries();
        assert!(filtered
            .iter()
            .any(|(_, name, ..)| name.as_str() == "README.md"));
        assert!(filtered
            .iter()
            .all(|(_, _, path, ..)| { path.to_lowercase().contains("readme") }));
    }
}

#[cfg(test)]
mod tool_output_tests {
    use super::super::helpers::{append_tool_output, truncate_output};
    use crate::tui::state::{App, StatusState};
    use std::borrow::Cow;

    #[test]
    fn truncate_output_borrows_short_content() {
        let out = truncate_output("all good");
        assert!(matches!(out, Cow::Borrowed("all good")));
    }

    #[test]
    fn truncate_output_falls_back_to_char_boundary() {
        // 600 字节 CJK：字节 500 不是字符边界，直接切片会 panic。
        let content = "中".repeat(200);
        let out = truncate_output(&content);
        assert!(out.ends_with("..."));
        assert_eq!(out.len(), 498 + 3, "should cut at last boundary <= 500");
    }

    #[test]
    fn append_tool_output_routes_bash_to_terminal() {
        let mut app = App::new();
        append_tool_output(&mut app, "Bash", "line1\nline2", false);
        assert_eq!(app.terminal_lines, vec!["$ line1", "$ line2"]);
        assert_eq!(app.panel_messages.len(), 1);
        assert_eq!(app.panel_messages[0].0, "[Bash] line1\nline2");
        assert_eq!(app.panel_messages[0].1, StatusState::Ready);
    }

    #[test]
    fn append_tool_output_non_bash_skips_terminal() {
        let mut app = App::new();
        append_tool_output(&mut app, "Read", "file body", true);
        assert!(app.terminal_lines.is_empty());
        assert_eq!(app.panel_messages[0].1, StatusState::Error);
    }

    #[test]
    fn append_tool_output_trims_oldest_entries() {
        let mut app = App::new();
        app.terminal_lines
            .extend((0..500).map(|i| format!("old {i}")));
        app.panel_messages
            .extend((0..200).map(|i| (format!("old {i}"), StatusState::Ready)));

        append_tool_output(&mut app, "Bash", "new line", false);

        assert_eq!(app.terminal_lines.len(), 500);
        assert_eq!(app.terminal_lines.last().unwrap(), "$ new line");
        // 500 旧行 + 1 新行 → 丢掉最旧的 1 行。
        assert_eq!(app.terminal_lines.first().unwrap(), "old 1");
        assert_eq!(app.panel_messages.len(), 200);
        assert_eq!(app.panel_messages.last().unwrap().0, "[Bash] new line");
        assert_eq!(app.panel_messages.first().unwrap().0, "old 1");
    }
}

#[cfg(test)]
mod chat_scroll_tests {
    use super::super::handle_mouse_event;
    use crate::tui::state::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};

    fn wheel(kind: MouseEventKind) -> MouseEvent {
        MouseEvent {
            kind,
            column: 1,
            row: 1,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn page_keys_scroll_transcript_and_clamp_at_limits() {
        let mut app = App::new();
        app.chat_scroll_limit = 25;

        app.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        assert_eq!(app.chat_scroll, 10);
        app.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE));
        assert_eq!(app.chat_scroll, 25);

        app.handle_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
        assert_eq!(app.chat_scroll, 15);
    }

    #[test]
    fn mouse_wheel_scrolls_transcript_by_wheel_step() {
        let mut app = App::new();
        app.chat_scroll_limit = 10;

        for _ in 0..5 {
            handle_mouse_event(&mut app, wheel(MouseEventKind::ScrollUp));
        }
        assert_eq!(app.chat_scroll, 10);

        handle_mouse_event(&mut app, wheel(MouseEventKind::ScrollDown));
        assert_eq!(app.chat_scroll, 7);
    }

    #[test]
    fn non_scroll_mouse_motion_is_ignored() {
        let mut app = App::new();
        app.chat_scroll_limit = 10;

        handle_mouse_event(&mut app, wheel(MouseEventKind::Moved));

        assert_eq!(app.chat_scroll, 0);
    }
}

#[cfg(test)]
mod quit_key_tests {
    use crate::tui::state::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn esc() -> KeyEvent {
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
    }

    #[test]
    fn esc_requires_a_second_press_to_quit() {
        let mut app = App::new();

        app.handle_key(esc());
        assert!(!app.should_quit);
        app.handle_key(esc());
        assert!(app.should_quit);
    }

    #[test]
    fn stale_esc_press_only_rearms_the_hint() {
        let mut app = App::new();
        app.last_esc_at = Some(std::time::Instant::now() - std::time::Duration::from_secs(5));

        app.handle_key(esc());

        assert!(!app.should_quit);
        assert!(app.last_esc_at.is_some());
    }
}

/// 「下一步建议」的键位行为（[chat].prompt_suggestions 的交互面；规则本体
/// 在 suggestion.rs 的单测）。
#[cfg(test)]
mod prompt_suggestion_keys_tests {
    use crate::tui::state::{App, Mode};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_accepts_the_suggestion_into_the_input() {
        let mut app = App::new();
        app.suggestion = Some("运行测试，验证以上修改".to_string());

        app.handle_key(key(KeyCode::Tab));

        assert_eq!(app.input, "运行测试，验证以上修改");
        assert_eq!(app.cursor_pos, app.input.len(), "光标停在句尾");
        assert_eq!(app.suggestion, None, "接受后建议清空");
        assert_eq!(app.mode, Mode::Build, "Tab 被建议接管，模式不变");
        assert!(
            !app.entries.iter().any(
                |e| matches!(e, crate::tui::state::ChatEntry::System(s) if s.contains("模式"))
            ),
            "不产生模式切换的系统消息"
        );
    }

    #[test]
    fn tab_without_a_suggestion_still_toggles_the_mode() {
        let mut app = App::new();

        app.handle_key(key(KeyCode::Tab));

        assert_eq!(app.mode, Mode::Plan, "无建议时 Tab 保持原语义");
        assert_eq!(app.input, "");
    }

    #[test]
    fn tab_with_a_non_empty_input_toggles_the_mode_even_if_a_suggestion_exists() {
        let mut app = App::new();
        app.suggestion = Some("运行测试，验证以上修改".to_string());
        app.input = "帮我看一下".to_string();
        app.cursor_pos = app.input.len();

        app.handle_key(key(KeyCode::Tab));

        assert_eq!(app.mode, Mode::Plan);
        assert_eq!(app.input, "帮我看一下", "输入不受影响");
    }

    #[test]
    fn side_view_tab_does_not_consume_the_main_suggestion() {
        let mut app = App::new();
        app.suggestion = Some("运行测试，验证以上修改".to_string());
        app.side_entries
            .push(crate::tui::state::ChatEntry::System("旁路回答".into()));
        app.side_view = true;

        app.handle_key(key(KeyCode::Tab));

        assert_eq!(app.mode, Mode::Plan, "旁路视图里 Tab 保持模式切换语义");
        assert_eq!(app.input, "", "主线建议不被填进旁路输入");
        assert!(app.suggestion.is_some(), "建议属于主线状态，旁路视图不消费");
    }

    #[test]
    fn typing_invalidates_the_suggestion() {
        let mut app = App::new();
        app.suggestion = Some("运行测试，验证以上修改".to_string());

        app.handle_key(key(KeyCode::Char('a')));

        assert_eq!(app.suggestion, None, "打字即失效");
        assert_eq!(app.input, "a");
    }

    #[test]
    fn backspace_invalidates_the_suggestion() {
        let mut app = App::new();
        app.input = "ab".to_string();
        app.cursor_pos = app.input.len();
        app.suggestion = Some("运行测试，验证以上修改".to_string());

        app.handle_key(key(KeyCode::Backspace));

        assert_eq!(app.suggestion, None);
    }

    #[test]
    fn submitting_clears_the_suggestion() {
        let mut app = App::new();
        app.suggestion = Some("运行测试，验证以上修改".to_string());
        app.input = "hi".to_string();

        let submitted = app.handle_key(key(KeyCode::Enter));

        assert_eq!(submitted.as_deref(), Some("hi"));
        assert_eq!(app.suggestion, None, "提交即作废旧建议");
        assert_eq!(app.input, "");
    }
}

/// 自动驾驶状态字段与开关（命令入口 /autopilot；链决策矩阵在 autopilot.rs）。
#[cfg(test)]
mod autopilot_state_tests {
    use crate::tui::state::{App, AUTOPILOT_DEFAULT_MAX_TURNS};

    #[test]
    fn defaults_are_off_with_a_ten_turn_cap() {
        let app = App::new();
        assert!(!app.autopilot);
        assert_eq!(app.autopilot_turns, 0);
        assert_eq!(app.autopilot_max, AUTOPILOT_DEFAULT_MAX_TURNS);
        assert_eq!(app.autopilot_max, 10);
    }
}

/// 多行输入（Shift/Ctrl+Enter 换行）与输入历史（↑↓ 浏览、草稿保留）。
#[cfg(test)]
mod multiline_history_tests {
    use crate::tui::state::App;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn shift_enter_inserts_a_newline_instead_of_submitting() {
        let mut app = App::new();
        app.input = "第一行".into();
        app.cursor_pos = app.input.len();

        app.handle_key(key(KeyCode::Enter, KeyModifiers::SHIFT));

        assert!(app.input.ends_with('\n'), "换行已插入");
        assert_eq!(app.cursor_pos, app.input.len());
        // 无提交：会话里没有新的 user entry。
        assert!(app
            .entries
            .iter()
            .all(|e| !matches!(e, crate::tui::state::ChatEntry::User { .. })));
    }

    #[test]
    fn ctrl_enter_also_inserts_a_newline() {
        let mut app = App::new();
        app.handle_key(key(KeyCode::Enter, KeyModifiers::CONTROL));
        assert_eq!(app.input, "\n");
    }

    #[test]
    fn plain_enter_submits_the_whole_multiline_draft() {
        let mut app = App::new();
        app.input = "第一行\n第二行".into();

        let submitted = app.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

        assert_eq!(submitted.as_deref(), Some("第一行\n第二行"));
        assert_eq!(
            app.input_history.last().map(String::as_str),
            Some("第一行\n第二行"),
            "多行草稿整条进历史"
        );
    }

    #[test]
    fn input_box_grows_with_explicit_newlines_and_clamps() {
        let mut app = App::new();
        assert_eq!(app.input_row_count(), 4, "空输入维持现状高度");
        // 两行在现状 4 行框（内容 2 行）里正好放下：高度不变。
        app.input = "a\nb".into();
        assert_eq!(app.input_row_count(), 4);
        // 第 3 行起增高。
        app.input = "a\nb\nc".into();
        assert_eq!(app.input_row_count(), 5);
        let many = "\n".repeat(50);
        app.input = many;
        assert_eq!(app.input_row_count(), 9, "上限钳制");
    }

    #[test]
    fn up_down_browse_history_with_draft_roundtrip() {
        let mut app = App::new();
        app.record_history("第一条");
        app.record_history("第二条");
        app.input = "草稿".into();

        // ↑ 进入浏览态：存草稿，先看到最近一条。
        app.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input, "第二条");
        assert_eq!(app.input_draft, "草稿");

        // 再 ↑：更旧一条。
        app.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input, "第一条");

        // ↓ 回到最近一条，再 ↓ 恢复草稿并退出浏览态。
        app.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.input, "第二条");
        app.handle_key(key(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(app.input, "草稿");
        assert_eq!(app.input_history_pos, None);
    }

    #[test]
    fn editing_while_browsing_exits_browse_mode() {
        let mut app = App::new();
        app.record_history("第一条");
        app.record_history("第二条");
        app.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input_history_pos, Some(1));

        app.handle_key(key(KeyCode::Char('x'), KeyModifiers::NONE));

        assert_eq!(app.input_history_pos, None, "编辑即退出浏览态");
        assert_eq!(app.input, "第二条x");
        // 再 ↑ 重新进入浏览态：先保存当前文本为草稿。
        app.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert_eq!(app.input_draft, "第二条x");
        assert_eq!(app.input, "第二条");
    }

    #[test]
    fn history_dedupes_consecutive_and_caps_at_100() {
        let mut app = App::new();
        app.record_history("同一条");
        app.record_history("同一条");
        app.record_history("另一条");
        app.record_history("另一条");
        assert_eq!(
            app.input_history,
            vec!["同一条".to_string(), "另一条".to_string()]
        );

        for i in 0..150 {
            app.record_history(&format!("第{i}条"));
        }
        assert_eq!(
            app.input_history.len(),
            crate::tui::state::INPUT_HISTORY_CAP
        );
        assert_eq!(
            app.input_history.last().map(String::as_str),
            Some("第149条"),
            "超限丢最旧"
        );
    }

    #[test]
    fn up_is_a_noop_without_history() {
        let mut app = App::new();
        app.handle_key(key(KeyCode::Up, KeyModifiers::NONE));
        assert!(app.input.is_empty());
        assert_eq!(app.input_history_pos, None);
    }
}

/// 输入历史跨会话持久化（~/.dtcloud-code/input_history.json）：
/// 保存/加载往返、损坏降级、上限裁剪、空条目过滤、父目录创建。
#[cfg(test)]
mod history_persistence_tests {
    use crate::tui::state::{
        load_history_from_disk, set_test_history_path, App, INPUT_HISTORY_CAP,
    };
    use std::path::PathBuf;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!(
            "tui-hist-test-{}-{}-{tag}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    #[test]
    fn save_then_load_roundtrips_across_app_instances() {
        let dir = temp_dir("roundtrip");
        set_test_history_path(Some(dir.0.join("input_history.json")));

        let mut app = App::new();
        assert!(
            app.input_history.is_empty(),
            "无历史文件时启动为空（不读真实用户数据）"
        );
        app.record_history("第一条");
        app.record_history("第二条");

        let mut next = App::new();
        next.input_history = load_history_from_disk(None);
        assert_eq!(
            next.input_history,
            vec!["第一条".to_string(), "第二条".to_string()]
        );
    }

    #[test]
    fn corrupted_history_file_degrades_to_empty() {
        let dir = temp_dir("corrupt");
        let path = dir.0.join("input_history.json");
        std::fs::write(&path, "][ not json ][").unwrap();
        set_test_history_path(Some(path));

        assert_eq!(load_history_from_disk(None), Vec::<String>::new());
    }

    #[test]
    fn without_an_injected_path_nothing_is_persisted_or_read() {
        // 单测里没有注入路径：既不写真实数据目录，也不读。此前
        // history_dedupes_consecutive_and_caps_at_100 这类用例会把夹具写进
        // 真实的 ~/.dtcloud-code/input_history.json。
        set_test_history_path(None);
        let mut app = App::new();
        app.record_history("不该落到任何地方的输入");

        assert!(app.input_history.len() == 1, "内存历史照常工作");
        assert!(
            load_history_from_disk(None).is_empty(),
            "没有注入路径就没有落盘"
        );
    }

    #[test]
    fn load_trims_to_the_most_recent_cap() {
        let dir = temp_dir("cap");
        let path = dir.0.join("input_history.json");
        let many: Vec<String> = (0..150).map(|i| format!("第{i}条")).collect();
        std::fs::write(&path, serde_json::to_string(&many).unwrap()).unwrap();
        set_test_history_path(Some(path));

        let loaded = load_history_from_disk(None);
        assert_eq!(loaded.len(), INPUT_HISTORY_CAP);
        assert_eq!(loaded.first().map(String::as_str), Some("第50条"));
        assert_eq!(loaded.last().map(String::as_str), Some("第149条"));
    }

    #[test]
    fn empty_entries_are_dropped_on_load() {
        let dir = temp_dir("empty-entries");
        let path = dir.0.join("input_history.json");
        std::fs::write(&path, r#"["ok", "", "也是有效"]"#).unwrap();
        set_test_history_path(Some(path));

        assert_eq!(
            load_history_from_disk(None),
            vec!["ok".to_string(), "也是有效".to_string()]
        );
    }

    #[test]
    fn missing_parent_dir_is_created_on_save() {
        let dir = temp_dir("mkdir");
        let path = dir.0.join("deep/nested/input_history.json");
        set_test_history_path(Some(path.clone()));

        let mut app = App::new();
        app.record_history("落盘");
        assert!(path.exists(), "父目录已创建且文件落盘");
    }
}

/// 旁路会话（/btw）：双转录数据源与视图切换（turn 执行在 runtime，无法
/// headless 驱动——见 execute_side_turn；命令解析语义见下）。
#[cfg(test)]
mod btw_side_session_tests {
    use crate::tui::state::{App, ChatEntry};

    #[test]
    fn visible_entries_follows_the_view() {
        let mut app = App::new();
        app.entries.push(ChatEntry::System("主线消息".into()));

        assert!(matches!(
            app.visible_entries().first(),
            Some(ChatEntry::System(s)) if s == "主线消息"
        ));

        app.side_entries.push(ChatEntry::System("旁路消息".into()));
        app.side_view = true;
        assert!(matches!(
            app.visible_entries().first(),
            Some(ChatEntry::System(s)) if s == "旁路消息"
        ));
        // 主转录不受影响。
        assert!(matches!(
            app.entries.first(),
            Some(ChatEntry::System(s)) if s == "主线消息"
        ));
    }

    #[test]
    fn toggle_requires_an_existing_side_session() {
        let mut app = App::new();
        assert!(!app.toggle_side_view(), "空旁路会话不给切换");
        assert!(!app.side_view);

        app.side_entries.push(ChatEntry::System("旁路".into()));
        assert!(app.toggle_side_view());
        assert!(app.side_view);
        assert!(app.toggle_side_view());
        assert!(!app.side_view);
    }

    #[test]
    fn discard_clears_transcript_and_exits_the_view() {
        let mut app = App::new();
        app.side_entries.push(ChatEntry::System("旁路".into()));
        app.side_view = true;

        app.discard_side_session();

        assert!(app.side_entries.is_empty());
        assert!(!app.side_view);
    }

    #[test]
    fn view_switch_resets_scroll_offset() {
        let mut app = App::new();
        app.chat_scroll = 5;
        app.side_entries.push(ChatEntry::System("旁路".into()));

        app.toggle_side_view();

        assert_eq!(app.chat_scroll, 0, "切换视图回到底部");
        assert_eq!(app.chat_scroll_limit, 0);
    }
}

/// /btw 命令解析（cmd_btw 的纯逻辑面；turn 执行在 runtime）。
#[cfg(test)]
mod btw_command_tests {
    use crate::tui::app::commands::parse_btw;

    #[test]
    fn parses_ask_discard_and_help() {
        assert!(
            matches!(parse_btw("/btw 这个错误怎么回事"), crate::tui::app::commands::BtwAction::Ask(p) if p == "这个错误怎么回事")
        );
        assert!(
            matches!(parse_btw("/btw   带空格的问题  "), crate::tui::app::commands::BtwAction::Ask(p) if p == "带空格的问题")
        );
        assert!(matches!(
            parse_btw("/btw discard"),
            crate::tui::app::commands::BtwAction::Discard
        ));
        assert!(matches!(
            parse_btw("/btw"),
            crate::tui::app::commands::BtwAction::Help
        ));
        assert!(matches!(
            parse_btw("/btw help"),
            crate::tui::app::commands::BtwAction::Help
        ));
    }

    #[test]
    fn bare_discard_prefix_is_not_a_question() {
        // "/btw discarded" 这类以 discard 为前缀的词按提问处理（trim 后
        // 精确匹配才算子命令）。
        assert!(matches!(
            parse_btw("/btw discard this later"),
            crate::tui::app::commands::BtwAction::Ask(p) if p == "discard this later"
        ));
    }
}

/// Ctrl+/ 切换键在不同终端下的到达形态（`keys::is_side_view_toggle`）。
/// 形态本身来自 2026-11-28 的 ConPTY 实测与 crossterm 各平台后端的源码，
/// 见该函数文档。
#[cfg(test)]
mod side_view_toggle_key_tests {
    use crate::tui::app::keys::is_side_view_toggle;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn windows_arrival_forms_toggle_the_view() {
        // Windows 传统控制台窗口
        assert!(is_side_view_toggle(&key(
            KeyCode::Char('/'),
            KeyModifiers::CONTROL
        )));
        // Windows 伪终端（Windows Terminal / VS Code 等 ConPTY 宿主）
        assert!(is_side_view_toggle(&key(
            KeyCode::Char('-'),
            KeyModifiers::SHIFT | KeyModifiers::CONTROL
        )));
    }

    #[test]
    fn unix_form_follows_the_platform() {
        // Unix 上 crossterm 把 0x1F 解成 Char('7') + CONTROL，要认；Windows 上
        // Ctrl+7 是字面字符，不是控制码，不能被劫持。
        let seven = key(KeyCode::Char('7'), KeyModifiers::CONTROL);
        assert_eq!(is_side_view_toggle(&seven), cfg!(unix));
    }

    #[test]
    fn lookalikes_do_not_toggle() {
        for (code, modifiers) in [
            (KeyCode::Char('/'), KeyModifiers::NONE),
            (KeyCode::Char('/'), KeyModifiers::SHIFT),
            (KeyCode::Char('-'), KeyModifiers::CONTROL),
            (KeyCode::Char('-'), KeyModifiers::SHIFT),
            (KeyCode::Char('_'), KeyModifiers::CONTROL),
        ] {
            assert!(
                !is_side_view_toggle(&key(code, modifiers)),
                "{code:?} {modifiers:?}"
            );
        }
    }
}
