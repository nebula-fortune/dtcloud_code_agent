//! TUI state: application state, chat entries, mode, and file picker.

use chrono::Local;
use ratatui::style::Color;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// A wall-clock timestamp (local time) captured when a message is created,
/// formatted as "HH:MM" for display in the message header.
fn now_ts() -> String {
    Local::now().format("%H:%M").to_string()
}

/// 输入历史上限（条）。会话内存级，超限丢最旧。
pub(crate) const INPUT_HISTORY_CAP: usize = 100;

/// Cross-process task status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskStatus {
    Running,
    Done,
    Blocked,
    Error,
}

impl TaskStatus {
    #[allow(dead_code)] // 跨进程 task-chain TUI 特性（WIP，尚未接入渲染）
    pub fn label(&self) -> &'static str {
        match self {
            TaskStatus::Running => "⏳ running",
            TaskStatus::Done => "✓ done",
            TaskStatus::Blocked => "⚠ blocked",
            TaskStatus::Error => "✗ error",
        }
    }
}

/// A single task in the task chain tree.
#[derive(Debug, Clone)]
pub struct TaskNode {
    #[allow(dead_code)]
    pub task_id: String,
    pub description: String,
    pub status: TaskStatus,
    pub start_time: Option<Instant>,
    pub parent_id: Option<String>,
}

impl TaskNode {
    pub fn new(task_id: String, description: String) -> Self {
        Self {
            task_id,
            description,
            status: TaskStatus::Running,
            start_time: Some(Instant::now()),
            parent_id: None,
        }
    }

    /// Format elapsed time since start, or "?" if not started.
    #[allow(dead_code)]
    pub fn elapsed_str(&self) -> String {
        if let Some(start) = self.start_time {
            let elapsed = start.elapsed();
            if elapsed.as_secs() < 60 {
                format!("({:02}:{:02})", 0, elapsed.as_secs())
            } else {
                format!(
                    "({:02}:{:02})",
                    elapsed.as_secs() / 60,
                    elapsed.as_secs() % 60
                )
            }
        } else {
            "?".to_string()
        }
    }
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
        files_changed: Vec<String>,
        commands: Vec<dtcloud_code_core::agent::TurnCommand>,
    },
    /// Cross-process task chain event (spawn, done, blocked, error).
    TaskEvent {
        task_id: String,
        status: TaskStatus,
        message: String,
        ts: String,
    },
    /// Agent is thinking/processing — shows elapsed time.
    Thinking {
        start_time: std::time::Instant,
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

/// Theme: Dark or Light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

impl Theme {
    pub fn toggle(&self) -> Self {
        match self {
            Theme::Dark => Theme::Light,
            Theme::Light => Theme::Dark,
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Theme::Dark => "🌙",
            Theme::Light => "☀️",
        }
    }
}

/// Bottom panel tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomPanelTab {
    Terminal,
    Problems,
    Output,
    Debug,
}

impl BottomPanelTab {
    pub fn label(&self) -> &'static str {
        match self {
            BottomPanelTab::Terminal => "终端",
            BottomPanelTab::Problems => "问题",
            BottomPanelTab::Output => "输出",
            BottomPanelTab::Debug => "调试",
        }
    }

    pub fn icon(&self) -> &'static str {
        match self {
            BottomPanelTab::Terminal => ">_",
            BottomPanelTab::Problems => "✕",
            BottomPanelTab::Output => "≡",
            BottomPanelTab::Debug => "◆",
        }
    }
}

/// Application status state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusState {
    Ready,
    #[allow(dead_code)]
    Running,
    #[allow(dead_code)]
    Error,
}

impl StatusState {
    pub fn color(&self) -> (Color, &'static str) {
        match self {
            StatusState::Ready => (Color::Green, "●"),
            StatusState::Running => (Color::Yellow, "●"),
            StatusState::Error => (Color::Red, "●"),
        }
    }
}

/// 侧边栏三态模式。TUI 侧只有 Full 与 Hidden/Compact 渲染分支,
/// 但保留 Compact 作为未来"迷你图标条"中间态,与 WebUI 对齐。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SidebarMode {
    /// 完整侧栏内容显示。
    #[default]
    Full,
    /// 兼容 WebUI 的收起状态；TUI 中与 Hidden 渲染等价。
    Compact,
    /// 侧栏完全隐藏。
    Hidden,
}

impl SidebarMode {
    /// Ctrl+B 循环:Full → Compact → Hidden → Full。
    pub fn cycle(self) -> Self {
        match self {
            SidebarMode::Full => SidebarMode::Compact,
            SidebarMode::Compact => SidebarMode::Hidden,
            SidebarMode::Hidden => SidebarMode::Full,
        }
    }

    /// TUI 的主交互只在显示和隐藏之间切换，避免相同视觉状态需要按两次。
    pub fn toggle(self) -> Self {
        match self {
            SidebarMode::Full => SidebarMode::Hidden,
            SidebarMode::Compact | SidebarMode::Hidden => SidebarMode::Full,
        }
    }

    /// 是否渲染侧栏(TUI 中 Compact 与 Hidden 都隐藏,留接口给未来扩展)。
    pub fn renders_sidebar(self) -> bool {
        matches!(self, SidebarMode::Full)
    }

    /// 人类可读状态名,用于系统消息和状态栏。
    pub fn label(self) -> &'static str {
        match self {
            SidebarMode::Full => "显示",
            SidebarMode::Compact => "收起",
            SidebarMode::Hidden => "隐藏",
        }
    }
}

/// 侧边栏持久化文件路径。home 无法解析（`$HOME`/`%USERPROFILE%` 均未设置）
/// 时返回 None,调用方走默认 Full。
fn ui_state_path() -> Option<std::path::PathBuf> {
    // 单元测试不碰真实的 `~/.dtcloud-code/ui-state.json`：Ctrl+B 之类的用例
    // 会经 set_sidebar_mode 落盘，App::new() 也会读它——既覆盖用户真实的
    // 侧边栏偏好，又让测试的初始状态取决于用户机器上的那个文件。
    #[cfg(test)]
    {
        test_ui_state_path()
    }
    #[cfg(not(test))]
    {
        Some(dtcloud_code_core::util::dtcloud_data_dir()?.join("ui-state.json"))
    }
}

/// 测试构建下的状态文件：进程私有的临时文件，不落用户数据目录。
#[cfg(test)]
fn test_ui_state_path() -> Option<std::path::PathBuf> {
    static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    Some(
        PATH.get_or_init(|| {
            std::env::temp_dir().join(format!(
                "dtcloud-code-test-ui-state-{}.json",
                std::process::id()
            ))
        })
        .clone(),
    )
}

/// 从 `~/.dtcloud-code/ui-state.json` 读取侧边栏模式。
/// 文件不存在/解析失败 → 返回默认 Full(不报错,首次启动静默走默认)。
fn load_sidebar_mode_from_disk() -> Option<SidebarMode> {
    let path = ui_state_path()?;
    let body = std::fs::read_to_string(&path).ok()?;
    parse_sidebar_mode(&body)
}

fn parse_sidebar_mode(body: &str) -> Option<SidebarMode> {
    match serde_json::from_str::<serde_json::Value>(body)
        .ok()?
        .get("sidebar_mode")?
        .as_str()?
    {
        "full" => Some(SidebarMode::Full),
        "compact" => Some(SidebarMode::Compact),
        "hidden" => Some(SidebarMode::Hidden),
        _ => None,
    }
}

/// 显式加载入口:首次启动失败 → 默认 Full;之后失败也回退 Full。
pub fn load_sidebar_mode() -> SidebarMode {
    load_sidebar_mode_from_disk().unwrap_or(SidebarMode::Full)
}

/// 持久化当前模式。失败静默(权限/磁盘满),内存态仍生效。
pub fn save_sidebar_mode(mode: SidebarMode) {
    let Some(path) = ui_state_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let mut state = std::fs::read_to_string(&path)
        .ok()
        .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let value = match mode {
        SidebarMode::Full => "full",
        SidebarMode::Compact => "compact",
        SidebarMode::Hidden => "hidden",
    };
    state["sidebar_mode"] = serde_json::Value::String(value.to_string());
    if let Ok(body) = serde_json::to_vec_pretty(&state) {
        let _ = std::fs::write(&path, body);
    }
}

/// File icon mapping by extension.
pub fn file_icon(path: &str) -> &'static str {
    if path.ends_with('/') {
        return "📁";
    }
    let ext = path.rsplit('.').next().unwrap_or("");
    match ext {
        "rs" | "rlib" => "🦀",
        "py" => "🐍",
        "js" => "⬡",
        "ts" | "tsx" => "𝚻",
        "vue" => "💚",
        "css" | "scss" | "less" => "🎨",
        "html" | "htm" | "xhtml" => "🌐",
        "json" => "📋",
        "yaml" | "yml" => "📐",
        "toml" => "⚙️",
        "md" => "📝",
        "go" => "🔷",
        "java" => "☕",
        "c" | "cpp" | "h" | "hpp" => "⚡",
        "sql" => "🗃️",
        "xml" => "📄",
        "svg" => "🖼️",
        "png" | "jpg" | "jpeg" | "gif" | "webp" => "🖼️",
        "pdf" => "📕",
        "zip" | "tar" | "gz" | "7z" => "📦",
        "sh" | "bash" | "zsh" => "⚡",
        "lock" => "🔒",
        "gitignore" => "🙈",
        "env" => "🔐",
        "dockerfile" | "Dockerfile" => "🐳",
        _ => "📄",
    }
}

/// Extract a human-readable file name from a path.
pub fn file_name(path: &str) -> String {
    if path.ends_with('/') {
        path.trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .to_string()
    } else {
        std::path::Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string()
    }
}

/// 侧栏可见条目：(缩进层级, 显示名, 完整路径, 是否目录, 是否展开)。
pub type FileTreeEntry = (usize, String, String, bool, bool);

/// Flatten a file tree into an ordered list of visible entries for rendering.
/// Each entry contains: indentation level, display name, full path, is_dir, is_expanded.
pub fn flatten_dir_tree(paths: &[String], expanded: &HashSet<String>) -> Vec<FileTreeEntry> {
    use std::collections::BTreeMap;
    // Build a trie: for each path, split into components
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut dirs: HashSet<String> = HashSet::new();
    for p in paths {
        let comps: Vec<&str> = p.split('/').collect();
        let mut current = String::new();
        for (i, c) in comps.iter().enumerate() {
            if i > 0 {
                current.push('/');
            }
            current.push_str(c);
            if i < comps.len() - 1 {
                dirs.insert(current.clone());
                children.entry(current.clone()).or_default();
            }
        }
        if comps.len() > 1 {
            let parent = comps[..comps.len() - 1].join("/");
            children.entry(parent).or_default().push(p.clone());
        } else {
            children.entry(String::new()).or_default().push(p.clone());
        }
    }
    // Populate direct children for dirs too
    for d in &dirs {
        children.entry(String::new()).or_default().push(d.clone());
        // Link to parent dir
        if let Some(pos) = d.rfind('/') {
            let parent = &d[..pos];
            children
                .entry(parent.to_string())
                .or_default()
                .push(d.clone());
        }
    }

    // Walk the tree in-order
    let mut result: Vec<FileTreeEntry> = Vec::new();
    fn walk(
        dir: &str,
        depth: usize,
        children: &BTreeMap<String, Vec<String>>,
        dirs: &HashSet<String>,
        expanded: &HashSet<String>,
        result: &mut Vec<FileTreeEntry>,
    ) {
        if let Some(entries) = children.get(dir) {
            // Sort: dirs first, then files
            let mut sorted: Vec<&String> = entries.iter().collect();
            sorted.sort_by(|a, b| {
                let a_dir = dirs.contains(a.as_str());
                let b_dir = dirs.contains(b.as_str());
                b_dir.cmp(&a_dir).then_with(|| a.cmp(b))
            });
            // Deduplicate
            let mut seen: HashSet<&str> = HashSet::new();
            for entry in sorted {
                if !seen.insert(entry.as_str()) {
                    continue;
                }
                let name = entry.rsplit('/').next().unwrap_or(entry);
                let is_dir = dirs.contains(entry.as_str());
                let is_expanded = expanded.contains(entry.as_str());
                result.push((
                    depth,
                    name.to_string(),
                    entry.to_string(),
                    is_dir,
                    is_expanded,
                ));
                if is_dir && is_expanded {
                    walk(entry, depth + 1, children, dirs, expanded, result);
                }
            }
        }
    }
    // If no paths, skip
    if paths.is_empty() {
        return result;
    }
    // Start from root
    walk("", 0, &children, &dirs, expanded, &mut result);
    result
}

/// 返回侧栏当前实际展示和导航的文件项。筛选与键盘必须共用此列表，
/// 否则搜索后选中索引会指向未筛选树中的其他文件。
pub fn visible_file_entries(
    paths: &[String],
    expanded: &HashSet<String>,
    query: &str,
) -> Vec<FileTreeEntry> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        flatten_dir_tree(paths, expanded)
    } else {
        let all_dirs = paths
            .iter()
            .flat_map(|path| {
                let parts = path.split('/').collect::<Vec<_>>();
                (1..parts.len()).map(move |end| parts[..end].join("/"))
            })
            .collect();
        flatten_dir_tree(paths, &all_dirs)
            .into_iter()
            .filter(|(_, name, path, _, _)| {
                contains_folded(name, &query) || contains_folded(path, &query)
            })
            .collect()
    }
}

/// 按已小写化的 needle 判断包含关系：ASCII 路径逐字节比较，无需分配；
/// 非 ASCII 路径保留整体转小写再匹配的语义。
fn contains_folded(haystack: &str, lower_needle: &str) -> bool {
    if haystack.is_ascii() {
        crate::text_match::find_ignore_ascii_case(haystack, lower_needle).is_some()
    } else {
        haystack.to_lowercase().contains(lower_needle)
    }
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

/// File picker state for @/# file references.
#[derive(Debug, Clone)]
pub struct FilePicker {
    pub query: String,
    pub matches: Vec<String>,
    pub selected: usize,
    pub active: bool,
    /// 当前会话最近引用的文件，最新在前。
    pub recent: Vec<String>,
}

impl FilePicker {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            active: false,
            recent: Vec::new(),
        }
    }

    /// 按路径模糊匹配；空查询优先展示当前会话最近文件。
    pub fn refresh(&mut self, all_files: &[String]) {
        if self.query.is_empty() {
            self.matches = self.recent.clone();
            return;
        }
        let q = self.query.to_lowercase();
        let mut matched: Vec<(usize, String)> = all_files
            .iter()
            .filter_map(|f| fuzzy_file_score(f, &q).map(|score| (score, f.clone())))
            .collect();
        matched.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.len().cmp(&b.1.len()))
                .then_with(|| a.1.cmp(&b.1))
        });
        self.matches = matched.into_iter().take(20).map(|(_, path)| path).collect();
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
    }

    /// Select the currently highlighted match and insert it as a reference.
    pub fn selected_path(&self) -> Option<String> {
        self.matches.get(self.selected).cloned()
    }

    pub fn remember(&mut self, path: &str) {
        self.recent.retain(|item| item != path);
        self.recent.insert(0, path.to_string());
        self.recent.truncate(8);
    }
}

fn fuzzy_file_score(path: &str, query: &str) -> Option<usize> {
    if path.is_ascii() {
        return fuzzy_file_score_ascii(path, query);
    }
    fuzzy_file_score_lowercased(&path.to_lowercase(), query)
}

/// ASCII 快路径：`query` 已小写，逐字节匹配且不分配路径副本。
fn fuzzy_file_score_ascii(path: &str, query: &str) -> Option<usize> {
    use crate::text_match::{find_ignore_ascii_case, subsequence_gaps_ignore_ascii_case};
    if let Some(index) = find_ignore_ascii_case(path, query) {
        let basename = path.rsplit('/').next().unwrap_or(path);
        return Some(
            index
                + if find_ignore_ascii_case(basename, query).is_some() {
                    0
                } else {
                    100
                },
        );
    }
    Some(200 + subsequence_gaps_ignore_ascii_case(path, query)?)
}

fn fuzzy_file_score_lowercased(path: &str, query: &str) -> Option<usize> {
    if let Some(index) = path.find(query) {
        let basename = path.rsplit('/').next().unwrap_or(path);
        return Some(index + if basename.contains(query) { 0 } else { 100 });
    }
    let mut cursor = 0usize;
    let mut gaps = 0usize;
    for needle in query.chars() {
        let offset = path[cursor..].find(needle)?;
        gaps += offset;
        cursor += offset + needle.len_utf8();
    }
    Some(200 + gaps)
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

/// 自动驾驶链的默认轮数上限（`/autopilot max <N>` 可调）。每轮 turn 是完整
/// 的 agent 运行（含工具调用），上限防失控烧 token；比 /loop 的 100 收紧。
pub(crate) const AUTOPILOT_DEFAULT_MAX_TURNS: u32 = 10;
// ── 输入历史持久化（~/.dtcloud-code/input_history[_<项目>].json）──
// 同 ui-state.json 惯例：小 JSON、同步读写、失败静默（历史丢失不影响会话）。
// 启动加载一次（build_tui_config），提交后覆盖写一次（record_history）。
// 历史按项目分文件（规范化 cwd 的 SHA-256 前 16 hex 作后缀），项目间互不
// 串味；项目文件缺失时回落旧全局 input_history.json（一次性 seed，该项目
// 首次保存后即分叉——不自动删旧文件）。测试经线程局部注入临时路径，不碰
// 真实用户数据。

#[cfg(test)]
thread_local! {
    static TEST_HISTORY_PATH: std::cell::RefCell<Option<std::path::PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_test_history_path(path: Option<std::path::PathBuf>) {
    TEST_HISTORY_PATH.with(|p| *p.borrow_mut() = path);
}

/// 项目标识 → 历史文件名后缀：规范化路径的 SHA-256 前 16 hex。稳定跨进程
/// （同项目每次启动同一文件），且不把文件系统路径直接暴露进文件名。
#[must_use]
fn history_slug(project: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(project.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// 历史文件名（data dir 内）：有项目身份 → 按项目分文件；无 → 旧全局文件。
#[must_use]
fn history_file_name(project: Option<&str>) -> std::path::PathBuf {
    match project {
        Some(p) => std::path::PathBuf::from(format!("input_history_{}.json", history_slug(p))),
        None => std::path::PathBuf::from("input_history.json"),
    }
}

/// 读取单个历史文件（阻塞小文件读）。缺失 / 损坏 → 空历史；超限裁剪到
/// 最近 [`INPUT_HISTORY_CAP`] 条，过滤空条目。
fn read_history_at(path: &std::path::Path) -> Vec<String> {
    let Ok(body) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(list) = serde_json::from_str::<Vec<String>>(&body) else {
        return Vec::new();
    };
    let start = list.len().saturating_sub(INPUT_HISTORY_CAP);
    list.into_iter()
        .skip(start)
        .filter(|s| !s.is_empty())
        .collect()
}

fn history_path(project: Option<&str>) -> Option<std::path::PathBuf> {
    #[cfg(not(test))]
    {
        dtcloud_code_core::util::dtcloud_data_dir().map(|d| d.join(history_file_name(project)))
    }
    // 测试里只有显式注入的路径才会落盘：没有注入就不碰任何文件，更不会碰
    // 真实的 ~/.dtcloud-code（AGENTS.md：测试不得读写真实用户数据）。此前
    // record_history 的单测没有注入路径，每跑一次测试套件就把真实数据目录
    // 下的输入历史覆盖成测试夹具。
    #[cfg(test)]
    {
        let _ = project;
        TEST_HISTORY_PATH.with(|p| p.borrow().clone())
    }
}

/// 启动加载（阻塞小文件读，同 `load_sidebar_mode_from_disk` 惯例）。
/// 有项目身份时优先读项目文件；项目文件缺失回落旧全局文件（seed 语义，
/// 见模块注释）；两者皆缺 / 损坏 → 空历史。
#[must_use]
pub(crate) fn load_history_from_disk(project: Option<&str>) -> Vec<String> {
    #[cfg(not(test))]
    {
        dtcloud_code_core::util::dtcloud_data_dir().map_or_else(Vec::new, |dir| {
            let per_project = project.map(|p| dir.join(history_file_name(Some(p))));
            match per_project.filter(|path| path.exists()) {
                Some(path) => read_history_at(&path),
                None => read_history_at(&dir.join(history_file_name(None))),
            }
        })
    }
    // 测试：只读显式注入的路径；没有注入就是「没有历史文件」，不读真实
    // 数据目录。
    #[cfg(test)]
    {
        let _ = project;
        TEST_HISTORY_PATH
            .with(|p| p.borrow().clone())
            .map_or_else(Vec::new, |path| read_history_at(&path))
    }
}

/// Application state.
pub struct App {
    pub entries: Vec<ChatEntry>,
    pub input: String,
    pub cursor_pos: usize,
    pub input_focused: bool,
    /// 「下一步建议」（`[chat].prompt_suggestions`，对标 MiniMax Code）：turn
    /// 结束且输入为空时显示的灰色推荐，Tab 整句填入。任何输入编辑都置 None
    /// （[`App::invalidate_suggestion`]）——用户删回空格也不该再看到被自己
    /// 无视过的旧建议。
    pub suggestion: Option<String>,
    /// 自动驾驶模式（`/autopilot`）：开启时 turn 结束的推荐**不再等 Tab**，
    /// 直接作为下一轮输入执行；每轮落定后把本轮自动提交推上远端
    /// （master/main 拒推），直到无建议 / 失败 / 取消 / 轮数上限。
    pub autopilot: bool,
    /// 本条自动驾驶链已执行的轮数（链从用户提交开始计；达上限停链）。
    pub autopilot_turns: u32,
    /// 本条链的轮数上限（`/autopilot max <N>` 可调）。每轮 turn 是完整的
    /// agent 运行，上限防失控烧 token；同 /loop 的默认轮数思想，收紧到 10。
    pub autopilot_max: u32,
    /// 已提交输入的历史（最新在后；上限 [`INPUT_HISTORY_CAP`]，连续去重）。
    /// ↑↓ 浏览；落盘持久化见模块注释（按项目分文件）。
    pub input_history: Vec<String>,
    /// 输入历史的项目身份（规范化 cwd）：落盘文件按其分文件；`None` =
    /// 无项目身份（规范化失败）→ 旧全局文件。由 build_tui_config 注入。
    pub(crate) input_history_project: Option<String>,
    /// 历史浏览态：`Some(i)` = 正在查看 `input_history[i]`；`None` = 输入的
    /// 是草稿。
    pub input_history_pos: Option<usize>,
    /// 进入历史浏览态前的草稿（Down 回到底时恢复）。
    pub input_draft: String,
    /// 旁路会话（`/btw`，RFC btw_side_session_rfc）：临时 Q&A 转录——独立
    /// 临时 Agent（空 session id = 不落库），主线上下文零污染；TUI 退出即丢。
    pub side_entries: Vec<ChatEntry>,
    /// 旁路视图激活（Ctrl+/ 切换）：聊天区渲染 side_entries，输入直接进
    /// 旁路会话。
    pub side_view: bool,
    /// Vertical scroll offset of the chat transcript (0 = tail / newest).
    /// Increases as the user scrolls up through history (mouse wheel / PgUp).
    pub chat_scroll: usize,
    /// 上一帧渲染算出的最大回滚行数（总行数 − 可视高度）。滚轮/PgUp 用它
    /// 钳制上翻上限；流式新增行时也据此同步推进偏移，保持阅读位置不漂移。
    pub chat_scroll_limit: usize,
    pub should_quit: bool,
    /// 上一次按下 Esc 的时间。Esc 双击才退出，避免输入法取消/误按直接
    /// 结束会话并中断进行中的 turn；Ctrl+C 双击与 Ctrl+D 仍可直接退出。
    pub last_esc_at: Option<std::time::Instant>,
    pub mode: Mode,
    pub file_picker: FilePicker,
    /// Byte position in `input` immediately after the '@' that opened the
    /// current picker session. Used to splice in the chosen path (and to
    /// strip the trailing `@<query>` on cancel). `None` when picker is
    /// inactive.
    pub picker_anchor: Option<usize>,
    /// All project file paths (for @/# file picker), populated once at startup.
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
    /// Currently-executing tool call (name + start instant), or None when the
    /// agent is reasoning / waiting between tool calls. Populated from
    /// `turn_result` events (`Assistant` with non-empty `tool_calls` sets it,
    /// `Assistant` with `tool_call_id` clears it). Rendered in the thinking
    /// indicator as "🔧 {name}" so users see what the agent is doing.
    pub active_tool: Option<(String, std::time::Instant)>,
    /// Session start instant, for the elapsed-time field.
    pub session_start: Option<std::time::Instant>,
    /// 状态栏快捷键提示栏（`[ui].status_shortcuts`，默认开）。关掉可给
    /// 分支名 / 长路径腾出空间。
    pub show_status_shortcuts: bool,
    /// 状态栏 Git 分支段（`[ui].status_git`，默认开）。窄终端可关。
    pub show_status_git: bool,
    /// 状态栏右侧 tokens + 耗时段（`[ui].status_tokens`，默认开）。
    pub show_status_tokens: bool,
    /// Optional thinking start time (when the agent is processing). Set before
    /// `run_agent_turn`, cleared after. Used to render the "🤔 思考中..." indicator
    /// with a live elapsed-time clock.
    pub thinking_at: Option<std::time::Instant>,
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
    /// Cross-process task chain tree. Each entry is a task node; parent_id links
    /// child tasks to their parent. Rendered in the sidebar when non-empty.
    pub task_tree: HashMap<String, TaskNode>,
    /// Whether the task tree sidebar section is collapsed.
    #[allow(dead_code)]
    pub task_tree_collapsed: bool,
    /// 侧边栏三态模式。`Full` 渲染完整侧栏,`Compact`/`Hidden` 不渲染。
    /// 与 WebUI 三态 (Full / Compact / Hidden) 对齐;TUI 没有 ActivityBar,
    /// Compact/Hidden 渲染等价,但保留区分便于未来加迷你图标条。
    /// 持久化到 `~/.dtcloud-code/ui-state.json`,Ctrl+B / /sidebar / 鼠标点击会写盘。
    pub sidebar_mode: SidebarMode,
    /// Whether the bottom panel is visible.
    pub bottom_panel_visible: bool,
    /// Active bottom panel tab.
    pub bottom_panel_tab: BottomPanelTab,
    /// Current theme (Dark/Light).
    pub theme: Theme,
    /// Application status state.
    pub status_state: StatusState,
    /// 当前或最近一轮 Agent 的统一状态；尚未执行任何 turn 时为 None。
    pub turn_status: Option<dtcloud_code_core::agent::TurnStatus>,
    /// core 在 Done 前发送的当前轮聚合摘要。
    pub turn_summary: Option<dtcloud_code_core::agent::TurnSummary>,
    /// Animation frame counter for visual effects (e.g. thinking dots).
    pub animation_frame: u8,
    /// Project name extracted from cwd.
    pub project_name: String,
    /// File explorer search filter query.
    pub file_search_query: String,
    /// File explorer loading state.
    pub file_explorer_loading: bool,
    /// Terminal output lines (for bottom panel terminal tab).
    pub terminal_lines: Vec<String>,
    /// Problems/output messages (for bottom panel problems/output tabs).
    pub panel_messages: Vec<(String, StatusState)>,
    /// Whether the file explorer is focused.
    pub file_explorer_focused: bool,
    /// Selected file index in the file explorer.
    pub file_explorer_selected: usize,
    /// Expanded directories in the file explorer.
    pub expanded_dirs: HashSet<String>,
    /// 侧栏可见条目缓存。扁平化文件树是 O(路径数×深度) 的分配密集型操作，
    /// 每帧重算会在流式输出期间持续占用主线程；文件清单、展开目录或搜索词
    /// 变化时必须失效（见 `invalidate_file_tree`）。
    file_tree_cache: std::cell::RefCell<Option<Arc<Vec<FileTreeEntry>>>>,
    /// Whether model auto-routing is enabled (/route or /model auto).
    pub routing_enabled: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    /// 设置侧边栏模式并持久化。
    /// 所有变更入口(Ctrl+B、/sidebar、Ctrl+Shift E/F、鼠标点击)都走这个方法,
    /// 保证 UI 与磁盘同步更新。
    pub fn set_sidebar_mode(&mut self, mode: SidebarMode) {
        if mode == self.sidebar_mode {
            return;
        }
        self.sidebar_mode = mode;
        save_sidebar_mode(mode);
    }

    /// 上翻聊天记录（滚轮/PgUp）。用最近一帧的可回滚行数钳制，
    /// 避免越过顶部后要反向补偿同样的步数。
    pub fn scroll_chat_up(&mut self, lines: usize) {
        self.chat_scroll = self
            .chat_scroll
            .saturating_add(lines)
            .min(self.chat_scroll_limit);
    }

    /// 下翻聊天记录；回到 0 即恢复跟随最新输出。
    pub fn scroll_chat_down(&mut self, lines: usize) {
        self.chat_scroll = self.chat_scroll.saturating_sub(lines);
    }

    /// 侧栏可见条目（扁平化文件树）。构建成本高，按状态变更失效缓存后复用，
    /// 渲染与键盘/鼠标导航共用同一份快照。
    pub fn file_tree_entries(&self) -> Arc<Vec<FileTreeEntry>> {
        if let Some(cached) = self.file_tree_cache.borrow().as_ref() {
            return Arc::clone(cached);
        }
        let entries = Arc::new(visible_file_entries(
            &self.all_files,
            &self.expanded_dirs,
            &self.file_search_query,
        ));
        *self.file_tree_cache.borrow_mut() = Some(Arc::clone(&entries));
        entries
    }

    /// 修改侧栏搜索词并失效缓存；所有写入入口统一走这里，避免遗留旧快照。
    pub fn mutate_file_search(&mut self, f: impl FnOnce(&mut String)) {
        f(&mut self.file_search_query);
        self.invalidate_file_tree();
    }

    /// 设置目录展开状态并失效侧栏缓存。
    pub fn set_dir_expanded(&mut self, path: &str, expanded: bool) {
        if expanded {
            self.expanded_dirs.insert(path.to_string());
        } else {
            self.expanded_dirs.remove(path);
        }
        self.invalidate_file_tree();
    }

    fn invalidate_file_tree(&mut self) {
        self.file_tree_cache.replace(None);
    }

    /// 输入被编辑 / 新 turn 开始：未填入的建议作废。所有编辑路径
    /// （keys.rs 的 Char/Backspace/Delete、粘贴、@/# 拼接、提交）都要调用。
    pub(crate) fn invalidate_suggestion(&mut self) {
        self.suggestion = None;
    }

    /// 提交成功后记录历史（`input` 为 trim 后的提交文本）：连续去重，
    /// 超上限丢最旧；退出浏览态。
    pub(crate) fn record_history(&mut self, input: &str) {
        if input.is_empty() {
            return;
        }
        if self.input_history.last().is_some_and(|last| last == input) {
            self.input_history_pos = None;
            self.input_draft.clear();
            return;
        }
        self.input_history.push(input.to_string());
        if self.input_history.len() > INPUT_HISTORY_CAP {
            self.input_history.remove(0);
        }
        self.input_history_pos = None;
        self.input_draft.clear();
        // 跨会话持久化（小 JSON 覆盖写，同 ui-state.json 惯例；失败静默）。
        self.save_history_to_disk();
    }

    /// 提交后落盘（覆盖写）。写失败静默——内存态仍生效。
    pub(crate) fn save_history_to_disk(&self) {
        let Some(path) = history_path(self.input_history_project.as_deref()) else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(body) = serde_json::to_vec(&self.input_history) {
            let _ = std::fs::write(&path, body);
        }
    }

    /// ↑：往回翻历史。首次进入浏览态时把当前草稿存起来。
    pub(crate) fn history_prev(&mut self) {
        if self.input_history.is_empty() {
            return;
        }
        let new_pos = match self.input_history_pos {
            // 不在浏览态：存草稿，跳到最近一条。
            None => {
                self.input_draft = std::mem::take(&mut self.input);
                self.input_history.len() - 1
            }
            Some(pos) if pos > 0 => pos - 1,
            Some(_) => return, // 已是最旧一条
        };
        self.input_history_pos = Some(new_pos);
        self.input = self.input_history[new_pos].clone();
        self.cursor_pos = self.input.len();
        self.invalidate_suggestion();
    }

    /// ↓：往前翻；翻过最近一条时恢复草稿、退出浏览态。
    pub(crate) fn history_next(&mut self) {
        let Some(pos) = self.input_history_pos else {
            return;
        };
        if pos + 1 >= self.input_history.len() {
            self.input_history_pos = None;
            self.input = std::mem::take(&mut self.input_draft);
        } else {
            self.input_history_pos = Some(pos + 1);
            self.input = self.input_history[pos + 1].clone();
        }
        self.cursor_pos = self.input.len();
        self.invalidate_suggestion();
    }

    /// 任何对输入的直接编辑（打字 / 删除 / 粘贴）退出历史浏览态：当前文本
    /// 留在输入框作为草稿，浏览游标清掉（下次 Up 重新存草稿）。
    pub(crate) fn exit_history_browsing(&mut self) {
        self.input_history_pos = None;
        self.input_draft.clear();
    }

    /// 输入区建议高度（行）：内容行数（显式换行数 + 1）+ 边框 2 行，下限 4
    /// （现状高度），上限 9 防止超长草稿吞掉聊天区。单条超长行自身仍会
    /// Wrap——光标对显式换行是行列精确的，对自动折行维持既有偏差。
    #[must_use]
    pub fn input_row_count(&self) -> u16 {
        let lines = self.input.matches('\n').count() as u16 + 1;
        (lines + 2).clamp(4, 9)
    }

    /// 当前视图应渲染的转录：旁路视图渲染 side_entries，主视图渲染主转录。
    #[must_use]
    pub(crate) fn visible_entries(&self) -> &Vec<ChatEntry> {
        if self.side_view {
            &self.side_entries
        } else {
            &self.entries
        }
    }

    /// [`visible_entries`] 的可变版（/btw 的状态提示写进当前视图）。
    pub(crate) fn visible_entries_mut(&mut self) -> &mut Vec<ChatEntry> {
        if self.side_view {
            &mut self.side_entries
        } else {
            &mut self.entries
        }
    }

    /// Ctrl+/：主/旁路视图切换。旁路会话尚不存在（无任何旁路 turn）时返回
    /// false，由调用方提示如何开启——空视图没有切换的意义。
    pub(crate) fn toggle_side_view(&mut self) -> bool {
        if !self.side_view && self.side_entries.is_empty() {
            return false;
        }
        self.side_view = !self.side_view;
        // 视图切换后滚动偏移属于另一条转录，回到底部避免错位。
        self.chat_scroll = 0;
        self.chat_scroll_limit = 0;
        true
    }

    /// 丢弃旁路会话（/btw discard）：清转录、退出旁路视图。旁路 Agent 本体
    /// 在 TuiRuntime，由调用方一并 Drop。
    pub(crate) fn discard_side_session(&mut self) {
        self.side_entries.clear();
        self.side_view = false;
    }

    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            input: String::new(),
            cursor_pos: 0,
            input_focused: true,
            suggestion: None,
            autopilot: false,
            autopilot_turns: 0,
            autopilot_max: AUTOPILOT_DEFAULT_MAX_TURNS,
            input_history: Vec::new(),
            input_history_project: None,
            input_history_pos: None,
            input_draft: String::new(),
            side_entries: Vec::new(),
            side_view: false,
            chat_scroll: 0,
            chat_scroll_limit: 0,
            should_quit: false,
            last_esc_at: None,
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
            active_tool: None,
            session_start: None,
            show_status_shortcuts: true,
            show_status_git: true,
            show_status_tokens: true,
            thinking_at: None,
            git_branch: String::new(),
            yolo: false,
            skill_picker: SkillPicker::new(),
            help_panel: HelpPanel::new(),
            task_tree: HashMap::new(),
            task_tree_collapsed: true,
            sidebar_mode: load_sidebar_mode(),
            bottom_panel_visible: false,
            bottom_panel_tab: BottomPanelTab::Terminal,
            theme: Theme::Dark,
            status_state: StatusState::Ready,
            turn_status: None,
            turn_summary: None,
            animation_frame: 0,
            project_name: String::new(),
            file_search_query: String::new(),
            file_explorer_loading: false,
            terminal_lines: Vec::new(),
            panel_messages: Vec::new(),
            file_explorer_focused: false,
            file_explorer_selected: 0,
            expanded_dirs: HashSet::new(),
            file_tree_cache: std::cell::RefCell::new(None),
            routing_enabled: false,
        }
    }

    /// Add or update a task in the task chain tree.
    /// Returns the ChatEntry to append if this is a new task.
    #[allow(dead_code)]
    pub fn upsert_task(&mut self, task_id: &str, description: &str) -> Option<ChatEntry> {
        let is_new = !self.task_tree.contains_key(task_id);
        let node = self
            .task_tree
            .entry(task_id.to_string())
            .or_insert_with(|| TaskNode::new(task_id.to_string(), description.to_string()));
        // Update description if provided
        if !description.is_empty() {
            node.description = description.to_string();
        }
        if is_new {
            Some(ChatEntry::TaskEvent {
                task_id: task_id.to_string(),
                status: TaskStatus::Running,
                message: format!("[task {task_id}] ⏳ running — {description}"),
                ts: now_ts(),
            })
        } else {
            None
        }
    }

    /// Update a task's status. Returns ChatEntry to append.
    #[allow(dead_code)]
    pub fn update_task_status(
        &mut self,
        task_id: &str,
        status: TaskStatus,
        message: &str,
    ) -> Option<ChatEntry> {
        if let Some(node) = self.task_tree.get_mut(task_id) {
            node.status = status;
            Some(ChatEntry::TaskEvent {
                task_id: task_id.to_string(),
                status,
                message: format!(
                    "[task {task_id}] {status_msg} {msg}",
                    status_msg = status.label(),
                    msg = message
                ),
                ts: now_ts(),
            })
        } else {
            // Task not in tree yet; create it
            let node = TaskNode::new(task_id.to_string(), message.to_string());
            let entry = ChatEntry::TaskEvent {
                task_id: task_id.to_string(),
                status,
                message: format!(
                    "[task {task_id}] {status_msg} {msg}",
                    status_msg = status.label(),
                    msg = message
                ),
                ts: now_ts(),
            };
            self.task_tree.insert(task_id.to_string(), node);
            Some(entry)
        }
    }

    /// Set parent-child relationship for a task.
    #[allow(dead_code)]
    pub fn set_task_parent(&mut self, task_id: &str, parent_id: &str) {
        if let Some(node) = self.task_tree.get_mut(task_id) {
            node.parent_id = Some(parent_id.to_string());
        }
    }

    /// Load task chain state from the shared SQLite registry.
    /// Merges with existing tree (preserves running-state tasks not yet in registry).
    pub fn refresh_task_tree(&mut self) {
        let Ok(conn) = dtcloud_code_core::task_registry::init_registry() else {
            return;
        };
        let Ok(tasks) = dtcloud_code_core::task_registry::list_tasks(&conn, None) else {
            return;
        };
        for t in tasks {
            let status = match t.status.as_str() {
                "running" => TaskStatus::Running,
                "done" => TaskStatus::Done,
                "blocked" => TaskStatus::Blocked,
                "error" => TaskStatus::Error,
                _ => continue,
            };
            let entry = self.task_tree.entry(t.id.clone()).or_insert_with(|| {
                let desc = serde_json::from_str::<serde_json::Value>(&t.payload)
                    .ok()
                    .and_then(|p| p.get("task").map(|v| v.as_str().unwrap_or("").to_string()))
                    .unwrap_or_default();
                TaskNode::new(t.id.clone(), desc)
            });
            entry.status = status;
            if let Some(pid) = &t.parent_id {
                entry.parent_id = Some(pid.clone());
            }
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
        // 排除常见重目录/无关目录，避免遍历整个工作树导致启动卡顿。
        const EXCLUDED_DIRS: &[&str] = &[
            "target",
            "node_modules",
            ".git",
            "dist",
            "build",
            ".next",
            ".cache",
            ".venv",
            "venv",
            "__pycache__",
            ".opencode",
        ];
        let is_excluded = |rel: &Path| -> bool {
            rel.components().any(|c| match c {
                std::path::Component::Normal(seg) => seg
                    .to_str()
                    .map(|s| EXCLUDED_DIRS.contains(&s))
                    .unwrap_or(false),
                _ => false,
            })
        };
        let mut paths: Vec<String> = entries
            .filter_map(std::result::Result::ok)
            .filter(|p| p.is_file())
            .map(|p| p.strip_prefix(&base).unwrap_or(&p).to_path_buf())
            .filter(|rel| !is_excluded(rel))
            .map(|p| p.display().to_string())
            .collect();
        paths.sort();
        self.all_files = paths;
        self.invalidate_file_tree();
    }
}

#[cfg(test)]
mod sidebar_tests {
    use super::{fuzzy_file_score, parse_sidebar_mode, visible_file_entries, SidebarMode};
    use std::collections::HashSet;

    #[test]
    fn visible_entries_filter_matches_case_insensitively() {
        let paths = vec!["Src/Main.RS".to_string(), "README.md".to_string()];
        let matches = visible_file_entries(&paths, &HashSet::new(), "main.rs");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].2, "Src/Main.RS");
    }

    #[test]
    fn fuzzy_file_score_matches_ascii_case_insensitively() {
        assert_eq!(
            fuzzy_file_score("Src/Main.RS", "main"),
            fuzzy_file_score("src/main.rs", "main")
        );
        assert_eq!(
            fuzzy_file_score("Src/Main.RS", "smr"),
            fuzzy_file_score("src/main.rs", "smr")
        );
        // 非 ASCII 路径保留整体转小写的回退语义。
        assert_eq!(
            fuzzy_file_score("文档/Src/Main.RS", "main"),
            fuzzy_file_score("文档/src/main.rs", "main")
        );
    }

    #[test]
    fn sidebar_mode_cycles_through_all_states() {
        assert_eq!(SidebarMode::Full.cycle(), SidebarMode::Compact);
        assert_eq!(SidebarMode::Compact.cycle(), SidebarMode::Hidden);
        assert_eq!(SidebarMode::Hidden.cycle(), SidebarMode::Full);
    }

    #[test]
    fn sidebar_toggle_is_direct_and_recovers_compat_compact_state() {
        assert_eq!(SidebarMode::Full.toggle(), SidebarMode::Hidden);
        assert_eq!(SidebarMode::Hidden.toggle(), SidebarMode::Full);
        assert_eq!(SidebarMode::Compact.toggle(), SidebarMode::Full);
    }

    #[test]
    fn sidebar_mode_parser_accepts_structured_json() {
        assert_eq!(
            parse_sidebar_mode(r#"{ "sidebar_mode": "compact", "other": true }"#),
            Some(SidebarMode::Compact)
        );
        assert_eq!(parse_sidebar_mode("not-json"), None);
        assert_eq!(parse_sidebar_mode(r#"{"sidebar_mode":"wide"}"#), None);
    }

    #[test]
    fn visible_files_filter_name_and_path_consistently() {
        let paths = vec!["src/main.rs".to_string(), "tests/sidebar.rs".to_string()];
        let expanded = HashSet::new();

        let matches = visible_file_entries(&paths, &expanded, "sidebar");

        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].2, "tests/sidebar.rs");
    }
}

/// 输入历史按项目分文件（模块注释的 seed 语义）：纯函数面——slug 稳定性、
/// 文件命名、单文件读取的降级/裁剪。注入路径的往返在 app/tests.rs。
#[cfg(test)]
mod history_scoping_tests {
    use super::{history_file_name, history_slug, read_history_at, INPUT_HISTORY_CAP};

    #[test]
    fn slug_is_stable_and_project_distinct() {
        let a = history_slug("D:/work/dtcode");
        assert_eq!(a, history_slug("D:/work/dtcode"), "同项目稳定");
        assert_eq!(a.len(), 16, "SHA-256 前 8 字节 = 16 hex");
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, history_slug("D:/work/other"), "不同项目不同 slug");
    }

    #[test]
    fn file_name_scopes_by_project_and_falls_back_to_legacy() {
        assert_eq!(
            history_file_name(Some("D:/work/dtcode")),
            std::path::PathBuf::from(format!(
                "input_history_{}.json",
                history_slug("D:/work/dtcode")
            ))
        );
        assert_eq!(
            history_file_name(None),
            std::path::PathBuf::from("input_history.json"),
            "无项目身份 → 旧全局文件"
        );
    }

    #[test]
    fn read_missing_and_corrupt_files_degrade_to_empty() {
        let missing = std::env::temp_dir().join("tui-hist-nonexistent-文件.json");
        assert_eq!(read_history_at(&missing), Vec::<String>::new());

        let corrupt = std::env::temp_dir().join("tui-hist-corrupt-scoping.json");
        std::fs::write(&corrupt, "][ not json ][").unwrap();
        let loaded = read_history_at(&corrupt);
        let _ = std::fs::remove_file(&corrupt);
        assert_eq!(loaded, Vec::<String>::new());
    }

    #[test]
    fn read_trims_to_cap_and_drops_empty_entries() {
        let path = std::env::temp_dir().join("tui-hist-cap-scoping.json");
        // 150 条（每 5 条混 1 条空）：裁剪与过滤都要被触发。
        let many: Vec<String> = (0..150)
            .map(|i| {
                if i % 5 == 0 {
                    String::new()
                } else {
                    format!("第{i}条")
                }
            })
            .collect();
        std::fs::write(&path, serde_json::to_string(&many).unwrap()).unwrap();

        let loaded = read_history_at(&path);
        let _ = std::fs::remove_file(&path);

        // 先裁剪到最近 100（含空条），再过滤空条：50..149 里每 5 条 1 空
        // （50,55,…,145 共 20 条）→ 100 − 20 = 80。
        assert_eq!(loaded.len(), INPUT_HISTORY_CAP - 20);
        assert!(loaded.iter().all(|s| !s.is_empty()));
        assert_eq!(loaded.last().map(String::as_str), Some("第149条"));
    }
}
