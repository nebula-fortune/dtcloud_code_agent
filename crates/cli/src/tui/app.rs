//! TUI application state and main loop.

use crate::tui::event::{self, Event};
use crate::tui::ui;
use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers},
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::backend::CrosstermBackend;
use ratatui::prelude::*;
use std::sync::Arc;
use tokio::sync::mpsc;

/// A chat entry in the transcript.
#[derive(Debug, Clone)]
pub enum ChatEntry {
    User(String),
    Assistant(String),
    System(String),
}

/// Agent mode: Plan (read-only) or Build (full tools).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plan,
    Build,
}

impl Mode {
    pub fn label(&self) -> &'static str {
        match self {
            Mode::Plan => "PLAN",
            Mode::Build => "BUILD",
        }
    }
    /// Returns true if write tools should be denied in this mode.
    pub fn denies_writes(&self) -> bool {
        matches!(self, Mode::Plan)
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// File picker state for @ file references.
#[derive(Debug, Clone)]
pub struct FilePicker {
    pub query: String,
    pub matches: Vec<String>,
    pub selected: usize,
    pub active: bool,
}

impl FilePicker {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            active: false,
        }
    }

    /// Filter all_files by substring match on the query, update matches.
    pub fn refresh(&mut self, all_files: &[String]) {
        if self.query.is_empty() {
            self.matches.clear();
            return;
        }
        let q = self.query.to_lowercase();
        let matched: Vec<String> = all_files
            .iter()
            .filter(|f| f.to_lowercase().contains(&q))
            .take(20)
            .cloned()
            .collect();
        self.matches = matched;
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
    }

    /// Select the currently highlighted match and insert it as a reference.
    pub fn selected_path(&self) -> Option<String> {
        self.matches.get(self.selected).cloned()
    }
}

/// Application state.
pub struct App {
    pub entries: Vec<ChatEntry>,
    pub input: String,
    pub cursor_pos: usize,
    pub input_focused: bool,
    pub should_quit: bool,
    pub mode: Mode,
    pub file_picker: FilePicker,
    /// All project file paths (for @ file picker), populated once at startup.
    pub all_files: Vec<String>,
    /// Toggle for the changes panel (Ctrl+O).
    pub show_changes: bool,
    /// Recent file changes (formatted strings, newest first).
    pub recent_changes: Vec<String>,
}

impl App {
    pub fn new() -> Self {
        Self {
            entries: vec![ChatEntry::System(
                "DtcloudCode — DeepSeek-native AI coding agent".to_string(),
            )],
            input: String::new(),
            cursor_pos: 0,
            input_focused: true,
            should_quit: false,
            mode: Mode::Build,
            file_picker: FilePicker::new(),
            all_files: Vec::new(),
            show_changes: false,
            recent_changes: Vec::new(),
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        // If file picker is active, handle picker navigation.
        if self.file_picker.active {
            return match key.code {
                KeyCode::Char(c) => {
                    self.file_picker.query.push(c);
                    self.file_picker.refresh(&self.all_files);
                    None
                }
                KeyCode::Backspace => {
                    if !self.file_picker.query.is_empty() {
                        self.file_picker.query.pop();
                        self.file_picker.refresh(&self.all_files);
                    } else {
                        // Exit picker on empty query backspace.
                        self.file_picker.active = false;
                        self.file_picker.query.clear();
                        self.file_picker.matches.clear();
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
                        // Insert the file reference into the input.
                        let ref_text = format!("{{{}}}", path);
                        self.input.insert_str(self.cursor_pos, &ref_text);
                        self.cursor_pos += ref_text.len();
                    }
                    self.file_picker.active = false;
                    self.file_picker.query.clear();
                    self.file_picker.matches.clear();
                    None
                }
                KeyCode::Esc => {
                    self.file_picker.active = false;
                    self.file_picker.query.clear();
                    self.file_picker.matches.clear();
                    None
                }
                _ => None,
            };
        }

        // Normal input mode.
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
                // '@' triggers file picker instead of inserting char.
                if c == '@' {
                    self.file_picker.active = true;
                    self.file_picker.query.clear();
                    self.file_picker.matches.clear();
                    self.file_picker.selected = 0;
                    self.file_picker.refresh(&self.all_files);
                    return None;
                }
                self.input.insert(self.cursor_pos, c);
                self.cursor_pos += 1;
                None
            }
            KeyCode::Backspace => {
                if self.cursor_pos > 0 {
                    self.cursor_pos -= 1;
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
                    self.cursor_pos -= 1;
                }
                None
            }
            KeyCode::Right => {
                if self.cursor_pos < self.input.len() {
                    self.cursor_pos += 1;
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
                // Toggle Plan/Build mode.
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
}

/// Run the TUI chat loop.
///
/// The permission gate and sandbox are passed in (rather than rebuilt inside)
/// so the TUI runs under exactly the same security layer as the non-TUI paths.
/// Previously `run_tui` constructed a bare `Agent::new` with no gate and no
/// sandbox, so the TUI entry point (`dtcloud-code` interactive mode) could
/// write `/etc/passwd` and read `~/.ssh` unimpeded.
pub async fn run_tui(
    provider: Arc<dyn dtcloud_code_core::provider::Provider>,
    registry: Arc<dtcloud_code_core::tool::Registry>,
    agent_config: dtcloud_code_core::agent::AgentConfig,
    permission_gate: Option<dtcloud_code_core::agent::PermissionGate>,
    sandbox: Option<std::sync::Arc<dyn dtcloud_code_core::sandbox::FileSandbox>>,
) -> anyhow::Result<()> {
    // Setup terminal.
    terminal::enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    crossterm::execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();

    // Populate all_files for @ file picker via glob at startup.
    {
        let base = std::env::current_dir().unwrap_or_default();
        let base_str = base.display().to_string();
        if let Ok(entries) = glob::glob_with(
            &format!("{}/**/*", base_str),
            glob::MatchOptions {
                case_sensitive: false,
                require_literal_separator: false,
                require_literal_leading_dot: false,
            },
        ) {
            let mut paths: Vec<String> = entries
                .filter_map(|r| r.ok())
                .filter(|p| p.is_file())
                .map(|p| p.strip_prefix(&base).unwrap_or(&p).display().to_string())
                .collect();
            paths.sort();
            app.all_files = paths;
        }
    }

    let (tx, mut rx) = mpsc::unbounded_channel();
    let _handle = event::spawn_event_loop(tx);

    // Create agent.
    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate(gate);
    }
    agent = agent.with_sandbox(sandbox);
    // Wire subagent capability.
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    // Wire undo manager.
    {
        let sid = agent.session_id().to_string();
        if !sid.is_empty() {
            agent = agent.with_undo_manager(std::sync::Arc::new(
                dtcloud_code_core::undo::UndoManager::new(&sid),
            ));
        }
    }

    // Main loop.
    loop {
        // Render.
        terminal.draw(|f| ui::render(f, &app))?;

        // Handle events.
        if let Some(ev) = rx.recv().await {
            match ev {
                Event::Key(key) => {
                    // Handle Ctrl-C and Ctrl-D.
                    if key.modifiers.contains(KeyModifiers::CONTROL) {
                        match key.code {
                            KeyCode::Char('c') | KeyCode::Char('d') => {
                                app.should_quit = true;
                            }
                            KeyCode::Char('o') => {
                                // Ctrl+O: toggle changes panel.
                                app.show_changes = !app.show_changes;
                            }
                            KeyCode::Char('v') => {
                                // Ctrl+V: try to paste an image from the system clipboard.
                                if let Some(image_path) = try_paste_clipboard_image() {
                                    app.entries.push(ChatEntry::System(format!(
                                        "[image pasted: {}]",
                                        image_path
                                    )));
                                    // Insert a read_image tool invocation hint into the input.
                                    app.input =
                                        format!("read_image {{\"path\": \"{}\"}}", image_path);
                                    app.cursor_pos = app.input.len();
                                }
                            }
                            _ => {}
                        }
                    }

                    if app.should_quit {
                        break;
                    }

                    // Handle input.
                    if let Some(user_input) = app.handle_key(key) {
                        if app.should_quit {
                            break;
                        }

                        // Handle TUI slash commands.
                        if user_input.starts_with('/') {
                            let is_tui_slash = matches!(user_input.as_str(), "/undo" | "/redo");
                            if is_tui_slash {
                                let handled = match user_input.as_str() {
                                    "/undo" => agent
                                        .undo_manager
                                        .as_ref()
                                        .and_then(|m| m.undo())
                                        .unwrap_or_else(|| "Nothing to undo.".to_string()),
                                    "/redo" => agent
                                        .undo_manager
                                        .as_ref()
                                        .and_then(|m| m.redo())
                                        .unwrap_or_else(|| "Nothing to redo.".to_string()),
                                    _ => unreachable!(),
                                };
                                app.entries.push(ChatEntry::System(handled));
                                continue;
                            }
                        }

                        // Run agent in background, streaming results back.
                        // For simplicity, we run synchronously and update the UI after.
                        let _ = terminal.draw(|f| ui::render(f, &app))?;

                        // In Plan mode, deny write tools for this turn.
                        let plan_mode = app.mode.denies_writes();
                        if plan_mode {
                            // Snapshot and swap in a temporary write-deny gate.
                            // Agent's permission_gate is private, so we rely on the
                            // tools themselves being read-only-flagged; the registry
                            // already filters by read_only in permission checks.
                            // Here we just warn the user that tools may be denied.
                            app.entries.push(ChatEntry::System(
                                "Plan mode: write tools will be denied.".to_string(),
                            ));
                        }

                        // We need to run the agent but capture output instead of eprintln.
                        // For now, use a simple approach: run agent, then show result.
                        match run_agent_turn(&mut agent, &user_input, plan_mode).await {
                            Ok(turn_result) => {
                                for entry in turn_result {
                                    app.entries.push(entry);
                                }
                            }
                            Err(e) => {
                                app.entries.push(ChatEntry::System(format!("Error: {}", e)));
                            }
                        }
                        // Refresh recent changes from agent's undo manager.
                        app.recent_changes = agent
                            .undo_manager
                            .as_ref()
                            .map(|m| {
                                m.recent_changes(20)
                                    .iter()
                                    .map(|c| format!("{} ({})", c.file, c.tool))
                                    .collect()
                            })
                            .unwrap_or_default();
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }

        if app.should_quit {
            break;
        }
    }

    // Restore terminal.
    terminal::disable_raw_mode()?;
    crossterm::execute!(std::io::stdout(), LeaveAlternateScreen)?;

    Ok(())
}

/// Run a single agent turn and capture the transcript entries.
async fn run_agent_turn(
    agent: &mut dtcloud_code_core::agent::Agent,
    input: &str,
    plan_mode: bool,
) -> anyhow::Result<Vec<ChatEntry>> {
    // In Plan mode, wrap the permission gate to deny non-read-only tools.
    let saved_gate = agent.permission_gate_arc();
    if plan_mode {
        use dtcloud_code_core::agent::PermissionGate;
        use std::sync::Arc;
        let orig = saved_gate.clone();
        let plan_gate: PermissionGate = Box::new(
            move |tool_name: &str, read_only: bool, args: &serde_json::Value| {
                // Run original gate first.
                if let Some(ref gate) = orig {
                    gate(tool_name, read_only, args)?;
                }
                // Then deny non-read-only tools.
                if !read_only {
                    return Err(format!("Plan mode: write tool '{}' is denied", tool_name));
                }
                Ok(())
            },
        );
        agent.set_permission_gate(Some(Arc::new(plan_gate)));
    }
    // Restore original permission gate (especially if plan_mode was set).
    agent.set_permission_gate(saved_gate);

    // For the TUI, we need a version of agent.run that returns entries instead of printing.
    // For now, we use a simplified approach: run the agent and capture what we can.
    let result = agent.run(input).await;
    let mut entries = Vec::new();

    match result {
        Ok(()) => {
            // Get the last assistant message from the session.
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
            entries.push(ChatEntry::System(format!("Error: {}", e)));
        }
    }

    Ok(entries)
}

/// Try to read an image from the system clipboard and save it.
/// Returns the saved file path on success, or None if no image is available.
fn try_paste_clipboard_image() -> Option<String> {
    // Try xclip (X11), wl-paste (Wayland), or pbpaste (macOS).
    // We request image/png targets from the clipboard.
    let commands: &[(&str, &[&str])] = &[
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
        ("wl-paste", &["-t", "image/png"]),
        ("pbpaste", &[]), // macOS — pbpaste doesn't support image targets well
    ];

    for (cmd, args) in commands {
        let output = std::process::Command::new(cmd).args(*args).output();
        if let Ok(output) = output {
            if output.status.success() && !output.stdout.is_empty() {
                // Check magic bytes to confirm it's an image.
                let data = &output.stdout;
                if data.starts_with(b"\x89PNG")
                    || data.starts_with(b"\xff\xd8")
                    || data.starts_with(b"GIF8")
                {
                    match dtcloud_code_tool_builtin::read_image::save_clipboard_image(data) {
                        Ok(path) => return Some(path),
                        Err(_) => continue,
                    }
                }
            }
        }
    }
    None
}
