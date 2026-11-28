//! ui 模块渲染测试：侧栏布局与足部可见性。

#[cfg(test)]
mod chat_window_tests {
    use super::super::render;
    use crate::tui::state::{App, ChatEntry, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn chat_renders_tail_and_scrolls_back_to_oldest_entries() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        for i in 0..40 {
            app.entries.push(ChatEntry::User {
                content: format!("message-{i:02}"),
                ts: String::new(),
            });
        }

        let tail = render_text(80, 20, &mut app);
        assert!(tail.contains("message-39"), "{tail}");
        assert!(!tail.contains("message-00"), "{tail}");

        // 窗口裁剪后向上翻到顶：最旧的 entry 可见，最新的不可见。
        app.chat_scroll = usize::MAX;
        let top = render_text(80, 20, &mut app);
        assert!(top.contains("message-00"), "{top}");
        assert!(!top.contains("message-39"), "{top}");
    }

    #[test]
    fn chat_scrolled_viewport_stays_anchored_while_new_lines_stream_in() {
        fn visible_message_lines(screen: &str) -> Vec<String> {
            screen
                .lines()
                .filter(|line| line.contains("message-"))
                .map(str::to_string)
                .collect()
        }

        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        for i in 0..40 {
            app.entries.push(ChatEntry::User {
                content: format!("message-{i:02}"),
                ts: String::new(),
            });
        }
        // 首帧算出可回滚上限，再上翻 5 行。
        let _ = render_text(80, 20, &mut app);
        app.chat_scroll = 5;
        let before = render_text(80, 20, &mut app);
        let before_visible = visible_message_lines(&before);

        // 模拟流式新增 5 条：窗口起点不应随总行数下移。
        for i in 40..45 {
            app.entries.push(ChatEntry::User {
                content: format!("message-{i:02}"),
                ts: String::new(),
            });
        }
        let after = render_text(80, 20, &mut app);
        assert_eq!(visible_message_lines(&after), before_visible);
        assert!(app.chat_scroll > 5, "offset should grow with new lines");
        assert!(app.chat_scroll <= app.chat_scroll_limit);
    }

    #[test]
    fn scrolled_chat_shows_back_to_bottom_hint() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        for i in 0..40 {
            app.entries.push(ChatEntry::User {
                content: format!("message-{i:02}"),
                ts: String::new(),
            });
        }

        // CJK 宽字符在 TestBackend 中占两个单元格（第二个为空），比较前去掉空白。
        fn compact(text: &str) -> String {
            text.chars().filter(|c| !c.is_whitespace()).collect()
        }

        // 锚定尾部时不显示提示；上翻后底部状态条给出回到尾部的快捷键。
        let bottom = compact(&render_text(120, 20, &mut app));
        assert!(!bottom.contains("已上翻"), "{bottom}");

        app.chat_scroll = usize::MAX;
        let scrolled = render_text(120, 20, &mut app);
        assert!(app.chat_scroll > 0);
        assert!(compact(&scrolled).contains("已上翻"), "{scrolled}");
    }

    #[test]
    fn chat_cache_invalidates_when_entry_content_changes_in_place() {
        // 渲染缓存按 (索引, 宽度, 主题, 内容指纹) 命中；同一索引上的内容
        // 被替换（如 /clear 后复用槽位）必须重渲，不能显示旧文案。
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries.push(ChatEntry::User {
            content: "first-copy".to_string(),
            ts: String::new(),
        });
        assert!(render_text(80, 20, &mut app).contains("first-copy"));

        if let ChatEntry::User { content, .. } = &mut app.entries[0] {
            *content = "second-copy".to_string();
        }
        let updated = render_text(80, 20, &mut app);
        assert!(updated.contains("second-copy"), "{updated}");
        assert!(!updated.contains("first-copy"), "{updated}");
    }
}

#[cfg(test)]
mod sidebar_render_tests {
    use super::super::render;
    use crate::tui::state::{App, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn sidebar_uses_resource_focused_layout_without_duplicate_status_blocks() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = vec!["src/main.rs".to_string(), "README.md".to_string()];

        let screen = render_text(120, 32, &mut app);
        let compact = screen.replace(' ', "");

        assert!(compact.contains("资源管理器"), "{screen}");
        assert!(screen.contains("README.md"), "{screen}");
        assert!(!compact.contains("会话状态"), "{screen}");
        assert!(!compact.contains("工作目录"), "{screen}");
        assert!(!compact.contains("快捷键"), "{screen}");
    }

    #[test]
    fn sidebar_footer_remains_visible_at_minimum_wide_terminal_size() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Full;
        app.all_files = (0..40).map(|i| format!("file-{i:02}.rs")).collect();

        let screen = render_text(100, 24, &mut app);

        assert!(screen.contains("⇧^E 聚"), "{screen}");
        assert!(screen.contains("^B 隐"), "{screen}");
    }

    #[test]
    fn bottom_bar_renders_structured_turn_status() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.turn_status = Some(dtcloud_code_core::agent::TurnStatus::Cancelled);

        let screen = render_text(100, 24, &mut app);

        assert!(screen.contains("CANCELLED"), "{screen}");
        assert!(!screen.contains("READY"), "{screen}");
    }
}

/// 「下一步建议」的渲染：仅空输入 + 有建议时，灰色占位整行替换 + Tab 提示。
#[cfg(test)]
mod prompt_suggestion_render_tests {
    use super::super::render;
    use crate::tui::state::{App, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// CJK 宽字符在 buffer 里每格占两列、逐格拼接时会插入空格；断言前去空白。
    fn flat(screen: &str) -> String {
        screen.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn empty_input_renders_the_suggestion_with_a_tab_hint() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.suggestion = Some("运行测试，验证以上修改".to_string());

        let screen = flat(&render_text(80, 20, &mut app));

        assert!(screen.contains("运行测试，验证以上修改"), "{screen}");
        assert!(screen.contains("Tab填入"), "{screen}");
    }

    #[test]
    fn non_empty_input_hides_the_suggestion() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.suggestion = Some("运行测试，验证以上修改".to_string());
        app.input = "帮我看一下".to_string();

        let screen = flat(&render_text(80, 20, &mut app));

        assert!(screen.contains("帮我看一下"), "{screen}");
        assert!(!screen.contains("运行测试，验证以上修改"), "{screen}");
        assert!(!screen.contains("Tab填入"), "{screen}");
    }

    #[test]
    fn side_view_hides_the_main_suggestion() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.suggestion = Some("运行测试，验证以上修改".to_string());
        app.side_entries
            .push(crate::tui::state::ChatEntry::System("旁路回答".into()));
        app.side_view = true;

        let screen = flat(&render_text(80, 20, &mut app));

        assert!(
            !screen.contains("运行测试，验证以上修改"),
            "主线建议不进旁路视图：{screen}"
        );
        assert!(!screen.contains("Tab填入"), "{screen}");
        assert!(screen.contains("旁路问答"), "旁路视图标题可见：{screen}");
    }

    #[test]
    fn no_suggestion_renders_the_bare_empty_input() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;

        let screen = flat(&render_text(80, 20, &mut app));

        assert!(!screen.contains("Tab填入"), "{screen}");
    }
}

/// [ui].status_shortcuts：快捷键提示栏可整体隐藏（给分支名/长路径腾空间）。
#[cfg(test)]
mod status_shortcuts_tests {
    use super::super::render;
    use crate::tui::state::{App, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn shortcuts_bar_is_visible_by_default() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;

        let screen = render_text(100, 24, &mut app);

        assert!(screen.contains("Explorer"), "{screen}");
        assert!(screen.contains("Theme"), "{screen}");
    }

    #[test]
    fn shortcuts_bar_hides_when_disabled() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.show_status_shortcuts = false;

        let screen = render_text(100, 24, &mut app);

        assert!(!screen.contains("Explorer"), "{screen}");
        assert!(!screen.contains("Theme"), "{screen}");
        // 右侧字段不受影响。
        assert!(screen.contains("tokens"), "{screen}");
    }

    #[test]
    fn git_branch_section_hides_when_disabled() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.git_branch = "feat/demo".to_string();

        let visible = render_text(100, 24, &mut app);
        assert!(visible.contains("⎇ feat/demo"), "{visible}");

        app.show_status_git = false;
        let hidden = render_text(100, 24, &mut app);
        assert!(!hidden.contains("feat/demo"), "{hidden}");
        // 其余段不受影响。
        assert!(hidden.contains("tokens"), "{hidden}");
    }

    #[test]
    fn tokens_section_hides_when_disabled() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.session_start = Some(std::time::Instant::now());

        let visible = render_text(100, 24, &mut app);
        assert!(visible.contains("tokens"), "{visible}");

        app.show_status_tokens = false;
        let hidden = render_text(100, 24, &mut app);
        assert!(!hidden.contains("tokens"), "{hidden}");
        // 耗时与 tokens 同段：一并隐藏；快捷键栏不受影响。
        assert!(!hidden.contains("·"), "{hidden}");
        assert!(hidden.contains("Explorer"), "{hidden}");
    }

    #[test]
    fn both_right_sections_hidden_leaves_no_trailing_padding_glitch() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.show_status_tokens = false;

        let screen = render_text(100, 24, &mut app);

        // 右侧整段留空：行内只剩左侧内容（末段是快捷键栏），没有悬空的
        // tokens/耗时残段；状态点仍在（交互反馈段不可关）。
        let last_row = screen.lines().last().unwrap();
        assert!(last_row.contains("READY"), "{last_row}");
        assert!(last_row.trim_end().ends_with("Paste"), "{last_row}");
        assert!(!last_row.contains("tokens"), "{last_row}");
    }
}

/// 旁路视图：聊天区渲染 side_entries 而非主转录（输入框标题标明「旁路问答」）。
#[cfg(test)]
mod side_view_render_tests {
    use super::super::render;
    use crate::tui::state::{App, ChatEntry, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn flat(screen: &str) -> String {
        screen.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn side_view_shows_side_transcript_and_the_side_input_title() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries
            .push(ChatEntry::System("主线消息不应出现".into()));
        app.side_entries
            .push(ChatEntry::System("旁路回答内容".into()));
        app.side_view = true;

        let screen = flat(&render_text(100, 24, &mut app));

        assert!(screen.contains("旁路回答内容"), "{screen}");
        assert!(screen.contains("旁路问答"), "{screen}");
        assert!(!screen.contains("主线消息不应出现"), "{screen}");
    }

    #[test]
    fn main_view_shows_the_main_transcript_only() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries.push(ChatEntry::System("主线消息".into()));
        app.side_entries.push(ChatEntry::System("旁路消息".into()));

        let screen = flat(&render_text(100, 24, &mut app));

        assert!(screen.contains("主线消息"), "{screen}");
        assert!(!screen.contains("旁路消息"), "{screen}");
    }
}

/// 系统消息的渲染：SGR 转义解析成样式、按换行分行。
///
/// 这两个都是 2026-11-28 在伪终端里跑真实 TUI 才暴露的老问题——转义码被
/// 当成普通字符逐格排版时，终端把它们吃掉不占宽度，其后的文字就凭空多出
/// 一段空隙；消息里的换行被当成空白，多行帮助糊成一行。
#[cfg(test)]
mod system_message_render_tests {
    use super::super::render;
    use crate::tui::state::{App, ChatEntry, SidebarMode};
    use ratatui::{backend::TestBackend, Terminal};

    fn render_text(width: u16, height: u16, app: &mut App) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|row| {
                (0..width)
                    .map(|col| buffer[(col, row)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// CJK 宽字符在 buffer 里每格占两列、逐格拼接时会插入空格；断言前去空白。
    fn flat(screen: &str) -> String {
        screen.chars().filter(|c| !c.is_whitespace()).collect()
    }

    #[test]
    fn ansi_codes_become_style_not_stray_cells() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries.push(ChatEntry::System(
            "自动驾驶: \x1b[33m关闭\x1b[0m（本轮链 0/10 轮）".into(),
        ));

        let screen = flat(&render_text(100, 20, &mut app));

        assert!(screen.contains("自动驾驶:关闭（本轮链0/10轮）"), "{screen}");
        assert!(
            !screen.contains("33m"),
            "转义码的字符不能出现在屏幕上：{screen}"
        );
        assert!(!screen.contains("[0m"), "{screen}");
    }

    #[test]
    fn multi_line_system_message_keeps_its_line_breaks() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries.push(ChatEntry::System(
            "\x1b[1m/btw — 旁路问答\x1b[0m\n  /btw discard   丢弃旁路会话".into(),
        ));

        let screen = render_text(100, 20, &mut app);
        let rows: Vec<String> = screen.lines().map(flat).collect();
        let first = rows
            .iter()
            .position(|row| row.contains("旁路问答"))
            .expect("首行");
        let second = rows
            .iter()
            .position(|row| row.contains("丢弃"))
            .expect("续行");

        assert_eq!(second, first + 1, "续行紧跟首行，各占一行：{screen}");
        // 首行带 ▌ 标记，续行用缩进挂在同一条消息下。
        assert!(rows[first].contains('▌'), "{}", rows[first]);
        assert!(!rows[second].contains('▌'), "{}", rows[second]);
        assert!(
            rows[second].contains("/btwdiscard丢弃旁路会话"),
            "{}",
            rows[second]
        );
    }

    #[test]
    fn words_keep_their_spaces_on_screen() {
        let mut app = App::new();
        app.sidebar_mode = SidebarMode::Hidden;
        app.entries.push(ChatEntry::User {
            content: "what does the budget gate do".to_string(),
            ts: "17:21".to_string(),
        });

        let screen = render_text(100, 20, &mut app);

        assert!(
            screen.contains("what does the budget gate do"),
            "词间空格必须保留：{screen}"
        );
    }
}
