//! TUI application: key handling, event loop, and agent integration.

use crate::tui::event::{self, Event};
use crate::tui::state::{App, ChatEntry, ChangesView, Mode};
use crate::tui::ui;
use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::Arc;
use tokio::sync::mpsc;

impl App {
    /// Handle a key event. Returns `Some(input)` when the user submits a message.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        // File picker takes priority.
        if self.file_picker.active {
            return self.handle_picker_key(key);
        }

        match key.code {
            KeyCode::Enter => {
                let input = self.input.trim().to_string();
                if !input.is_empty() {
                    self.entries.push(ChatEntry::User(input.clone()));
                    self.input.clear();
                    self.cursor_pos = 0;
                    return Some(input);
                }
                None
            }
            KeyCode::Char(c) => {
                if c == '@' {
                    self.input.insert(self.cursor_pos, c);
                    self.cursor_pos += c.len_utf8();
                    self.file_picker.active = true;
                    self.file_picker.query.clear();
                    self.file_picker.matches.clear();
                    self.file_picker.selected = 0;
                    // Anchor = the byte offset OF the '@' itself, so the
                    // splice range is [anchor, cursor_pos) and covers
                    // exactly '@<query>'. Cursor_pos is already past '@'.
                    self.picker_anchor = Some(self.cursor_pos - c.len_utf8());
                    self.file_picker.refresh(&self.all_files);
                    return None;
                }
                // cursor_pos is a BYTE index (String's native unit); advance
                // by the char's byte length so multibyte chars (中文/emoji)
                // don't desync it and panic on the next insert/remove.
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += c.len_utf8();
                None
            }
            KeyCode::Backspace => {
                if self.cursor_pos > 0 {
                    // Delete the whole char (1-4 bytes) before the cursor.
                    let prev_len = self.input[..self.cursor_pos]
                        .chars()
                        .next_back()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos -= prev_len;
                    self.input.remove(self.cursor_pos);
                }
                None
            }
            KeyCode::Delete => {
                if self.cursor_pos < self.input.len() {
                    self.input.remove(self.cursor_pos);
                }
                None
            }
            KeyCode::Left => {
                if self.cursor_pos > 0 {
                    // Move back one char (not one byte).
                    let prev_len = self.input[..self.cursor_pos]
                        .chars()
                        .next_back()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos -= prev_len;
                }
                None
            }
            KeyCode::Right => {
                if self.cursor_pos < self.input.len() {
                    // Move forward one char (not one byte).
                    let next_len = self.input[self.cursor_pos..]
                        .chars()
                        .next()
                        .map(|c| c.len_utf8())
                        .unwrap_or(0);
                    self.cursor_pos += next_len;
                }
                None
            }
            KeyCode::Home => {
                self.cursor_pos = 0;
                None
            }
            KeyCode::End => {
                self.cursor_pos = self.input.len();
                None
            }
            KeyCode::Tab => {
                self.mode = match self.mode {
                    Mode::Plan => Mode::Build,
                    Mode::Build => Mode::Plan,
                };
                self.entries
                    .push(ChatEntry::System(format!("Switched to {} mode", self.mode)));
                None
            }
            KeyCode::Esc => {
                self.should_quit = true;
                None
            }
            _ => None,
        }
    }

    /// Handle keys while the @ file picker is active.
    fn handle_picker_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Char(c) => {
                // Typing while the picker is active extends the query and
                // (because the user is implicitly still inside the '@<query>'
                // span) also appends into the input buffer at the cursor so
                // the visual state stays consistent.
                self.file_picker.query.push(c);
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += c.len_utf8();
                self.file_picker.refresh(&self.all_files);
                None
            }
            KeyCode::Backspace => {
                if self.file_picker.query.is_empty() {
                    // Backspace on empty query closes the picker and
                    // strips the trailing '@' from input.
                    self.exit_picker_strip_query();
                } else {
                    self.file_picker.query.pop();
                    if self.cursor_pos > 0 {
                        let prev_len = self.input[..self.cursor_pos]
                            .chars()
                            .next_back()
                            .map(|c| c.len_utf8())
                            .unwrap_or(0);
                        self.cursor_pos -= prev_len;
                        self.input.remove(self.cursor_pos);
                    }
                    self.file_picker.refresh(&self.all_files);
                }
                None
            }
            KeyCode::Up => {
                if self.file_picker.selected > 0 {
                    self.file_picker.selected -= 1;
                }
                None
            }
            KeyCode::Down => {
                if self.file_picker.selected + 1 < self.file_picker.matches.len() {
                    self.file_picker.selected += 1;
                }
                None
            }
            KeyCode::Enter | KeyCode::Tab => {
                if let Some(path) = self.file_picker.selected_path() {
                    let ref_text = format!("{{{path}}}");
                    self.splice_picker_with_replacement(&ref_text);
                } else {
                    self.exit_picker_strip_query();
                }
                None
            }
            KeyCode::Esc => {
                self.exit_picker_strip_query();
                None
            }
            _ => None,
        }
    }

    /// Strip the '@<query>' span (anchor..cursor_pos) from input and exit
    /// the picker. Used by Esc and by Backspace-on-empty-query.
    fn exit_picker_strip_query(&mut self) {
        if let Some(anchor) = self.picker_anchor.take() {
            if self.cursor_pos > anchor {
                self.input.replace_range(anchor..self.cursor_pos, "");
            }
            self.cursor_pos = anchor;
        }
        self.file_picker.active = false;
        self.file_picker.query.clear();
        self.file_picker.matches.clear();
        self.file_picker.selected = 0;
    }

    /// Replace the '@<query>' span (anchor..cursor_pos) with `replacement`,
    /// place the cursor right after the replacement, and exit the picker.
    /// Used by Enter/Tab when the user picked a file.
    fn splice_picker_with_replacement(&mut self, replacement: &str) {
        if let Some(anchor) = self.picker_anchor.take() {
            if self.cursor_pos > anchor {
                self.input
                    .replace_range(anchor..self.cursor_pos, replacement);
            } else {
                self.input.insert_str(anchor, replacement);
            }
            self.cursor_pos = anchor + replacement.len();
        } else {
            // Fallback (anchor missing — should not happen in normal flow):
            // insert at cursor.
            self.input.insert_str(self.cursor_pos, replacement);
            self.cursor_pos += replacement.len();
        }
        self.file_picker.active = false;
        self.file_picker.query.clear();
        self.file_picker.matches.clear();
        self.file_picker.selected = 0;
    }
}

/// Run the TUI chat loop.
#[allow(clippy::too_many_arguments)]
pub async fn run_tui(
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    agent_config: dtcloud_code_core::agent::AgentConfig,
    permission_gate: Option<dtcloud_code_core::agent::PermissionGate>,
    sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>>,
    network_sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>>,
    config: dtcloud_code_config::Config,
    yolo: bool,
    resume: Option<String>,
) -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    crossterm::execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    app.load_project_files();

    let (tx, mut rx) = mpsc::unbounded_channel();
    let _handle = event::spawn_event_loop(tx);

    // Pre-compute the read-only tool registry and capture the base system prompt
    // for Plan/Build mode switching. In Plan mode write-capable tools
    // (write_file / edit_file / move_file / bash) are hidden from the agent's
    // registry entirely so the model cannot even see them; in Build mode the
    // full registry (the original `registry` Arc) is used.
    let base_system_prompt = agent_config.system_prompt.clone();
    let plan_registry =
        Arc::new(registry.excluding(&["write_file", "edit_file", "move_file", "bash"]));

    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);

    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate(gate);
    }
    agent = agent.with_sandbox(sandbox);
    agent = agent.with_network_sandbox(network_sandbox);
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());

    {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        agent = agent.with_git_workflow(std::sync::Arc::new(
            dtcloud_code_core::git_workflow::GitWorkflow::open(&cwd),
        ));
    }

    // Resume a prior session: load its messages from SQLite into the agent's
    // session. A missing id loads zero messages (fresh-session semantics).
    if let Some(id) = &resume {
        match agent.resume_from(id) {
            Ok(n) if n > 0 => {
                app.entries.push(ChatEntry::System(format!(
                    "已恢复 session {id}（{n} 条历史消息）"
                )));
            }
            Ok(_) => {
                app.entries.push(ChatEntry::System(format!(
                    "session {id} 无历史消息，启动新会话"
                )));
            }
            Err(e) => {
                app.entries.push(ChatEntry::System(format!(
                    "警告: 加载 session {id} 失败 ({e})"
                )));
            }
        }
    }

    // Runtime sandbox state (mirrors chat REPL): `/add-dir` appends writable
    // roots, `/mode` hot-switches the preset. Both interact — switching mode
    // must rebuild the sandbox with the accumulated extras.
    let mut extra_dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut current_sandbox_mode = dtcloud_code_permission::SandboxMode::default();

    loop {
        terminal.draw(|f| ui::render(f, &app))?;

        if let Some(ev) = rx.recv().await {
            match ev {
                Event::Key(key) => {
                    if key.modifiers.contains(KeyModifiers::CONTROL) {
                        match key.code {
                            KeyCode::Char('c' | 'd') => {
                                app.should_quit = true;
                            }
                            KeyCode::Char('o') => {
                                let opening = !app.show_changes;
                                app.show_changes = opening;
                                if opening {
                                    // Refresh the diff so the panel reflects the
                                    // current working tree, not a stale snapshot.
                                    app.diff_scroll = 0;
                                    app.diff_text = agent
                                        .git_workflow
                                        .as_ref()
                                        .map(|wf| wf.diff())
                                        .unwrap_or_default();
                                }
                            }
                            KeyCode::Char('v') => {
                                if let Some(image_path) = try_paste_clipboard_image() {
                                    app.entries.push(ChatEntry::System(format!(
                                        "[image pasted: {image_path}]"
                                    )));
                                    app.input =
                                        format!("read_image {{\"path\": \"{image_path}\"}}");
                                    app.cursor_pos = app.input.len();
                                }
                            }
                            _ => {}
                        }
                    }

                    if app.should_quit {
                        break;
                    }

                    // While the changes panel is open, navigation keys drive
                    // the panel (scroll / switch view / close) and are NOT
                    // forwarded to the chat input or the agent turn.
                    if app.show_changes {
                        let panel_consumed = match key.code {
                            KeyCode::Up => {
                                app.diff_scroll = app.diff_scroll.saturating_sub(1);
                                true
                            }
                            KeyCode::Down => {
                                app.diff_scroll = app.diff_scroll.saturating_add(1);
                                true
                            }
                            KeyCode::PageUp => {
                                app.diff_scroll = app.diff_scroll.saturating_sub(10);
                                true
                            }
                            KeyCode::PageDown => {
                                app.diff_scroll = app.diff_scroll.saturating_add(10);
                                true
                            }
                            KeyCode::Home => {
                                app.diff_scroll = 0;
                                true
                            }
                            KeyCode::End => {
                                app.diff_scroll = app.diff_text.lines().count();
                                true
                            }
                            KeyCode::Tab => {
                                // Toggle Diff <-> Log. Re-fetch the diff when
                                // entering Diff view so it stays fresh.
                                app.changes_view = match app.changes_view {
                                    ChangesView::Diff => ChangesView::Log,
                                    ChangesView::Log => {
                                        app.diff_text = agent
                                            .git_workflow
                                            .as_ref()
                                            .map(|wf| wf.diff())
                                            .unwrap_or_default();
                                        ChangesView::Diff
                                    }
                                };
                                app.diff_scroll = 0;
                                true
                            }
                            KeyCode::Esc => {
                                app.show_changes = false;
                                true
                            }
                            KeyCode::Char('q') | KeyCode::Char('Q') => {
                                app.show_changes = false;
                                true
                            }
                            _ => false,
                        };
                        if panel_consumed {
                            let _ = terminal.draw(|f| ui::render(f, &app))?;
                            continue;
                        }
                    }

                    if let Some(user_input) = app.handle_key(key) {
                        if app.should_quit {
                            break;
                        }

                        // `/mode` — runtime hot-switch of sandbox+approval.
                        // Handled before the generic slash block because (a) it
                        // takes an argument and (b) it rebuilds Gate+Sandbox via
                        // the permission crate directly (the build_* helpers in
                        // commands/mod.rs are private).
                        if user_input == "/mode" || user_input.starts_with("/mode ") {
                            let args = user_input.strip_prefix("/mode").unwrap_or("").trim();
                            match dtcloud_code_permission::parse_mode_command(args) {
                                Ok(Some(preset)) => {
                                    current_sandbox_mode = preset.sandbox;
                                    let gate = build_gate(&config, yolo, preset);
                                    let sb = crate::commands::build_sandbox_with_extras(
                                        &config,
                                        preset.sandbox,
                                        &extra_dirs,
                                    );
                                    let net = build_network_sandbox(&config, preset.sandbox);
                                    agent.set_permission_gate(gate);
                                    agent.set_sandbox(sb);
                                    agent.set_network_sandbox(net);
                                    app.entries.push(ChatEntry::System(format!(
                                        "模式已切换 → {}",
                                        preset.label()
                                    )));
                                }
                                Ok(None) => {
                                    app.entries.push(ChatEntry::System(
                                        dtcloud_code_permission::ModePreset::help_text(),
                                    ));
                                }
                                Err(msg) => {
                                    app.entries.push(ChatEntry::System(msg));
                                }
                            }
                            continue;
                        }

                        // `/add-dir <path>` — runtime add of a writable dir.
                        // Mirrors the chat REPL handler; canonicalise + dedupe
                        // + rebuild sandbox with current preset preserved.
                        if user_input == "/add-dir" || user_input.starts_with("/add-dir ") {
                            let args = user_input.strip_prefix("/add-dir").unwrap_or("").trim();
                            if args.is_empty() {
                                let mut msg = String::from("额外可写目录:");
                                if extra_dirs.is_empty() {
                                    msg.push_str("\n  (无)");
                                } else {
                                    for p in &extra_dirs {
                                        msg.push_str(&format!("\n  - {}", p.display()));
                                    }
                                }
                                msg.push_str("\n用法: /add-dir <path>");
                                app.entries.push(ChatEntry::System(msg));
                            } else {
                                let candidate = std::path::PathBuf::from(args);
                                if !candidate.exists() {
                                    app.entries.push(ChatEntry::System(format!(
                                        "路径不存在: {args}"
                                    )));
                                } else if !candidate.is_dir() {
                                    app.entries.push(ChatEntry::System(format!(
                                        "不是目录: {args}"
                                    )));
                                } else {
                                    match candidate.canonicalize() {
                                        Ok(canonical) => {
                                            if extra_dirs.contains(&canonical) {
                                                app.entries.push(ChatEntry::System(format!(
                                                    "已在额外目录列表中: {}",
                                                    canonical.display()
                                                )));
                                            } else {
                                                extra_dirs.push(canonical.clone());
                                                let sb =
                                                    crate::commands::build_sandbox_with_extras(
                                                        &config,
                                                        current_sandbox_mode,
                                                        &extra_dirs,
                                                    );
                                                agent.set_sandbox(sb);
                                                app.entries.push(ChatEntry::System(format!(
                                                    "已添加额外可写目录 → {} ({} 个额外目录)",
                                                    canonical.display(),
                                                    extra_dirs.len()
                                                )));
                                            }
                                        }
                                        Err(e) => {
                                            app.entries.push(ChatEntry::System(format!(
                                                "canonicalize 失败: {e}"
                                            )));
                                        }
                                    }
                                }
                            }
                            continue;
                        }

                        // `/model [name]` — runtime per-request model override
                        // (no restart, no provider rebuild). Mirrors the chat
                        // REPL handler; the chosen model must be served by the
                        // same endpoint, so we surface `provider_entry.models`
                        // as the known-siblings menu.
                        if user_input == "/model" || user_input.starts_with("/model ") {
                            let args = user_input.strip_prefix("/model").unwrap_or("").trim();
                            let provider_entry = config
                                .providers
                                .iter()
                                .find(|p| p.name == config.default_model)
                                .or_else(|| config.providers.first());
                            if args.is_empty() {
                                let current = agent.model_override().map(str::to_string);
                                let default = provider.name();
                                let mut msg = String::from("/models:");
                                match current {
                                    Some(m) => msg.push_str(&format!(
                                        "\n  当前: {m}  (provider 默认: {default})"
                                    )),
                                    None => msg.push_str(&format!(
                                        "\n  当前: {default}  (provider 默认)"
                                    )),
                                }
                                match provider_entry {
                                    Some(e) if !e.models.is_empty() => {
                                        msg.push_str("\n  可选:");
                                        for m in &e.models {
                                            msg.push_str(&format!("\n    - {m}"));
                                        }
                                    }
                                    _ => msg.push_str(
                                        "\n  可选: (provider 未声明 models 列表;可手动 /model <name>)",
                                    ),
                                }
                                msg.push_str("\n用法: /model <name>  |  /model default  (恢复默认)");
                                app.entries.push(ChatEntry::System(msg));
                            } else if args == "default" || args == "reset" {
                                agent.set_model_override(None);
                                app.entries.push(ChatEntry::System(format!(
                                    "模型已恢复为 provider 默认: {}",
                                    provider.name()
                                )));
                            } else {
                                agent.set_model_override(Some(args.to_string()));
                                app.entries.push(ChatEntry::System(format!(
                                    "模型已切换 → {args}  (provider: {})",
                                    provider.name()
                                )));
                            }
                            continue;
                        }

                        if user_input.starts_with('/')
                            && matches!(user_input.as_str(), "/undo" | "/diff" | "/changes")
                        {
                            let handled = match user_input.as_str() {
                                "/undo" => agent
                                    .git_workflow
                                    .as_ref()
                                    .and_then(|wf| wf.undo())
                                    .unwrap_or_else(|| {
                                        "Nothing to undo (already at repo root).".to_string()
                                    }),
                                "/diff" => {
                                    let d = agent
                                        .git_workflow
                                        .as_ref()
                                        .map(|wf| wf.diff())
                                        .unwrap_or_default();
                                    if d.trim().is_empty() {
                                        "Working tree clean — no diff vs HEAD.".to_string()
                                    } else {
                                        d
                                    }
                                }
                                "/changes" => {
                                    let log = agent
                                        .git_workflow
                                        .as_ref()
                                        .map(|wf| wf.log(20))
                                        .unwrap_or_default();
                                    if log.is_empty() {
                                        "No auto-commits yet.".to_string()
                                    } else {
                                        log.iter()
                                            .map(|e| format!("{} {}", e.sha, e.subject))
                                            .collect::<Vec<_>>()
                                            .join("\n")
                                    }
                                }
                                _ => unreachable!(),
                            };
                            app.entries.push(ChatEntry::System(handled));
                            continue;
                        }

                        // Read-only / no-arg meta slash commands mirrored from
                        // the chat REPL. Each pushes a System entry and
                        // continues without invoking the agent.
                        match user_input.as_str() {
                            "/cost" => {
                                let (prompt, completion) = agent.token_usage();
                                app.entries.push(ChatEntry::System(format!(
                                    "累计 Token 使用:\n  输入 (prompt):     {prompt}\n  输出 (completion): {completion}\n  总计:              {}",
                                    prompt + completion
                                )));
                                continue;
                            }
                            "/context" => {
                                let (msgs, tokens) = agent.context_stats();
                                app.entries.push(ChatEntry::System(format!(
                                    "上下文占用:\n  消息数:   {msgs}\n  估算 token: {tokens} (按 ~4 字符/token 粗估)"
                                )));
                                continue;
                            }
                            "/compact" => {
                                app.entries
                                    .push(ChatEntry::System("正在压缩上下文...".to_string()));
                                match agent.compact_session().await {
                                    Ok(0) => app.entries.push(ChatEntry::System(
                                        "没有可压缩的消息（消息太少或已是摘要）。".to_string(),
                                    )),
                                    Ok(folded) => {
                                        let (msgs, tokens) = agent.context_stats();
                                        app.entries.push(ChatEntry::System(format!(
                                            "已压缩 {folded} 条消息。当前: {msgs} 消息 / ~{tokens} tokens"
                                        )));
                                    }
                                    Err(e) => app
                                        .entries
                                        .push(ChatEntry::System(format!("压缩失败: {e}"))),
                                }
                                continue;
                            }
                            "/clear" => {
                                agent.clear_session();
                                app.entries.push(ChatEntry::System("对话已清除。".to_string()));
                                continue;
                            }
                            "/sessions" => {
                                let sessions =
                                    dtcloud_code_core::session_store::list_sessions();
                                let msg = if sessions.is_empty() {
                                    "暂无保存的会话。".to_string()
                                } else {
                                    let mut s = format!(
                                        "保存的会话 ({} 个，最新在前):\n",
                                        sessions.len()
                                    );
                                    for sess in &sessions {
                                        s.push_str(&format!(
                                            "  {}  [{:>3} 条]  {}\n",
                                            sess.id,
                                            sess.message_count,
                                            if sess.preview.is_empty() {
                                                "(无预览)"
                                            } else {
                                                &sess.preview
                                            }
                                        ));
                                    }
                                    s.push_str("\n用 /resume <id> 恢复某会话到当前对话。");
                                    s
                                };
                                app.entries.push(ChatEntry::System(msg));
                                continue;
                            }
                            "/help" => {
                                app.entries.push(ChatEntry::System(
                                    "可用命令: /mode /model /add-dir /undo /diff /changes /cost /context /compact /clear /sessions /resume <id> /drop <id> /quit".to_string(),
                                ));
                                continue;
                            }
                            "/quit" | "/exit" | "/q" => {
                                app.should_quit = true;
                                continue;
                            }
                            _ => {}
                        }

                        // /resume <id> — hot-resume a session into the current agent.
                        if let Some(id) = user_input
                            .strip_prefix("/resume")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            match agent.resume_from(id) {
                                Ok(0) => app.entries.push(ChatEntry::System(format!(
                                    "session {id} 无历史消息（可能是新 id 或已删除）。"
                                ))),
                                Ok(n) => app.entries.push(ChatEntry::System(format!(
                                    "已恢复 session {id}（{n} 条历史消息），后续对话追加到该 session。"
                                ))),
                                Err(e) => app
                                    .entries
                                    .push(ChatEntry::System(format!("加载 session {id} 失败: {e}"))),
                            }
                            continue;
                        }

                        // /drop <id> — delete a persisted session (+archived cascade).
                        if let Some(id) = user_input
                            .strip_prefix("/drop")
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            match dtcloud_code_core::session_store::delete_session(id) {
                                Ok(()) => app
                                    .entries
                                    .push(ChatEntry::System(format!("已删除 session {id}。"))),
                                Err(e) => app
                                    .entries
                                    .push(ChatEntry::System(format!("删除 session {id} 失败: {e}"))),
                            }
                            continue;
                        }

                        let _ = terminal.draw(|f| ui::render(f, &app))?;

                        // Apply the current mode to the agent before running the turn:
                        // Plan mode hides write tools from the registry and augments the
                        // system prompt with a read-only constraint; Build mode restores
                        // the full registry and the original system prompt.
                        let plan_mode = app.mode.denies_writes();
                        if plan_mode {
                            agent.set_tool_registry(Arc::clone(&plan_registry));
                            agent.set_system_prompt(format!(
                                "{base_system_prompt}\n\n\
                                 NOTE: You are in PLAN mode — read-only. Write-capable tools \
                                 (write_file, edit_file, move_file, bash) are not available. \
                                 Do not attempt to create, modify, or delete files. Investigate \
                                 using the read-only tools and report findings only."
                            ));
                            app.entries.push(ChatEntry::System(
                                "Plan mode: write tools hidden from the agent.".to_string(),
                            ));
                        } else {
                            agent.set_tool_registry(Arc::clone(&registry));
                            agent.set_system_prompt(base_system_prompt.clone());
                        }

                        match run_agent_turn(&mut agent, &user_input).await {
                            Ok(turn_result) => {
                                for entry in turn_result {
                                    app.entries.push(entry);
                                }
                            }
                            Err(e) => {
                                app.entries.push(ChatEntry::System(format!("Error: {e}")));
                            }
                        }

                        app.recent_changes = agent
                            .git_workflow
                            .as_ref()
                            .map(|wf| {
                                wf.log(20)
                                    .iter()
                                    .map(|e| format!("{} {}", e.sha, e.subject))
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                }
                Event::Resize(_, _) | Event::Mouse(_) => {}
            }
        }

        if app.should_quit {
            break;
        }
    }

    disable_raw_mode()?;
    crossterm::execute!(std::io::stdout(), LeaveAlternateScreen)?;

    Ok(())
}

/// Run a single agent turn and capture transcript entries.
async fn run_agent_turn(
    agent: &mut dtcloud_code_core::agent::Agent,
    input: &str,
) -> anyhow::Result<Vec<ChatEntry>> {
    // Mode-specific tool-registry and system-prompt are applied by the caller
    // before invoking this function; here we just drive one agent turn.
    let result = agent.run(input).await;
    let mut entries = Vec::new();

    match result {
        Ok(()) => {
            if let Some(msg) = agent
                .session()
                .messages()
                .iter()
                .rev()
                .find(|m| m.role == dtcloud_code_core::message::Role::Assistant)
            {
                entries.push(ChatEntry::Assistant(msg.content.clone()));
            }
        }
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            entries.push(ChatEntry::System("Cancelled.".to_string()));
        }
        Err(e) => {
            entries.push(ChatEntry::System(format!("Error: {e}")));
        }
    }

    Ok(entries)
}

/// Try to read an image from the system clipboard and save it.
fn try_paste_clipboard_image() -> Option<String> {
    let commands: &[(&str, &[&str])] = &[
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
        ("wl-paste", &["-t", "image/png"]),
        ("pbpaste", &[]),
    ];

    for (cmd, args) in commands {
        let output = std::process::Command::new(cmd).args(*args).output();
        if let Ok(output) = output {
            if output.status.success() && !output.stdout.is_empty() {
                let data = &output.stdout;
                if data.starts_with(b"\x89PNG")
                    || data.starts_with(b"\xff\xd8")
                    || data.starts_with(b"GIF8")
                {
                    if let Ok(path) =
                        dtcloud_code_tool_builtin::read_image::save_clipboard_image(data)
                    {
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

/// Build a permission gate for the given preset (TUI /mode hot-switch).
/// Mirrors `commands::build_permission_gate` but inline (that fn is private to
/// the commands module). `--yolo` / yolo preset short-circuit to None (no gate).
fn build_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
    preset: dtcloud_code_permission::ModePreset,
) -> Option<std::sync::Arc<dtcloud_code_core::agent::PermissionGate>> {
    if yolo
        || (preset.sandbox == dtcloud_code_permission::SandboxMode::DangerFullAccess
            && preset.approval == dtcloud_code_permission::ApprovalPolicy::Never)
    {
        return None;
    }
    // Dual-axis breakdown (Tier 5A): edit auto + command ask for OnRequest.
    let (mode, edit_mode, bash_mode) = dtcloud_code_permission::resolve_dual_modes(
        preset.approval,
        &config.permissions.edit_mode,
        &config.permissions.command_mode,
    );
    let policy = dtcloud_code_permission::policy_from_config_dual(
        mode,
        edit_mode,
        bash_mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    Some(std::sync::Arc::new(
        dtcloud_code_permission::Gate::new(policy, true).into_permission_gate(),
    ))
}

/// Build a network egress sandbox for the given preset (TUI /mode hot-switch).
fn build_network_sandbox(
    config: &dtcloud_code_config::Config,
    sandbox_mode: dtcloud_code_permission::SandboxMode,
) -> Option<std::sync::Arc<dyn dtcloud_code_core::network::NetworkSandbox>> {
    let nc = &config.network;
    let default_mode = dtcloud_code_permission::NetworkMode::for_sandbox_mode(sandbox_mode);
    let policy = dtcloud_code_permission::NetworkPolicy::from_config(
        &nc.mode,
        default_mode,
        &nc.allowed_schemes,
        &nc.allowed_hosts,
        &nc.denied_hosts,
    );
    Some(std::sync::Arc::new(policy))
}
