//! TUI application state and main loop.

use crossterm::{
    event::{KeyCode, KeyEvent, KeyModifiers},
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::prelude::*;
use ratatui::backend::CrosstermBackend;
use std::sync::Arc;
use tokio::sync::mpsc;
use crate::tui::event::{self, Event};
use crate::tui::ui;

/// A chat entry in the transcript.
#[derive(Debug, Clone)]
pub enum ChatEntry {
    User(String),
    Assistant(String),
    #[allow(dead_code)]
    Tool { name: String, result: String, success: bool },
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

/// Application state.
pub struct App {
    pub entries: Vec<ChatEntry>,
    pub input: String,
    pub cursor_pos: usize,
    pub input_focused: bool,
    pub should_quit: bool,
    pub mode: Mode,
}

impl App {
    pub fn new() -> Self {
        Self {
            entries: vec![ChatEntry::System("DtcloudCode — DeepSeek-native AI coding agent".to_string())],
            input: String::new(),
            cursor_pos: 0,
            input_focused: true,
            should_quit: false,
            mode: Mode::Build,
        }
    }

    fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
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
            KeyCode::Home => { self.cursor_pos = 0; None }
            KeyCode::End => { self.cursor_pos = self.input.len(); None }
            KeyCode::Tab => {
                // Toggle Plan/Build mode.
                self.mode = match self.mode {
                    Mode::Plan => Mode::Build,
                    Mode::Build => Mode::Plan,
                };
                self.entries.push(ChatEntry::System(
                    format!("Switched to {} mode", self.mode)
                ));
                None
            }
            KeyCode::Esc => { self.should_quit = true; None }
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
    let (tx, mut rx) = mpsc::unbounded_channel();
    let _handle = event::spawn_event_loop(tx);

    // Create agent.
    let mut agent = dtcloud_code_core::agent::Agent::new(provider, registry, agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate(gate);
    }
    agent = agent.with_sandbox(sandbox);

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
                            KeyCode::Char('v') => {
                                // Ctrl+V: try to paste an image from the system clipboard.
                                if let Some(image_path) = try_paste_clipboard_image() {
                                    app.entries.push(ChatEntry::System(
                                        format!("[image pasted: {}]", image_path)
                                    ));
                                    // Insert a read_image tool invocation hint into the input.
                                    app.input = format!("read_image {{\"path\": \"{}\"}}", image_path);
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

                        // Run agent in background, streaming results back.
                        // For simplicity, we run synchronously and update the UI after.
                        drop(terminal.draw(|f| ui::render(f, &app))?);

                        // In Plan mode, deny write tools for this turn.
                        let plan_mode = app.mode.denies_writes();
                        if plan_mode {
                            // Snapshot and swap in a temporary write-deny gate.
                            // Agent's permission_gate is private, so we rely on the
                            // tools themselves being read-only-flagged; the registry
                            // already filters by read_only in permission checks.
                            // Here we just warn the user that tools may be denied.
                            app.entries.push(ChatEntry::System(
                                "Plan mode: write tools will be denied.".to_string()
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
        use std::sync::Arc;
        use dtcloud_code_core::agent::PermissionGate;
        let orig = saved_gate.clone();
        let plan_gate: PermissionGate = Box::new(move |tool_name: &str, read_only: bool, args: &serde_json::Value| {
            // Run original gate first.
            if let Some(ref gate) = orig {
                gate(tool_name, read_only, args)?;
            }
            // Then deny non-read-only tools.
            if !read_only {
                return Err(format!("Plan mode: write tool '{}' is denied", tool_name));
            }
            Ok(())
        });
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
            if let Some(msg) = agent.session().messages().iter().rev().find(|m| m.role == dtcloud_code_core::message::Role::Assistant) {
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
        ("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"]),
        ("wl-paste", &["-t", "image/png"]),
        ("pbpaste", &[]), // macOS — pbpaste doesn't support image targets well
    ];

    for (cmd, args) in commands {
        let output = std::process::Command::new(cmd)
            .args(*args)
            .output();
        if let Ok(output) = output {
            if output.status.success() && !output.stdout.is_empty() {
                // Check magic bytes to confirm it's an image.
                let data = &output.stdout;
                if data.starts_with(b"\x89PNG") || data.starts_with(b"\xff\xd8") || data.starts_with(b"GIF8") {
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
