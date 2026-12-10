//! TUI overlay panels (help, skill picker, file picker).
//!
//! Extracted from the monolithic `ui.rs` so each panel lives in its own
//! self-contained function with explicit dependencies. The main render
//! path dispatches to these based on `app.<panel>.active` flags; here we
//! only draw when the caller has already decided the panel is visible.
//!
//! All three panels share the same call signature `fn(&mut Frame, &App)`
//! so the dispatch site stays uniform.

use crate::tui::state::App;
use crate::tui::theme;
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem},
    Frame,
};

/// Render the help panel overlay (Ctrl+H). Two-column list of slash
/// commands + keybindings with scroll support. The hot help list is
/// hard-coded so it stays in sync with the agent's real command surface
/// (any drift would surface as a missing command, not a wrong one).
pub fn render_help_panel(f: &mut Frame, app: &App) {
    let area = f.area();
    let popup_w = (area.width as usize).clamp(50, 100) as u16;
    let popup_h = (area.height as usize).clamp(12, 30) as u16;
    let x = (area.width.saturating_sub(popup_w)) / 2;
    let y = (area.height.saturating_sub(popup_h)) / 3;
    let popup = Rect::new(x, y, popup_w, popup_h);

    f.render_widget(Clear, popup);

    let help_lines = vec![
        (
            "/mode [build|plan|auto|yolo]",
            "切换沙箱/审批模式 (Shift+Tab 循环)",
        ),
        (
            "/sidebar [full|compact|hidden|toggle]",
            "设置侧边栏状态 (Ctrl+B 直接显示/隐藏)",
        ),
        ("/agent [名称]", "切换内置代理身份"),
        ("/effort [low|med|high]", "设置推理强度"),
        ("/model [名称|auto]", "切换模型 (/model auto 启用自动路由)"),
        (
            "/route [auto|off|status]",
            "模型自动路由 (按任务类型选模型)",
        ),
        ("/skill [名称] [参数]", "调用技能 (^K: 选择器)"),
        ("/plan [任务] / exit", "进入/退出规划模式"),
        ("/loop [任务] max N / stop", "循环执行任务 (最多100轮)"),
        ("/app", "显示移动端同步地址+IP"),
        ("/usage", "显示 token 配额使用量"),
        ("/bg [任务] / list / drop N", "后台会话管理"),
        ("/distill [焦点]", "自动提炼工作流为技能"),
        ("/undo", "Git reset — 回滚上一个工具轮次"),
        ("/discard [路径]", "单文件回滚到 HEAD"),
        ("/diff /changes /log", "Git diff / 变更 / 日志"),
        ("/compact", "手动触发上下文压缩"),
        ("/recall [检索词]", "从压缩归档召回原始消息"),
        ("/cost", "显示 Token 使用统计"),
        ("/image <路径>", "读取图片 (base64 + 元数据)"),
        ("/plugin install|list|remove", "插件管理"),
        ("/webui / stop", "启动/停止 Web UI"),
        ("/sessions", "列出所有会话"),
        ("/resume <id>", "恢复之前的会话"),
        ("/clear", "清空聊天记录"),
        ("/help", "显示本面板 (^H)"),
        ("!<命令>", "执行本地 shell 命令"),
        ("^K", "打开技能选择器"),
        ("^O", "打开变更面板 (Diff/文件/日志)"),
        ("^C", "中断当前代理执行"),
        ("^T", "切换暗色/浅色主题"),
        ("↑↓ / PgUp/PgDn", "滚动聊天或导航列表"),
        ("Enter", "文件树: 展开/收起目录"),
    ];

    let scroll = app
        .help_panel
        .scroll
        .min(help_lines.len().saturating_sub(popup_h as usize - 3));

    let items: Vec<ListItem> = help_lines
        .iter()
        .skip(scroll)
        .take(popup_h as usize - 3)
        .map(|(cmd, desc)| {
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!(" {cmd:<26}"),
                    Style::default().fg(theme::role_assistant()),
                ),
                Span::styled(*desc, Style::default().fg(Color::White)),
            ]))
        })
        .collect();

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .title(Span::styled(
                " 帮助 (^H) — ↑↓ 滚动 · Esc/q 关闭 ",
                Style::default()
                    .fg(theme::brand())
                    .add_modifier(Modifier::BOLD),
            ))
            .title_alignment(ratatui::layout::Alignment::Center)
            .border_style(Style::default().fg(theme::brand())),
    );

    f.render_widget(list, popup);
}

/// Render the skill picker overlay (Ctrl+K). Shows loaded skills with their
/// name, argument hint, and short description; the selected row is
/// highlighted and prefixed with a `▸` arrow. Empty registry shows a
/// placeholder so the popup never blanks out.
pub fn render_skill_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    // Popup: centered, 50% width, max 60% height.
    let popup_w = (area.width as usize).clamp(40, 80) as u16;
    let popup_h = (area.height as usize).clamp(8, 24) as u16;
    let x = (area.width.saturating_sub(popup_w)) / 2;
    let y = (area.height.saturating_sub(popup_h)) / 3; // slightly above center
    let popup = Rect::new(x, y, popup_w, popup_h);

    // Clear the area behind the popup.
    f.render_widget(Clear, popup);

    let skills = &app.skill_picker.skills;
    let selected = app.skill_picker.selected;

    // Build list items.
    let items: Vec<ListItem> = if skills.is_empty() {
        vec![ListItem::new(Line::from(Span::styled(
            "  (未加载可调用技能)",
            Style::default().fg(theme::dim()),
        )))]
    } else {
        skills
            .iter()
            .enumerate()
            .map(|(i, skill)| {
                let prefix = if i == selected { "▸ " } else { "  " };
                let name = &skill.name;
                let desc = if skill.description.is_empty() {
                    ""
                } else {
                    &skill.description
                };
                let hint = skill.argument_hint.as_deref().unwrap_or("");
                let style = if i == selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(theme::role_assistant())
                } else {
                    Style::default().fg(Color::White)
                };
                let name_style = if i == selected {
                    style
                } else {
                    Style::default().fg(theme::role_assistant())
                };
                let hint_part = if hint.is_empty() {
                    String::new()
                } else {
                    format!(" [{hint}]")
                };
                let desc_part = if desc.is_empty() {
                    String::new()
                } else {
                    format!("  {}", desc.chars().take(40).collect::<String>())
                };
                ListItem::new(Line::from(vec![
                    Span::styled(prefix, style),
                    Span::styled(name.to_string(), name_style),
                    Span::styled(hint_part, Style::default().fg(crate::tui::theme::accent())),
                    Span::styled(desc_part, Style::default().fg(theme::dim())),
                ]))
            })
            .collect()
    };

    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(Span::styled(
                    " 技能选择 (↑↓ 选择 · Enter 调用 · Esc/q 关闭) ",
                    Style::default()
                        .fg(theme::brand())
                        .add_modifier(Modifier::BOLD),
                ))
                .title_alignment(ratatui::layout::Alignment::Center)
                .border_style(Style::default().fg(theme::brand())),
        )
        .highlight_style(
            Style::default()
                .bg(theme::role_assistant())
                .add_modifier(Modifier::BOLD),
        );

    f.render_widget(list, popup);
}

/// Render the file picker overlay (triggered by `@` or `#` in the input). Two
/// branches: empty query (placeholder) and non-empty (matches list with
/// the current selection highlighted). Centering is computed from the
/// frame area so the popup adapts to any terminal size.
pub fn render_file_picker(f: &mut Frame, app: &App) {
    let area = f.area();
    // Popup size: 60% width, 40% height, centered.
    let popup_width = (f32::from(area.width) * 0.6) as u16;
    let popup_height = (f32::from(area.height) * 0.4).min(15.0) as u16;
    let popup_x = (area.width.saturating_sub(popup_width)) / 2;
    let popup_y = (area.height.saturating_sub(popup_height)) / 2;
    let popup = Rect::new(popup_x, popup_y, popup_width.max(30), popup_height.max(5));

    f.render_widget(Clear, popup);

    let items: Vec<ListItem> = if app.file_picker.matches.is_empty() {
        if app.file_picker.query.is_empty() {
            vec![ListItem::new(Line::from(Span::styled(
                " 输入搜索文件… (Esc 取消)",
                Style::default().fg(theme::dim()),
            )))]
        } else {
            vec![ListItem::new(Line::from(Span::styled(
                " 无匹配文件",
                Style::default().fg(theme::err_fg()),
            )))]
        }
    } else {
        app.file_picker
            .matches
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let style = if i == app.file_picker.selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(theme::role_assistant())
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(Line::from(Span::styled(format!(" {path}"), style)))
            })
            .collect()
    };

    let list = List::new(items).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(Style::default().fg(theme::brand()))
            .title(Span::styled(
                format!(" @/# 文件查找 · {} ", app.file_picker.query),
                Style::default()
                    .fg(theme::brand())
                    .add_modifier(Modifier::BOLD),
            )),
    );

    f.render_widget(list, popup);
}
