//! 框架渲染：顶部标题栏 / 侧边栏 / 底部状态条。

use crate::tui::format::{fmt_duration, fmt_tokens, truncate_suffix};
use crate::tui::state::{file_icon, file_name, App, Mode, SidebarMode, TaskStatus, Theme};
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
    Frame,
};
use unicode_width::UnicodeWidthStr;

pub(super) fn render_title_bar(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let brand = " DTCloud ";
    let brand_w = UnicodeWidthStr::width(brand);

    // 项目名
    let project = if app.project_name.is_empty() {
        ""
    } else {
        &app.project_name
    };
    let project_display = if project.is_empty() {
        String::new()
    } else {
        format!("[{project}] ")
    };
    let project_w = UnicodeWidthStr::width(project_display.as_str());

    // 主题图标
    let theme_icon = app.theme.icon();
    let theme_w = UnicodeWidthStr::width(theme_icon);

    // 模式徽章 (带背景色块，视觉醒目)
    let (mode_text, mode_bg, mode_fg) = match app.mode {
        crate::tui::state::Mode::Plan => (" PLAN ", Color::Yellow, Color::Black),
        crate::tui::state::Mode::Build => (" BUILD ", Color::Green, Color::Black),
    };
    let mode_w = UnicodeWidthStr::width(mode_text);

    // YOLO 警告徽章 (仅 yolo 模式显示)
    let yolo_text = " ⚠YOLO ";
    let yolo_w = if app.yolo {
        UnicodeWidthStr::width(yolo_text)
    } else {
        0
    };

    // 右侧模型名 (截断保留尾部)
    let left_used = 4
        + brand_w
        + 1
        + project_w
        + 1
        + theme_w
        + 1
        + mode_w
        + if app.yolo { 1 + yolo_w } else { 0 };
    let model_cap = (area.width as usize).saturating_sub(left_used + 3).max(8);
    let model = truncate_suffix(&app.model_name, model_cap);
    let model_w = UnicodeWidthStr::width(model.as_str());

    let mut spans: Vec<Span> = Vec::new();

    // ── 侧边栏切换指示符 (列 0-3,鼠标点击触发 Ctrl+B 同效) ──
    // 视觉反馈当前模式:Full=亮品牌色 + [≡],收起/隐藏使用弱化符号。
    let (sidebar_glyph, sidebar_color) = match app.sidebar_mode {
        SidebarMode::Full => ("[≡] ", theme::brand()),
        SidebarMode::Compact => ("[-] ", theme::dim()),
        SidebarMode::Hidden => ("[ ] ", theme::dim()),
    };
    spans.push(Span::styled(
        sidebar_glyph,
        Style::default()
            .fg(sidebar_color)
            .add_modifier(Modifier::BOLD),
    ));

    // 品牌
    spans.push(Span::styled(
        brand,
        Style::default()
            .fg(theme::brand())
            .add_modifier(Modifier::BOLD),
    ));

    // 项目名
    if !project_display.is_empty() {
        spans.push(Span::styled(
            &project_display,
            Style::default()
                .fg(theme::sys_accent())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 主题图标 (可点击切换)
    spans.push(Span::styled(
        format!(" {theme_icon} "),
        Style::default().fg(theme::accent()),
    ));

    // 模式徽章
    spans.push(Span::styled(
        mode_text,
        Style::default()
            .fg(mode_fg)
            .bg(mode_bg)
            .add_modifier(Modifier::BOLD),
    ));

    // YOLO 警告
    if app.yolo {
        spans.push(Span::styled(
            yolo_text,
            Style::default()
                .fg(Color::Black)
                .bg(theme::err_fg())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 右侧填充 + 模型名
    let fill = (area.width as usize).saturating_sub(left_used + model_w + 1);
    spans.push(Span::styled(" ".repeat(fill), Style::default()));
    spans.push(Span::styled(
        model,
        Style::default().fg(theme::role_assistant()),
    ));
    spans.push(Span::raw(" "));

    let bg = if app.theme == Theme::Light {
        Color::White
    } else {
        Color::Black
    };
    let bar = Paragraph::new(Line::from(spans)).style(Style::default().bg(bg));
    f.render_widget(bar, area);
}

pub(super) fn render_sidebar(f: &mut Frame, app: &App, area: Rect) {
    let mut lines: Vec<Line> = Vec::new();
    let content_width = (area.width as usize).saturating_sub(2);

    let search_query = &app.file_search_query;
    let search_display = if search_query.is_empty() {
        " / 搜索文件".to_string()
    } else {
        format!(" / {search_query}")
    };
    let search_style = if app.file_explorer_focused {
        Style::default()
            .fg(Color::White)
            .bg(theme::surface2())
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(theme::dim())
    };
    lines.push(Line::from(Span::styled(
        truncate_suffix(&search_display, content_width),
        search_style,
    )));
    lines.push(Line::from(Span::styled(
        "─".repeat(content_width),
        Style::default().fg(theme::dim()),
    )));

    let entries = app.file_tree_entries();
    let footer_rows = if app.task_tree.is_empty() { 2 } else { 3 };
    // Block 标题会占用首个内容行，因此除搜索和分隔线外还需额外预留一行。
    let file_rows = (area.height as usize).saturating_sub(3 + footer_rows);

    if app.file_explorer_loading {
        let dots = ".".repeat((app.animation_frame as usize % 4) + 1);
        lines.push(Line::from(Span::styled(
            format!(" 加载中{dots}"),
            Style::default().fg(theme::accent()),
        )));
    } else if app.all_files.is_empty() {
        lines.push(Line::from(Span::styled(
            " 项目目录为空",
            Style::default().fg(theme::dim()),
        )));
    } else if entries.is_empty() {
        lines.push(Line::from(Span::styled(
            " 没有匹配的文件",
            Style::default().fg(theme::dim()),
        )));
    } else {
        let selected = app
            .file_explorer_selected
            .min(entries.len().saturating_sub(1));
        let start = selected.saturating_add(1).saturating_sub(file_rows);
        let end = (start + file_rows).min(entries.len());

        for (index, (depth, _, path, is_dir, is_expanded)) in
            entries.iter().enumerate().take(end).skip(start)
        {
            let selected_row = index == selected && app.file_explorer_focused;
            let indent = "  ".repeat(*depth);
            let marker = if *is_dir {
                if *is_expanded {
                    "▾"
                } else {
                    "▸"
                }
            } else {
                " "
            };
            let icon = if *is_dir { "□" } else { file_icon(path) };
            let row = format!(" {indent}{marker} {icon} {}", file_name(path));
            let style = if selected_row {
                Style::default()
                    .fg(Color::White)
                    .bg(theme::surface2())
                    .add_modifier(Modifier::BOLD)
            } else if *is_dir {
                Style::default().fg(theme::accent())
            } else {
                Style::default().fg(theme::sidebar_fg())
            };
            lines.push(Line::from(Span::styled(
                truncate_suffix(&row, content_width),
                style,
            )));
        }
    }

    while lines.len() < (area.height as usize).saturating_sub(1 + footer_rows) {
        lines.push(Line::from(""));
    }

    if !app.task_tree.is_empty() {
        let running = app
            .task_tree
            .values()
            .filter(|task| task.status == TaskStatus::Running)
            .count();
        lines.push(Line::from(Span::styled(
            format!(" 任务  {} 进行中 · {} 总计", running, app.task_tree.len()),
            Style::default().fg(theme::role_assistant()),
        )));
    }

    let footer_style = Style::default().fg(theme::dim());
    let footer = if app.file_explorer_focused {
        [" ↑↓ 选择 · Enter 添加", " Esc 返回"]
    } else {
        [" ⇧^E 聚焦 · 点击文件", " ^B 隐藏"]
    };
    lines.extend(
        footer
            .into_iter()
            .map(|text| Line::from(Span::styled(text, footer_style))),
    );

    let title = format!(" 资源管理器  {} ", entries.len());
    let sidebar = Paragraph::new(lines).block(
        Block::default()
            .title(Span::styled(
                title,
                Style::default()
                    .fg(theme::accent())
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(theme::dim())),
    );
    f.render_widget(sidebar, area);
}

pub(super) fn render_bottom_bar(f: &mut Frame, app: &App, area: Rect) {
    f.render_widget(Clear, area);

    let sep = Style::default().fg(theme::dim());
    let pipe = Span::styled(" │ ", sep);

    let mut left: Vec<Span> = Vec::new();
    left.push(Span::raw(" "));

    // 状态指示器
    let (status_color, status_dot, turn_label) = match app.turn_status {
        Some(dtcloud_code_core::agent::TurnStatus::Queued) => (Color::Cyan, "●", "QUEUED"),
        Some(dtcloud_code_core::agent::TurnStatus::Running) => (Color::Yellow, "●", "RUNNING"),
        Some(dtcloud_code_core::agent::TurnStatus::Waiting) => (Color::Magenta, "●", "WAITING"),
        Some(dtcloud_code_core::agent::TurnStatus::Failed) => (Color::Red, "●", "FAILED"),
        Some(dtcloud_code_core::agent::TurnStatus::Cancelled) => {
            (Color::DarkGray, "●", "CANCELLED")
        }
        Some(dtcloud_code_core::agent::TurnStatus::Completed) => (Color::Green, "●", "COMPLETED"),
        None => {
            let (color, dot) = app.status_state.color();
            (color, dot, "READY")
        }
    };
    left.push(Span::styled(
        format!(" {status_dot} {turn_label} "),
        Style::default()
            .fg(status_color)
            .add_modifier(Modifier::BOLD),
    ));

    // 模式
    let (mode_label, mode_color) = match app.mode {
        Mode::Plan => ("PLAN", theme::warn_fg()),
        Mode::Build => ("BUILD", theme::role_user()),
    };
    left.push(Span::styled(
        mode_label,
        Style::default().fg(mode_color).add_modifier(Modifier::BOLD),
    ));

    // Git 分支（[ui].status_git 可关；分支为空 = 非工作树，本就不显示）
    if app.show_status_git && !app.git_branch.is_empty() {
        left.push(pipe.clone());
        left.push(Span::styled(
            format!("⎇ {}", app.git_branch),
            Style::default().fg(theme::sys_accent()),
        ));
    }

    // 聊天区上翻提示：Home/End 已能跳转，但视口离开底部时此前没有任何反馈，
    // 流式输出期间容易被误认为卡住。回到尾部（End 或滚到底）后自然消失。
    if app.chat_scroll > 0 {
        left.push(pipe.clone());
        left.push(Span::styled(
            "↑ 已上翻 · End 回底",
            Style::default()
                .fg(theme::warn_fg())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 自动驾驶激活标记（/autopilot）：让「轮次会自动接续 + 自动 push」这件事
    // 常驻可见，避免后台轮次悄悄烧 token。
    if app.autopilot {
        left.push(pipe.clone());
        left.push(Span::styled(
            "♾ 自动驾驶",
            Style::default()
                .fg(theme::sys_accent())
                .add_modifier(Modifier::BOLD),
        ));
    }

    // 旁路视图标记（/btw）：与主转录区分，提示当前输入走向旁路会话。
    if app.side_view {
        left.push(pipe.clone());
        left.push(Span::styled(
            "旁路问答 · Ctrl+/ 回主线",
            Style::default().fg(theme::sys_accent()),
        ));
    }

    let dim_hint = Style::default().fg(theme::dim());

    // ── 快捷键栏 (VS Code 风格) ──
    // [ui].status_shortcuts = false 时整段隐藏（给分支名 / 长路径腾空间）。
    if app.show_status_shortcuts {
        let shortcuts = [
            ("Tab", "Mode"),
            ("^B", "Explorer"),
            ("^J", "Panel"),
            ("^O", "Changes"),
            ("^H", "Help"),
            ("^T", "Theme"),
            ("^V", "Paste"),
        ];
        let key_style = Style::default()
            .fg(theme::dim())
            .add_modifier(Modifier::BOLD);

        left.push(pipe.clone());
        for (i, (key, label)) in shortcuts.iter().enumerate() {
            if i > 0 {
                left.push(Span::styled(" ", dim_hint));
            }
            left.push(Span::styled(*key, key_style));
            left.push(Span::styled(format!(" {label}"), dim_hint));
        }
    }

    // 右侧: tokens + 耗时（[ui].status_tokens 可关；两段皆关 → 右侧留空）
    let mut right_parts: Vec<String> = Vec::new();
    if app.show_status_tokens {
        right_parts.push(format!("tokens {}", fmt_tokens(app.tokens_used)));
        if let Some(start) = app.session_start {
            right_parts.push(fmt_duration(start.elapsed()));
        }
    }
    let right_text = right_parts.join(" · ");
    let right_w = if right_text.is_empty() {
        0
    } else {
        UnicodeWidthStr::width(right_text.as_str()) + 2
    };
    let left_w: usize = left
        .iter()
        .map(|s| UnicodeWidthStr::width(&*s.content))
        .sum();
    let fill = (area.width as usize).saturating_sub(left_w + right_w);

    left.push(Span::styled(" ".repeat(fill), dim_hint));
    if !right_text.is_empty() {
        left.push(Span::styled(format!(" {right_text} "), dim_hint));
    }

    let bg = if app.theme == Theme::Light {
        Color::White
    } else {
        Color::Black
    };
    let bar = Paragraph::new(Line::from(left)).style(Style::default().bg(bg));
    f.render_widget(bar, area);
}
