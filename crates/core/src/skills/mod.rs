//! Skills system: load SKILL.md files with YAML frontmatter.
//!
//! Template expansion protocol (軚量对标参仓 `atomcode-core/src/skill.rs`):
//! 1. `$ARGUMENTS[N]` → positional argument by 0-based index
//! 2. `$N`            → shorthand for `$ARGUMENTS[N]` (digit boundary-aware)
//! 3. `$ARGUMENTS`    → all arguments (appended as `ARGUMENTS: …` if template has no placeholder)
//! 4. `${CLAUDE_SESSION_ID}` → `DTCLOUD_CODE_SESSION_ID` env var (agent exports it on run)
//! 5. `${CLAUDE_SKILL_DIR}`  → absolute path of the skill's directory
//! 6. `` !`command` ``       → preprocess: run shell command, insert trimmed stdout
//!
//! The expansion helpers (`replace_positional_short`, `expand_shell_injections`,
//! `run_shell_command`, `current_session_id`) live in `skills/expand.rs`.

mod expand;
use expand::{current_session_id, expand_shell_injections, replace_positional_short};

#[cfg(test)]
mod tests;

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
/// Frontmatter multi-field protocol (軚量对标参仓 `atomcode-core/src/skill.rs`):
/// `disable_model_invocation` / `user_invocable` / `argument_hint` /
/// `allowed_tools` are parsed from YAML frontmatter and stored verbatim.
/// Per-skill tool ACL enforcement is 档B 后续重型 (this档A only parses +
/// stores; wiring `allowed_tools` into the permission gate is a heavy agent
/// run loop change left for later).
#[derive(Debug, Clone, Deserialize)]
pub struct Skill {
    /// Skill name (from frontmatter or filename), normalized lowercase +
    /// `/`→`-`, possibly namespaced as `foo:bar`.
    #[serde(default)]
    pub name: String,
    /// Human-readable description (frontmatter > first paragraph of template).
    #[serde(default)]
    pub description: String,
    /// The prompt template body (after frontmatter).
    #[serde(default)]
    pub template: String,
    /// Directory containing the skill file (used for `${CLAUDE_SKILL_DIR}`).
    /// Defaults to "." for skills parsed from raw content without a real file.
    #[serde(default = "default_skill_dir")]
    pub skill_dir: PathBuf,
    /// If true, hidden from the model's context — user must invoke manually
    /// via `/name`. Defaults false (model may auto-invoke).
    #[serde(default)]
    pub disable_model_invocation: bool,
    /// If false, hidden from the `/` menu — model can still invoke
    /// automatically. Defaults true (user-invocable).
    #[serde(default = "default_user_invocable")]
    pub user_invocable: bool,
    /// Autocomplete hint shown next to the skill name, e.g. "[issue-number]".
    #[serde(default)]
    pub argument_hint: Option<String>,
    /// Tools auto-approved when this skill is active (space or comma
    /// delimited in frontmatter). Parsed + stored only; enforcement is
    /// 档B 后续重型.
    #[serde(default)]
    pub allowed_tools: Vec<String>,
}

fn default_skill_dir() -> PathBuf {
    PathBuf::from(".")
}

fn default_user_invocable() -> bool {
    true
}

/// Registry of loaded skills.
///
/// `BTreeMap` (not `HashMap`) so iteration order is deterministic (sorted by
/// name). The skill list is injected into the system prompt; a stable order
/// keeps the prompt prefix byte-identical across process launches, which is
/// required for provider-side prompt-prefix caching to hit (对标参仓
/// `skill_iteration_is_deterministic_sorted_order`).
#[derive(Debug, Default, Clone)]
pub struct SkillRegistry {
    skills: BTreeMap<String, Skill>,
}

impl SkillRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load skills from both a caller-supplied home directory (treated as
    /// `~/.dtcloud-code/skills/`) and the current working directory
    /// (treated as `./.dtcloud-code/skills/`). Loose skills share the
    /// synthetic `skills:` namespace so they're visually distinguishable
    /// from built-in slash commands (对标参仓 `LOOSE_NS`).
    ///
    /// Exists so tests can pass a temp `HOME` and `cwd` instead of mutating
    /// the process-global env (which is racy across parallel test binaries).
    pub fn load_all_from(&mut self, home: &Path, cwd: &Path) {
        // 无 config 调用方：兼容目录全开（保持旧行为）
        self.load_all_from_with_compat(
            home,
            cwd,
            &dtcloud_code_config::SkillCompatConfig::default(),
        );
    }

    /// 与 `load_all_from` 相同，但按 `SkillCompatConfig` 的开关决定是否扫描
    /// 外部生态（OpenCode / Claude / Agents）的 skills 目录。用户在 config.toml
    /// 里设 `[skill_compat] opencode = false` 等即可关闭对应目录的扫描。
    pub fn load_all_from_with_compat(
        &mut self,
        home: &Path,
        cwd: &Path,
        compat: &dtcloud_code_config::SkillCompatConfig,
    ) {
        self.load_all_from_with_compat_gated(home, cwd, compat, true);
    }

    /// [`load_all_from_with_compat`] 的可控内核。
    ///
    /// `include_project = false` 时跳过**项目层**的 skills（含 `.dtcloud-code/
    /// skills` 与项目级兼容目录），只保留 builtin + 用户级 + 全局兼容目录。
    /// 生产路径 [`Self::load_all`] 按工作区信任状态决定这一位；测试传 `true`
    /// 以保持既有断言（测试本来就把临时目录当受信工作区）。
    ///
    /// 为什么要区分：项目 skills 的 `SKILL.md` 可以带 `allowed-tools` 授予工具
    /// 权限（经 `use_skill` 的 skill-acl 出口生效），克隆一个陌生仓库就等于让
    /// 它的作者替我们授权工具——必须与 hooks / MCP 同属一道信任闸门。
    pub fn load_all_from_with_compat_gated(
        &mut self,
        home: &Path,
        cwd: &Path,
        compat: &dtcloud_code_config::SkillCompatConfig,
        include_project: bool,
    ) {
        // 1. 先加载预装 skills（builtin: 命名空间）
        self.load_builtin();

        // 2. 再加载用户 skills（skills: 命名空间，可覆盖 builtin）
        const LOOSE_NS: Option<&str> = Some("skills");
        let global_dir = home.join(".dtcloud-code").join("skills");
        self.load_from_dir(&global_dir, LOOSE_NS);
        if include_project {
            let project_dir = cwd.join(".dtcloud-code").join("skills");
            self.load_from_dir(&project_dir, LOOSE_NS);
        }

        // 3. 兼容 OpenCode/Claude Code/Agents 目录（受 skill_compat 开关控制）
        self.load_compat_dirs(home, cwd, compat, include_project);
    }

    /// 从编译时嵌入的 builtin_skills/ 加载预装 skills。
    /// 使用 `builtin:` 命名空间，区别于用户 `skills:` 命名空间。
    /// 用户同名 skill 会覆盖预装版本（因为 builtin 先加载）。
    pub fn load_builtin(&mut self) {
        use crate::builtin_skills::BuiltinSkills;
        const BUILTIN_NS: Option<&str> = Some("builtin");

        for (path, content) in BuiltinSkills::get_all() {
            // 路径格式: "dtcloud-module/SKILL.md"
            // 提取 skill 目录名作为 name_from_file（目录即 skill 名）
            let name_from_file = Path::new(&path)
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .unwrap_or("unknown");

            // 验证 skill name
            if let Err(e) = validate_skill_name(name_from_file) {
                eprintln!("[builtin-skills] 跳过 {path}: {e}");
                continue;
            }

            let skill_dir = Path::new(&path)
                .parent()
                .map(|p| PathBuf::from(p.as_os_str()))
                .unwrap_or_else(|| PathBuf::from("."));

            let skill = Self::parse_skill_content_with_dir(
                &content,
                name_from_file,
                &skill_dir,
                BUILTIN_NS,
            );
            self.skills.insert(skill.name.clone(), skill);
        }
    }

    /// 扫描外部生态的 skills 目录（OpenCode / Claude Code / Agents）。
    /// 每类目录受 `SkillCompatConfig` 对应开关控制（默认全开）。
    fn load_compat_dirs(
        &mut self,
        home: &Path,
        cwd: &Path,
        compat: &dtcloud_code_config::SkillCompatConfig,
        include_project: bool,
    ) {
        const LOOSE_NS: Option<&str> = Some("skills");

        // 项目级兼容目录（未受信工作区整层跳过：它们和 .dtcloud-code/skills
        // 一样是「克隆来的仓库自带的 skills」）
        if include_project {
            let project_compat: [(PathBuf, bool); 4] = [
                (cwd.join(".opencode").join("skills"), compat.opencode),
                (cwd.join(".claude").join("skills"), compat.claude),
                (cwd.join(".agents").join("skills"), compat.agents),
                (cwd.join(".atomcode").join("skills"), compat.atomcode),
            ];
            for (dir, enabled) in &project_compat {
                if *enabled {
                    self.load_from_dir(dir, LOOSE_NS);
                }
            }
        }

        // 全局兼容目录
        let global_compat: [(PathBuf, bool); 4] = [
            (
                home.join(".config").join("opencode").join("skills"),
                compat.opencode,
            ),
            (home.join(".claude").join("skills"), compat.claude),
            (home.join(".agents").join("skills"), compat.agents),
            (home.join(".atomcode").join("skills"), compat.atomcode),
        ];
        for (dir, enabled) in &global_compat {
            if *enabled {
                self.load_from_dir(dir, LOOSE_NS);
            }
        }
    }

    /// Load skills from both global and project directories.
    pub fn load_all(&mut self) {
        // Global: ~/.dtcloud-code/skills/
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        // Project: .dtcloud-code/skills/ (relative to cwd)
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        // 读取 config.toml 的 [skill_compat] 开关，控制是否扫描外部生态目录。
        let compat = dtcloud_code_config::loader::load_or_auto(None).skill_compat;
        // 项目 skills 属于项目可执行面（SKILL.md 的 allowed-tools 会授予工具
        // 权限）：未受信或内容指纹不一致时整层跳过，用户级 / builtin 不受影响。
        let include_project = dtcloud_code_config::trust::workspace_is_trusted(&cwd);
        if !include_project && Self::project_skills_present(&cwd) {
            dtcloud_code_config::trust::note_blocked_once(
                dtcloud_code_config::trust::trust_status(&cwd),
            );
        }
        self.load_all_from_with_compat_gated(&home, &cwd, &compat, include_project);
    }

    /// 项目层是否真的带了 skills（决定「已停用」提示要不要打，避免空目录刷屏）。
    fn project_skills_present(cwd: &Path) -> bool {
        [
            ".dtcloud-code",
            ".opencode",
            ".claude",
            ".agents",
            ".atomcode",
        ]
        .iter()
        .any(|dir| cwd.join(dir).join("skills").exists())
    }

    /// Load skills from a directory of SKILL.md files, applying a namespace
    /// prefix (`namespace:base`) to each registered name. `namespace = None`
    /// means loose (no prefix). Namespaced skills are addressable as
    /// `foo:bar` from callers; the bare `bar` fallback in `get` resolves
    /// ambiguously when more than one namespace holds `bar`.
    pub fn load_from_dir(&mut self, dir: &Path, namespace: Option<&str>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(e) => e,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                // Check for SKILL.md inside.
                let skill_file = path.join("SKILL.md");
                if skill_file.exists() {
                    if let Some(skill) = Self::parse_skill_file(&skill_file, namespace) {
                        self.skills.insert(skill.name.clone(), skill);
                    }
                }
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                if let Some(skill) = Self::parse_skill_file(&path, namespace) {
                    self.skills.insert(skill.name.clone(), skill);
                }
            }
        }
    }

    /// Parse a SKILL.md file with optional YAML frontmatter.
    /// Rejects malformed skill names (invalid chars, length, consecutive
    /// delimiters) by returning `None` —对标参仓 `validate_skill_name` gate.
    fn parse_skill_file(path: &Path, namespace: Option<&str>) -> Option<Skill> {
        let content = std::fs::read_to_string(path).ok()?;
        let name_from_file = path.file_stem()?.to_str()?.to_string();
        validate_skill_name(&name_from_file).ok()?;
        let skill_dir = path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        Some(Self::parse_skill_content_with_dir(
            &content,
            &name_from_file,
            &skill_dir,
            namespace,
        ))
    }

    /// Parse skill content (with optional YAML frontmatter) into a Skill struct.
    /// Public for testing — separate parsing from IO.
    /// Records `skill_dir = "."` (caller supplied no real file), namespace = None.
    #[cfg(test)]
    pub(crate) fn parse_skill_content(content: &str, name_from_file: &str) -> Skill {
        Self::parse_skill_content_with_dir(content, name_from_file, Path::new("."), None)
    }

    /// Parse skill content with an explicit skill_dir (for `${CLAUDE_SKILL_DIR}`)
    /// and an optional namespace prefix applied to the registered name.
    pub(crate) fn parse_skill_content_with_dir(
        content: &str,
        name_from_file: &str,
        skill_dir: &Path,
        namespace: Option<&str>,
    ) -> Skill {
        let skill_dir = skill_dir.to_path_buf();
        // Check for YAML frontmatter (between --- delimiters).
        if let Some(stripped) = content.strip_prefix("---") {
            if let Some(end) = stripped.find("---") {
                let frontmatter = &stripped[..end];
                let body = stripped[end + 3..].trim().to_string();

                // Parse frontmatter as simple key: value (对标参仓 `parse_frontmatter`).
                let mut name = name_from_file.to_string();
                let mut description = String::new();
                let mut disable_model_invocation = false;
                let mut user_invocable = true;
                let mut argument_hint: Option<String> = None;
                let mut allowed_tools: Vec<String> = Vec::new();

                for line in frontmatter.lines() {
                    let line = line.trim();
                    if let Some(rest) = line.strip_prefix("name:") {
                        let v = rest.trim().trim_matches('"').trim_matches('\'');
                        if !v.is_empty() {
                            name = v.to_string();
                        }
                    } else if let Some(rest) = line.strip_prefix("description:") {
                        description = rest.trim().trim_matches('"').trim_matches('\'').to_string();
                    } else if let Some(rest) = line
                        .strip_prefix("disable-model-invocation:")
                        .or_else(|| line.strip_prefix("disable_model_invocation:"))
                    {
                        disable_model_invocation = rest.trim() == "true";
                    } else if let Some(rest) = line
                        .strip_prefix("user-invocable:")
                        .or_else(|| line.strip_prefix("user_invocable:"))
                    {
                        user_invocable = rest.trim() != "false";
                    } else if let Some(rest) = line
                        .strip_prefix("argument-hint:")
                        .or_else(|| line.strip_prefix("argument_hint:"))
                    {
                        let v = rest.trim().trim_matches('"').trim_matches('\'');
                        if !v.is_empty() {
                            argument_hint = Some(v.to_string());
                        }
                    } else if let Some(rest) = line
                        .strip_prefix("allowed-tools:")
                        .or_else(|| line.strip_prefix("allowed_tools:"))
                    {
                        // AgentSkills spec: space-delimited; also accept comma for CC compat.
                        allowed_tools = rest
                            .split([' ', ','])
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect();
                    }
                }

                let description = if description.is_empty() {
                    first_paragraph(&body)
                } else {
                    description
                };

                return Skill {
                    name: make_name(&name, namespace),
                    description,
                    template: body,
                    skill_dir,
                    disable_model_invocation,
                    user_invocable,
                    argument_hint,
                    allowed_tools,
                };
            }
        }

        // No frontmatter — use first paragraph as description.
        let description = first_paragraph(content);
        let template = content.to_string();

        Skill {
            name: make_name(name_from_file, namespace),
            description,
            template,
            skill_dir,
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        }
    }

    /// Look up a skill by name. Normalizes the input (lowercase + `/`→`-`)
    /// so callers can pass names in any case. Falls back to a unique
    /// `*:name` suffix match when the exact name misses AND the request is
    /// unqualified (对标参仓 `get`). Returns `None` when more than one
    /// namespace would match the bare name — silent-pick-the-first would
    /// mask real ambiguity.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Skill> {
        let normalized = normalize_skill_name(name);
        if let Some(s) = self.skills.get(&normalized) {
            return Some(s);
        }
        // Only run the fallback when the request is unqualified. A
        // qualified-but-missing lookup (`foo:bar` typo'd as `foo:baz`)
        // should fail loudly, not silently rebind to some other namespace.
        if normalized.contains(':') {
            return None;
        }
        let suffix = format!(":{normalized}");
        let mut hits = self.skills.iter().filter(|(k, _)| k.ends_with(&suffix));
        let first = hits.next()?;
        if hits.next().is_some() {
            // Ambiguous — the bare name maps to multiple namespaces. Refuse.
            return None;
        }
        Some(first.1)
    }

    /// Resolve a skill with arguments using the full expansion protocol
    /// (对标参仓 `Skill::expand`)。session_id 优先取 task_local（`Agent::run`
    /// 作用域内），回退 `DTCLOUD_CODE_SESSION_ID` env var，用于 `${CLAUDE_SESSION_ID}` 替换。
    ///
    /// Versus legacy `resolve_legacy`: this supports `$ARGUMENTS[N]` positional,
    /// `$N` shorthand, `${CLAUDE_SESSION_ID}`, `${CLAUDE_SKILL_DIR}`, and
    /// `` !`cmd` `` shell pre-injection in addition to plain `$ARGUMENTS`.
    /// Lookup goes through `get` (normalize + namespace suffix fallback).
    #[must_use]
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let session_id = current_session_id();
        self.resolve_with_session(name, arguments, &session_id)
    }

    /// 与 [`resolve`](Self::resolve) 相同，但 session_id 由调用方显式提供。
    /// 供 `resolve_async` 在离开 task_local 作用域前捕获后传入 spawn_blocking。
    #[must_use]
    pub fn resolve_with_session(
        &self,
        name: &str,
        arguments: &str,
        session_id: &str,
    ) -> Option<String> {
        let skill = self.get(name)?;
        Some(expand_template(
            &skill.template,
            arguments,
            session_id,
            &skill.skill_dir,
        ))
    }

    /// Async variant of [`resolve`](Self::resolve). Skill templates may embed
    /// `` !`cmd` `` shell pre-injections, which run a child process
    /// synchronously inside `expand_template`. That would block the tokio
    /// worker thread for the duration of `cmd` (a `` !`sleep 60` `` stalls the
    /// whole runtime). We offload `resolve` to `spawn_blocking` and cap it at
    /// 15 s so a hung command can't wedge the agent.
    pub async fn resolve_async(&self, name: &str, arguments: &str) -> Option<String> {
        // 在离开 task_local 作用域前捕获 session_id（spawn_blocking 不继承 task_local）。
        let session_id = current_session_id();
        let this = self.clone();
        let name = name.to_string();
        let arguments = arguments.to_string();
        tokio::time::timeout(std::time::Duration::from_secs(15), async move {
            tokio::task::spawn_blocking(move || {
                this.resolve_with_session(&name, &arguments, &session_id)
            })
            .await
            .ok()
            .flatten()
        })
        .await
        .ok()
        .flatten()
    }

    /// List all skills (sorted by name — `BTreeMap` gives deterministic order).
    #[must_use]
    pub fn list(&self) -> Vec<&Skill> {
        self.skills.values().collect()
    }

    /// Skills visible in the `/` menu (user-invocable).
    #[must_use]
    pub fn user_invocable(&self) -> Vec<&Skill> {
        self.skills.values().filter(|s| s.user_invocable).collect()
    }

    /// Skills that the model may invoke automatically.
    #[must_use]
    pub fn invocable_by_llm(&self) -> Vec<&Skill> {
        self.skills
            .values()
            .filter(|s| !s.disable_model_invocation)
            .collect()
    }
}

/// Extract a description from the first non-empty paragraph of the template
/// that isn't a markdown heading, used as a fallback when `description` is
/// absent in frontmatter (对标参仓 `first_paragraph`).
fn first_paragraph(template: &str) -> String {
    template
        .lines()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .unwrap_or("")
        .trim()
        .to_string()
}

// ---------------------------------------------------------------------------
// Name normalization + namespace helpers (对标参仓 `validate_skill_name` /
// `normalize_skill_name` / `make_name`)
// ---------------------------------------------------------------------------

/// Validate a skill name: 1-64 chars, only letters/digits/hyphens/underscores/
/// slashes, no leading/trailing slash or hyphen, no `//` or `--`.
fn validate_skill_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 {
        return Err(format!("skill name '{name}' must be 1-64 characters"));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c.is_ascii_digit() || c == '-' || c == '_' || c == '/')
    {
        return Err(format!(
            "skill name '{name}' must contain only letters, digits, hyphens, slashes, and underscores"
        ));
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err(format!(
            "skill name '{name}' must not start or end with a slash"
        ));
    }
    if name.contains("//") {
        return Err(format!(
            "skill name '{name}' must not contain consecutive slashes"
        ));
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err(format!(
            "skill name '{name}' must not start or end with a hyphen"
        ));
    }
    if name.contains("--") {
        return Err(format!(
            "skill name '{name}' must not contain consecutive hyphens"
        ));
    }
    Ok(())
}

/// Normalize a skill name for internal storage: lowercase all letters and
/// replace `/` with `-` so names are filesystem-safe and don't collide with
/// the namespace separator `:` (对标参仓 `normalize_skill_name`).
fn normalize_skill_name(name: &str) -> String {
    name.to_ascii_lowercase().replace('/', "-")
}

/// Build the registered key: `namespace:base` when namespaced, else just
/// the normalized base. The namespace is lowercased; the base is normalized.
fn make_name(base: &str, namespace: Option<&str>) -> String {
    match namespace {
        Some(ns) => format!("{}:{}", ns.to_ascii_lowercase(), normalize_skill_name(base)),
        None => normalize_skill_name(base),
    }
}

/// Expand a skill template applying all substitutions in order
/// (对标参仓 `Skill::expand`)：
///
/// 1. `$ARGUMENTS[N]` → positional argument by 0-based index
/// 2. `$N`            → shorthand for `$ARGUMENTS[N]` (digit boundary-aware)
/// 3. `$ARGUMENTS`    → all arguments (appended as `ARGUMENTS: …` if template
///    has no `$ARGUMENTS` placeholder at all and arguments non-empty)
/// 4. `${CLAUDE_SESSION_ID}` → the provided session id
/// 5. `${CLAUDE_SKILL_DIR}`  → absolute path of the skill's directory
/// 6. `` !`command` ``       → preprocess: run shell command, insert trimmed stdout
pub(crate) fn expand_template(
    template: &str,
    arguments: &str,
    session_id: &str,
    skill_dir: &Path,
) -> String {
    let positional: Vec<&str> = arguments.split_whitespace().collect();
    let mut result = template.to_string();

    // 1. $ARGUMENTS[N]
    for (i, arg) in positional.iter().enumerate() {
        result = result.replace(&format!("$ARGUMENTS[{i}]"), arg);
    }

    // 2. $N shorthand — only when not followed by another digit
    for (i, arg) in positional.iter().enumerate() {
        result = replace_positional_short(&result, i, arg);
    }

    // 3. $ARGUMENTS — check ORIGINAL template (not `result`): `$ARGUMENTS[N]`
    //    starts with `$ARGUMENTS` so this treats positional-bracket templates as
    //    "handled" and avoids the append fallback. Templates using only `$N`
    //    shorthand (no `$ARGUMENTS`) still get the full args appended so the
    //    model can see them.
    if template.contains("$ARGUMENTS") {
        result = result.replace("$ARGUMENTS", arguments);
    } else if !arguments.trim().is_empty() {
        result = format!("{}\n\nARGUMENTS: {}", result.trim_end(), arguments);
    }

    // 4. ${CLAUDE_SESSION_ID}
    result = result.replace("${CLAUDE_SESSION_ID}", session_id);

    // 5. ${CLAUDE_SKILL_DIR}
    result = result.replace("${CLAUDE_SKILL_DIR}", &skill_dir.to_string_lossy());

    // 6. !`command` → shell pre-injection
    result = expand_shell_injections(&result);

    result
}
