//! TUI state: application state, chat entries, mode, and file picker.

use chrono::Local;
use std::path::Path;

/// A wall-clock timestamp (local time) captured when a message is created,
/// formatted as "HH:MM" for display in the message header.
fn now_ts() -> String {
    Local::now().format("%H:%M").to_string()
}

/// A chat entry in the transcript.
#[derive(Debug, Clone)]
pub enum ChatEntry {
    User {
        content: String,
        ts: String,
    },
    Assistant {
        content: String,
        ts: String,
    },
    System(String),
    /// Post-turn summary line (the "✓ Done · N 轮 · …" footer). Rendered as a
    /// single centered dashed rule, never wrapped.
    Summary {
        rounds: u32,
        tools: u32,
        duration: std::time::Duration,
        tokens: u32,
        cached_pct: u8,
    },
}

impl ChatEntry {
    /// Convenience constructor: a user message stamped with the current time.
    pub fn user(content: impl Into<String>) -> Self {
        Self::User {
            content: content.into(),
            ts: now_ts(),
        }
    }

    /// Convenience constructor: an assistant message stamped with the current
    /// time. Accepts the content string (the caller has already fetched the
    /// final assistant text from the session).
    pub fn assistant(content: impl Into<String>) -> Self {
        Self::Assistant {
            content: content.into(),
            ts: now_ts(),
        }
    }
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

/// Which view the changes panel (Ctrl+O) shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChangesView {
    /// Unified diff of working tree vs HEAD.
    #[default]
    Diff,
    /// Per-file list (Edit History): each changed file one row, select with
    /// ↑↓, `d` discards the selected file's changes (restore to HEAD / delete
    /// untracked), `a` accepts (no-op, just clears highlight). Tab cycles.
    Files,
    /// Recent auto-commit log.
    Log,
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

    /// Filter `all_files` by substring match on the query, update matches.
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

impl Default for FilePicker {
    fn default() -> Self {
        Self::new()
    }
}

/// Skill picker state for Ctrl+K skill panel.
#[derive(Debug, Clone)]
pub struct SkillPicker {
    /// All user-invocable skills, loaded once.
    pub skills: Vec<dtcloud_code_core::skills::Skill>,
    /// Currently highlighted index.
    pub selected: usize,
    /// Whether the picker is open.
    pub active: bool,
}

impl SkillPicker {
    pub fn new() -> Self {
        Self {
            skills: Vec::new(),
            selected: 0,
            active: false,
        }
    }

    /// Load skills from registries.
    pub fn refresh(&mut self) {
        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();
        self.skills = registry
            .list()
            .into_iter()
            .filter(|s| s.user_invocable)
            .cloned()
            .collect();
        self.selected = 0;
    }

    /// Select the currently highlighted skill name, if any.
    pub fn selected_name(&self) -> Option<String> {
        self.skills.get(self.selected).map(|s| s.name.clone())
    }

    /// Build the agent input for the selected skill: `/skill <name> [hint]`.
    /// Returns empty string if no skill is selected.
    pub fn build_input(&self) -> String {
        self.selected_name()
            .map(|name| {
                let hint = self.skills[self.selected]
                    .argument_hint
                    .as_deref()
                    .unwrap_or("");
                format!("/skill {name} {hint}").trim().to_string()
            })
            .unwrap_or_default()
    }
}

impl Default for SkillPicker {
    fn default() -> Self {
        Self::new()
    }
}

/// Help panel state for Ctrl+H help overlay.
#[derive(Debug, Clone)]
pub struct HelpPanel {
    /// Whether the help panel is open.
    pub active: bool,
    /// Scroll offset for the help content.
    pub scroll: usize,
}

impl HelpPanel {
    pub fn new() -> Self {
        Self {
            active: false,
            scroll: 0,
        }
    }
}

impl Default for HelpPanel {
    fn default() -> Self {
        Self::new()
    }
}

/// Application state.
pub struct App {
    pub entries: Vec<ChatEntry>,
    pub input: String,
    pub cursor_pos: usize,
    pub input_focused: bool,
    /// Vertical scroll offset of the chat transcript (0 = tail / newest).
    /// Increases as the user scrolls up through history (mouse wheel / PgUp).
    pub chat_scroll: usize,
    pub should_quit: bool,
    pub mode: Mode,
    pub file_picker: FilePicker,
    /// Byte position in `input` immediately after the '@' that opened the
    /// current picker session. Used to splice in the chosen path (and to
    /// strip the trailing '@<query>' on cancel). `None` when picker is
    /// inactive.
    pub picker_anchor: Option<usize>,
    /// All project file paths (for @ file picker), populated once at startup.
    pub all_files: Vec<String>,
    /// Toggle for the changes panel (Ctrl+O).
    pub show_changes: bool,
    /// Which view the changes panel shows.
    pub changes_view: ChangesView,
    /// Cached unified diff text (working tree vs HEAD), refreshed on open / Tab.
    pub diff_text: String,
    /// Vertical scroll offset within the changes panel.
    pub diff_scroll: usize,
    /// Per-file change list for the Files view (Edit History). Populated when
    /// entering the Files view (`git diff --name-only` + untracked). Each entry
    /// is one path relative to the repo root.
    pub files_list: Vec<String>,
    /// Which row of `files_list` is highlighted (↑↓).Clamped against the list
    /// length when rendered so stale indices never overflow.
    pub files_selected: usize,
    /// Pending discard operation message from the Files view (`d` key), shown
    /// once in the chat transcript then cleared. Empty = no pending op.
    pub files_pending_msg: String,
    /// Recent file changes (formatted strings, newest first).
    pub recent_changes: Vec<String>,
    /// Model name for the status bar (provider.model() snapshot at startup).
    pub model_name: String,
    /// Current working directory display string for the status bar.
    pub cwd: String,
    /// Total tokens used this session (prompt + completion), refreshed before
    /// each frame from `agent.token_usage()`. Mirrors Hermes' token counter.
    pub tokens_used: u32,
    /// Session start instant, for the elapsed-time field.
    pub session_start: Option<std::time::Instant>,
    /// Current git branch (empty when not a git repo). Cached; refreshed at
    /// startup and after each turn (commits may change branch).
    pub git_branch: String,
    /// YOLO mode (auto-approve, no gate). Drives the conditional `⚠ YOLO`
    /// badge — high priority so it stays visible even on narrow terminals.
    pub yolo: bool,
    /// Skill picker (Ctrl+K): overlay that lists user-invocable skills.
    pub skill_picker: SkillPicker,
    /// Help panel (Ctrl+H): overlay showing all slash commands.
    pub help_panel: HelpPanel,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            input: String::new(),
            cursor_pos: 0,
            input_focused: true,
            chat_scroll: 0,
            should_quit: false,
            mode: Mode::Build,
            file_picker: FilePicker::new(),
            picker_anchor: None,
            all_files: Vec::new(),
            show_changes: false,
            changes_view: ChangesView::Diff,
            diff_text: String::new(),
            diff_scroll: 0,
            files_list: Vec::new(),
            files_selected: 0,
            files_pending_msg: String::new(),
            recent_changes: Vec::new(),
            model_name: String::new(),
            cwd: String::new(),
            tokens_used: 0,
            session_start: None,
            git_branch: String::new(),
            yolo: false,
            skill_picker: SkillPicker::new(),
            help_panel: HelpPanel::new(),
        }
    }

    /// Load project files for the @ picker using glob.
    pub fn load_project_files(&mut self) {
        let base = std::env::current_dir().unwrap_or_else(|_| Path::new(".").to_path_buf());
        let base_str = base.display().to_string();
        let Ok(entries) = glob::glob_with(
            &format!("{base_str}/**/*"),
            glob::MatchOptions {
                case_sensitive: false,
                require_literal_separator: false,
                require_literal_leading_dot: false,
            },
        ) else {
            return;
        };
        let mut paths: Vec<String> = entries
            .filter_map(std::result::Result::ok)
            .filter(|p| p.is_file())
            .map(|p| p.strip_prefix(&base).unwrap_or(&p).display().to_string())
            .collect();
        paths.sort();
        self.all_files = paths;
    }
}
