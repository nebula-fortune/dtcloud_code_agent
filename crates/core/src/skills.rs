//! Skills system: load SKILL.md files with YAML frontmatter.
//!
//! Template expansion protocol (軚量对标参仓 `atomcode-core/src/skill.rs`):
//! 1. `$ARGUMENTS[N]` → positional argument by 0-based index
//! 2. `$N`            → shorthand for `$ARGUMENTS[N]` (digit boundary-aware)
//! 3. `$ARGUMENTS`    → all arguments (appended as `ARGUMENTS: …` if template has no placeholder)
//! 4. `${CLAUDE_SESSION_ID}` → `DTCLOUD_CODE_SESSION_ID` env var (agent exports it on run)
//! 5. `${CLAUDE_SKILL_DIR}`  → absolute path of the skill's directory
//! 6. `` !`command` ``       → preprocess: run shell command, insert trimmed stdout

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A skill definition loaded from a SKILL.md file.
///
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
        // 1. 先加载预装 skills（builtin: 命名空间）
        self.load_builtin();

        // 2. 再加载用户 skills（skills: 命名空间，可覆盖 builtin）
        const LOOSE_NS: Option<&str> = Some("skills");
        let global_dir = home.join(".dtcloud-code").join("skills");
        self.load_from_dir(&global_dir, LOOSE_NS);
        let project_dir = cwd.join(".dtcloud-code").join("skills");
        self.load_from_dir(&project_dir, LOOSE_NS);

        // 3. 兼容 OpenCode/Claude Code/Agents 目录（受 skill_compat 开关控制）
        self.load_compat_dirs(home, cwd, compat);
    }

    /// 从编译时嵌入的 builtin_skills/ 加载预装 skills。
    /// 使用 `builtin:` 命名空间，区别于用户 `skills:` 命名空间。
    /// 用户同名 skill 会覆盖预装版本（因为 builtin 先加载）。
    pub fn load_builtin(&mut self) {
        use crate::builtin_skills::BuiltinSkills;
        const BUILTIN_NS: Option<&str> = Some("builtin");

        for (path, content) in BuiltinSkills::get_all() {
            // 路径格式: "dtcloud-module-dev/SKILL.md"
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
    ) {
        const LOOSE_NS: Option<&str> = Some("skills");

        // 项目级兼容目录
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
        self.load_all_from_with_compat(&home, &cwd, &compat);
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
                    } else if let Some(rest) = line.strip_prefix("disable-model-invocation:") {
                        disable_model_invocation = rest.trim() == "true";
                    } else if let Some(rest) = line.strip_prefix("user-invocable:") {
                        user_invocable = rest.trim() != "false";
                    } else if let Some(rest) = line.strip_prefix("argument-hint:") {
                        let v = rest.trim().trim_matches('"').trim_matches('\'');
                        if !v.is_empty() {
                            argument_hint = Some(v.to_string());
                        }
                    } else if let Some(rest) = line.strip_prefix("allowed-tools:") {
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
        let suffix = format!(":{}", normalized);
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

/// 读取当前 session_id：优先 task_local（`Agent::run` 作用域内），回退 env var。
/// 替代各处直接读 `DTCLOUD_CODE_SESSION_ID`，统一并发安全的行为。
fn current_session_id() -> String {
    crate::SESSION_ID
        .try_get()
        .unwrap_or_else(|_| std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_default())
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
        return Err(format!("skill name '{}' must be 1-64 characters", name));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphabetic() || c.is_ascii_digit() || c == '-' || c == '_' || c == '/')
    {
        return Err(format!(
            "skill name '{}' must contain only letters, digits, hyphens, slashes, and underscores",
            name
        ));
    }
    if name.starts_with('/') || name.ends_with('/') {
        return Err(format!(
            "skill name '{}' must not start or end with a slash",
            name
        ));
    }
    if name.contains("//") {
        return Err(format!(
            "skill name '{}' must not contain consecutive slashes",
            name
        ));
    }
    if name.starts_with('-') || name.ends_with('-') {
        return Err(format!(
            "skill name '{}' must not start or end with a hyphen",
            name
        ));
    }
    if name.contains("--") {
        return Err(format!(
            "skill name '{}' must not contain consecutive hyphens",
            name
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
        result = result.replace(&format!("$ARGUMENTS[{}]", i), arg);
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

/// Replace `$N` (where N matches `n`) only when the character immediately after
/// is not a digit — so `$1` does not accidentally match inside `$10`.
fn replace_positional_short(s: &str, n: usize, replacement: &str) -> String {
    let pattern = format!("${}", n);
    let pat = pattern.as_bytes();
    let src = s.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;

    while i < src.len() {
        if src[i..].starts_with(pat) {
            let after = i + pat.len();
            let next_is_digit = src.get(after).map(|b| b.is_ascii_digit()).unwrap_or(false);
            if !next_is_digit {
                out.extend_from_slice(replacement.as_bytes());
                i += pat.len();
                continue;
            }
        }
        out.push(src[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Find all `` !`…` `` occurrences, execute them via `sh -c`, and substitute
/// their trimmed stdout in-place. Stops on unclosed backtick (leaves as-is).
fn expand_shell_injections(template: &str) -> String {
    let mut result = template.to_string();

    while let Some(start) = result.find("!`") {
        let search_from = start + 2;
        let Some(rel_end) = result[search_from..].find('`') else {
            break; // unclosed — leave as-is
        };
        let end = search_from + rel_end;
        let cmd = result[search_from..end].to_string();
        let output = run_shell_command(&cmd);
        result = format!("{}{}{}", &result[..start], output, &result[end + 1..]);
    }

    result
}

fn run_shell_command(cmd: &str) -> String {
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd);
    match command.output() {
        Ok(out) => {
            let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr);
                if !stderr.trim().is_empty() {
                    s.push('\n');
                    s.push_str(stderr.trim());
                }
            }
            // Trim trailing whitespace so inline substitution looks clean
            s.trim_end().to_string()
        }
        Err(e) => format!("[error: {}]", e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_skill_with_frontmatter() {
        let content =
            "---\nname: test-skill\ndescription: A test skill\n---\n\nDo something with $ARGUMENTS";
        let skill = SkillRegistry::parse_skill_content(content, "filename");
        assert_eq!(skill.name, "test-skill");
        assert_eq!(skill.description, "A test skill");
        assert!(skill.template.contains("$ARGUMENTS"));
    }

    #[test]
    fn test_parse_skill_without_frontmatter() {
        let content = "# My Skill\n\nJust a plain template";
        let skill = SkillRegistry::parse_skill_content(content, "my-skill");
        assert_eq!(skill.name, "my-skill");
        // first_paragraph skips the heading line, returns the first body paragraph.
        assert_eq!(skill.description, "Just a plain template");
        assert_eq!(skill.template, content);
    }

    #[test]
    fn test_parse_skill_empty() {
        let skill = SkillRegistry::parse_skill_content("", "empty");
        assert_eq!(skill.name, "empty");
        assert!(skill.description.is_empty());
    }

    #[test]
    fn test_parse_skill_frontmatter_quoted_values() {
        let content = "---\nname: \"quoted-name\"\ndescription: \"Quoted description\"\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.name, "quoted-name");
        assert_eq!(skill.description, "Quoted description");
    }

    #[test]
    fn test_skill_registry_new() {
        let reg = SkillRegistry::new();
        assert!(reg.list().is_empty());
    }

    #[test]
    fn test_skill_resolve_arguments() {
        let mut reg = SkillRegistry::new();
        let skill = Skill {
            name: "test".into(),
            description: "desc".into(),
            template: "Do: $ARGUMENTS".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("test".into(), skill);
        // resolve() reads DTCLOUD_CODE_SESSION_ID — ensure deterministic state.
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let resolved = reg.resolve("test", "my args").unwrap();
        assert_eq!(resolved, "Do: my args");
    }

    #[test]
    fn test_skill_resolve_nonexistent() {
        let reg = SkillRegistry::new();
        assert!(reg.resolve("nope", "x").is_none());
    }

    // --- expand protocol tests (对标参仓 skill.rs test_expand_*) ---

    #[test]
    fn test_expand_positional_brackets() {
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template(
            "First: $ARGUMENTS[0], Second: $ARGUMENTS[1]",
            "alpha beta",
            "",
            Path::new("/tmp/sk"),
        );
        assert_eq!(out, "First: alpha, Second: beta");
    }

    #[test]
    fn test_expand_positional_short() {
        // $N is 0-based: $0 = first arg, $1 = second (对标参仓 enumerate i).
        // Template uses only $N shorthand (no $ARGUMENTS) → args appended
        // so the model can see them (对标参仓注释 line 55).
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("First: $0, Second: $1", "alpha beta", "", Path::new("."));
        assert_eq!(out, "First: alpha, Second: beta\n\nARGUMENTS: alpha beta");
    }

    #[test]
    fn test_expand_positional_short_no_partial_match() {
        // Boundary-aware replace: `$1` must not match inside `$10`.
        // Here only one positional arg ("alpha") is given, so only `$0` is
        // substituted; `$1` survives (no second arg) and thus `$10` stays
        // intact (the `0` is a literal trailing char, not part of `$1`).
        // Args appended (no $ARGUMENTS placeholder).
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Value: $10", "alpha", "", Path::new("."));
        assert_eq!(out, "Value: $10\n\nARGUMENTS: alpha");
    }

    #[test]
    fn test_expand_positional_bracket_out_of_range() {
        // `$ARGUMENTS[3]` with only 2 args: placeholder survives untouched
        // (对标参仓 — no panic, missing positional left as-is).
        // BUT `$ARGUMENTS` substring matches step 3 replace → args inserted,
        // turning `$ARGUMENTS[3]` into `<args>[3]`.
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Three: $ARGUMENTS[3]", "alpha beta", "", Path::new("."));
        assert_eq!(out, "Three: alpha beta[3]");
    }

    #[test]
    fn test_expand_no_placeholder_with_args() {
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Just a body", "my args", "", Path::new("."));
        assert_eq!(out, "Just a body\n\nARGUMENTS: my args");
    }

    #[test]
    fn test_expand_no_placeholder_no_args() {
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Just a body", "", "", Path::new("."));
        assert_eq!(out, "Just a body");
    }

    #[test]
    fn test_expand_session_id() {
        let out = expand_template(
            "Session is ${CLAUDE_SESSION_ID}",
            "",
            "abc-123",
            Path::new("."),
        );
        assert_eq!(out, "Session is abc-123");
    }

    #[test]
    fn test_expand_skill_dir() {
        let out = expand_template(
            "Dir is ${CLAUDE_SKILL_DIR}",
            "",
            "",
            Path::new("/home/me/.dtcloud-code/skills/greet"),
        );
        assert_eq!(out, "Dir is /home/me/.dtcloud-code/skills/greet");
    }

    #[test]
    fn test_expand_shell_injection() {
        // `echo hi` should produce "hi" inline.
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Result: !`echo hi` end", "", "", Path::new("."));
        assert_eq!(out, "Result: hi end");
    }

    #[test]
    fn test_expand_shell_injection_multiple() {
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("!`echo a` and !`echo b`", "", "", Path::new("."));
        assert_eq!(out, "a and b");
    }

    #[test]
    fn test_expand_shell_injection_unclosed_leaves_as_is() {
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template("Oops: !`echo unclosed", "", "", Path::new("."));
        assert_eq!(out, "Oops: !`echo unclosed");
    }

    #[test]
    fn test_expand_shell_injection_includes_stderr_on_failure() {
        // Failing command writes to stderr — should be appended (trimmed).
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let out = expand_template(
            "!`sh -c 'echo out; echo err >&2; exit 1'`",
            "",
            "",
            Path::new("."),
        );
        // stdout first ("out"), then stderr appended after newline.
        assert!(out.contains("out"), "got: {out}");
        assert!(out.contains("err"), "got: {out}");
    }

    #[test]
    fn test_expand_full_protocol_order() {
        // Exercise all 6 substitutions in one template to verify ordering.
        // $N is 0-based: $0 = first arg ("first"), $ARGUMENTS[0] = same.
        let out = expand_template(
            "pos=$ARGUMENTS[0] short=$0 all=$ARGUMENTS sid=${CLAUDE_SESSION_ID} dir=${CLAUDE_SKILL_DIR} cmd=!`echo ok`",
            "first second",
            "sess-X",
            Path::new("/sk/dir"),
        );
        assert_eq!(
            out,
            "pos=first short=first all=first second sid=sess-X dir=/sk/dir cmd=ok"
        );
    }

    #[test]
    fn test_parse_skill_records_skill_dir() {
        let skill = SkillRegistry::parse_skill_content_with_dir(
            "---\nname: x\ndescription: y\n---\nbody",
            "file",
            Path::new("/custom/dir"),
            None,
        );
        assert_eq!(skill.skill_dir, PathBuf::from("/custom/dir"));
    }

    // --- frontmatter multi-field tests (阶段 23: 对标参仓 frontmatter 字段) ---

    #[test]
    fn test_frontmatter_disable_model_invocation() {
        let content = "---\nname: gated\ndisable-model-invocation: true\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert!(skill.disable_model_invocation);
        // default is false
        let plain = SkillRegistry::parse_skill_content("---\nname: open\n---\nbody", "file");
        assert!(!plain.disable_model_invocation);
    }

    #[test]
    fn test_frontmatter_user_invocable_false() {
        let content = "---\nname: hidden\nuser-invocable: false\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert!(!skill.user_invocable);
        // default is true
        let plain = SkillRegistry::parse_skill_content("---\nname: shown\n---\nbody", "file");
        assert!(plain.user_invocable);
    }

    #[test]
    fn test_frontmatter_argument_hint() {
        let content = "---\nname: ticket\nargument-hint: [issue-number]\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.argument_hint.as_deref(), Some("[issue-number]"));
        // empty hint → None
        let empty = SkillRegistry::parse_skill_content(
            "---\nname: ticket\nargument-hint: \"\"\n---\nbody",
            "file",
        );
        assert!(empty.argument_hint.is_none());
        // absent → None
        let plain = SkillRegistry::parse_skill_content("---\nname: x\n---\nbody", "file");
        assert!(plain.argument_hint.is_none());
    }

    #[test]
    fn test_frontmatter_allowed_tools_space_delimited() {
        let content = "---\nname: gated\nallowed-tools: bash read_file edit_file\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
    }

    #[test]
    fn test_frontmatter_allowed_tools_comma_delimited() {
        // CC compat: comma also accepted as delimiter.
        let content = "---\nname: gated\nallowed-tools: bash, read_file, edit_file\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
    }

    #[test]
    fn test_frontmatter_allowed_tools_mixed_delimiters() {
        let content = "---\nname: gated\nallowed-tools: bash, read_file edit_file\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.allowed_tools, vec!["bash", "read_file", "edit_file"]);
    }

    #[test]
    fn test_frontmatter_allowed_tools_empty() {
        let content = "---\nname: gated\nallowed-tools: \n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert!(skill.allowed_tools.is_empty());
    }

    #[test]
    fn test_frontmatter_description_fallback_to_first_paragraph() {
        // No description in frontmatter → first paragraph of body (non-heading).
        let content = "---\nname: x\n---\n# Heading\n\nFirst real paragraph.\n\nMore.";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.description, "First real paragraph.");
    }

    #[test]
    fn test_frontmatter_all_fields_full() {
        let content = "---\nname: \"ticket\"\ndescription: \"Handle a ticket\"\ndisable-model-invocation: true\nuser-invocable: false\nargument-hint: \"[issue]\"\nallowed-tools: bash, read_file\n---\nbody";
        let skill = SkillRegistry::parse_skill_content(content, "file");
        assert_eq!(skill.name, "ticket");
        assert_eq!(skill.description, "Handle a ticket");
        assert!(skill.disable_model_invocation);
        assert!(!skill.user_invocable);
        assert_eq!(skill.argument_hint.as_deref(), Some("[issue]"));
        assert_eq!(skill.allowed_tools, vec!["bash", "read_file"]);
    }

    // --- namespace tests (阶段 23: 对标参仓 namespace `foo:bar`) ---

    #[test]
    fn test_make_namespaced() {
        assert_eq!(make_name("bar", Some("foo")), "foo:bar");
        assert_eq!(make_name("Bar", Some("Foo")), "foo:bar"); // both lowercased
        assert_eq!(make_name("a/b", Some("foo")), "foo:a-b"); // base normalized
        assert_eq!(make_name("bar", None), "bar");
        assert_eq!(make_name("Bar", None), "bar"); // base normalized lowercase
        assert_eq!(make_name("a/b", None), "a-b");
    }

    #[test]
    fn test_normalize_skill_name() {
        assert_eq!(normalize_skill_name("UPPER"), "upper");
        assert_eq!(normalize_skill_name("a/b"), "a-b");
        assert_eq!(normalize_skill_name("a/b/c"), "a-b-c");
        // namespace separator ':' is preserved (not '/')
        assert_eq!(normalize_skill_name("foo:bar"), "foo:bar");
    }

    #[test]
    fn test_validate_skill_name_accepts_valid() {
        assert!(validate_skill_name("ok").is_ok());
        assert!(validate_skill_name("ok-name").is_ok());
        assert!(validate_skill_name("ok_name").is_ok());
        assert!(validate_skill_name("a/b").is_ok());
        assert!(validate_skill_name(&"x".repeat(64)).is_ok());
    }

    #[test]
    fn test_validate_skill_name_rejects_invalid() {
        assert!(validate_skill_name("").is_err());
        assert!(validate_skill_name(&"x".repeat(65)).is_err());
        assert!(validate_skill_name("/leading").is_err());
        assert!(validate_skill_name("trailing/").is_err());
        assert!(validate_skill_name("a//b").is_err());
        assert!(validate_skill_name("-leading").is_err());
        assert!(validate_skill_name("trailing-").is_err());
        assert!(validate_skill_name("a--b").is_err());
        assert!(validate_skill_name("bad space").is_err());
    }

    #[test]
    fn test_parse_skill_with_namespace_applies_prefix() {
        let content = "---\nname: bar\ndescription: ns skill\n---\nbody";
        let skill = SkillRegistry::parse_skill_content_with_dir(
            content,
            "file",
            Path::new("."),
            Some("foo"),
        );
        assert_eq!(skill.name, "foo:bar");
        assert_eq!(skill.description, "ns skill");
    }

    #[test]
    fn test_parse_skill_namespace_lowercased() {
        let skill = SkillRegistry::parse_skill_content_with_dir(
            "---\nname: bar\n---\nbody",
            "file",
            Path::new("."),
            Some("UPPER"),
        );
        assert_eq!(skill.name, "upper:bar");
    }

    #[test]
    fn test_parse_skill_no_namespace_no_prefix() {
        let skill = SkillRegistry::parse_skill_content_with_dir(
            "---\nname: bar\n---\nbody",
            "file",
            Path::new("."),
            None,
        );
        assert_eq!(skill.name, "bar");
    }

    // --- registry filter + get normalize/fallback tests (阶段 23) ---

    #[test]
    fn test_get_normalizes_lookup_case_and_slash() {
        let mut reg = SkillRegistry::new();
        let skill = Skill {
            name: "foo-bar".into(),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("foo-bar".into(), skill);
        assert!(reg.get("FOO-BAR").is_some());
        assert!(reg.get("foo/bar").is_some()); // '/' normalized to '-'
        assert!(reg.get("foo:bar").is_none()); // unqualified miss, no suffix fallback matches
    }

    #[test]
    fn test_get_suffix_fallback_resolves_bare_name() {
        let mut reg = SkillRegistry::new();
        let make = |ns: &str, base: &str| Skill {
            name: format!("{}:{}", ns, base),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills
            .insert("plugin:bar".into(), make("plugin", "bar"));
        // bare "bar" resolves to the unique suffix match
        assert_eq!(reg.get("bar").map(|s| s.name.as_str()), Some("plugin:bar"));
    }

    #[test]
    fn test_get_suffix_fallback_ambiguous_returns_none() {
        let mut reg = SkillRegistry::new();
        let make = |ns: &str, base: &str| Skill {
            name: format!("{}:{}", ns, base),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("a:bar".into(), make("a", "bar"));
        reg.skills.insert("b:bar".into(), make("b", "bar"));
        // bare "bar" matches two namespaces → ambiguous → refuse
        assert!(reg.get("bar").is_none());
    }

    #[test]
    fn test_get_qualified_miss_does_not_fallback() {
        let mut reg = SkillRegistry::new();
        let skill = Skill {
            name: "plugin:bar".into(),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("plugin:bar".into(), skill);
        // qualified miss (wrong namespace) fails loudly, no rebind
        assert!(reg.get("other:bar").is_none());
    }

    #[test]
    fn test_user_invocable_filter() {
        let mut reg = SkillRegistry::new();
        let make = |name: &str, uv: bool| Skill {
            name: name.into(),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: uv,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("shown".into(), make("shown", true));
        reg.skills.insert("hidden".into(), make("hidden", false));
        let names: Vec<_> = reg
            .user_invocable()
            .into_iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, vec!["shown"]);
    }

    #[test]
    fn test_invocable_by_llm_filter() {
        let mut reg = SkillRegistry::new();
        let make = |name: &str, dmi: bool| Skill {
            name: name.into(),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: dmi,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("auto".into(), make("auto", false));
        reg.skills.insert("gated".into(), make("gated", true));
        let names: Vec<_> = reg
            .invocable_by_llm()
            .into_iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(names, vec!["auto"]);
    }

    #[test]
    fn test_list_is_deterministic_sorted_order() {
        // BTreeMap gives sorted-by-key order; list() should reflect that.
        let mut reg = SkillRegistry::new();
        let make = |name: &str| Skill {
            name: name.into(),
            description: "".into(),
            template: "x".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills.insert("zebra".into(), make("zebra"));
        reg.skills.insert("alpha".into(), make("alpha"));
        reg.skills.insert("mid".into(), make("mid"));
        let names: Vec<_> = reg.list().into_iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "mid", "zebra"]);
    }

    // --- builtin skills tests ---

    #[test]
    fn test_builtin_skills_get_all() {
        let all = crate::builtin_skills::BuiltinSkills::get_all();
        assert!(!all.is_empty(), "expected at least one builtin skill");
        // All should be SKILL.md files
        for (path, content) in &all {
            assert!(path.ends_with("SKILL.md"), "unexpected path: {path}");
            assert!(!content.is_empty(), "empty content for {path}");
        }
    }

    #[test]
    fn test_load_builtin_registers_all_skills() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let skills = reg.list();
        assert!(
            skills.len() >= 4,
            "expected at least 4 builtin skills, got {}",
            skills.len()
        );
        // Check specific skills exist
        let names: Vec<_> = skills.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.iter().any(|n| n.contains("dtcloud-module-dev")),
            "dtcloud-module-dev not found in {names:?}"
        );
        assert!(
            names.iter().any(|n| n.contains("security-reviewer")),
            "security-reviewer not found in {names:?}"
        );
    }

    #[test]
    fn test_load_builtin_uses_builtin_namespace() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let skills = reg.list();
        // All builtin skills should have builtin: prefix
        for skill in &skills {
            assert!(
                skill.name.starts_with("builtin:"),
                "builtin skill '{}' missing 'builtin:' prefix",
                skill.name
            );
        }
    }

    #[test]
    fn test_load_builtin_resolves_via_bare_name() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        // Should resolve via suffix fallback (unique namespace match)
        let resolved = reg.get("dtcloud-module-dev");
        assert!(
            resolved.is_some(),
            "bare name 'dtcloud-module-dev' should resolve"
        );
        assert_eq!(resolved.unwrap().name, "builtin:dtcloud-module-dev");
    }

    #[test]
    fn test_builtin_skill_has_correct_metadata() {
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let skill = reg
            .get("dtcloud-module-dev")
            .expect("dtcloud-module-dev not found");
        assert_eq!(
            skill.description,
            "DTCloud 模块开发向导 — 从零创建符合 DTCloud 规范的模块"
        );
        assert!(skill.user_invocable);
        assert!(skill.argument_hint.as_deref() == Some("<module-name>"));
        assert!(!skill.disable_model_invocation);

        // 回归守卫：这两个 skill 的 frontmatter 曾用下划线 argument_hint（解析器只认连字符），
        // 导致 argument_hint 被静默丢弃。确保连字符形式被正确解析。
        for name in ["security-reviewer", "code-review"] {
            let s = reg.get(name).unwrap_or_else(|| panic!("{name} not found"));
            assert!(s.user_invocable, "{name} 应可由用户调用");
            assert_eq!(
                s.argument_hint.as_deref(),
                Some("[file-or-diff]"),
                "{name} 的 argument_hint 未被解析（检查 frontmatter 是否用连字符形式）"
            );
        }
    }

    #[tokio::test]
    async fn test_resolve_uses_task_local_session_id() {
        // task_local 应优先于 env var 提供 session_id（消除并发 agent 竞态）
        std::env::remove_var("DTCLOUD_CODE_SESSION_ID");
        let mut reg = SkillRegistry::new();
        reg.skills.insert(
            "skills:sidtest".into(),
            Skill {
                name: "skills:sidtest".into(),
                description: String::new(),
                template: "sid=${CLAUDE_SESSION_ID}".into(),
                skill_dir: PathBuf::from("."),
                disable_model_invocation: false,
                user_invocable: true,
                argument_hint: None,
                allowed_tools: Vec::new(),
            },
        );
        // 在 task_local 作用域内 resolve 应读到 task_local 的值（env 已被移除）
        let out = crate::SESSION_ID
            .scope("tasklocal-sid-123".to_string(), async {
                reg.resolve("sidtest", "")
            })
            .await;
        assert_eq!(out.as_deref(), Some("sid=tasklocal-sid-123"));
    }

    #[test]
    fn test_skill_compat_flags_gate_compat_dirs() {
        use dtcloud_code_config::SkillCompatConfig;
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();

        // 在 .opencode/skills 和 .claude/skills 下各放一个 skill（子目录 + SKILL.md）
        let oc_dir = home.join(".opencode").join("skills").join("ocskill");
        std::fs::create_dir_all(&oc_dir).unwrap();
        std::fs::write(
            oc_dir.join("SKILL.md"),
            "---\nname: oc-skill\ndescription: d\n---\nbody\n",
        )
        .unwrap();

        let cl_dir = home.join(".claude").join("skills").join("clskill");
        std::fs::create_dir_all(&cl_dir).unwrap();
        std::fs::write(
            cl_dir.join("SKILL.md"),
            "---\nname: cl-skill\ndescription: d\n---\nbody\n",
        )
        .unwrap();

        // opencode=false → oc-skill 不应被扫描；claude=true → cl-skill 应被扫描
        let mut reg = SkillRegistry::new();
        let compat = SkillCompatConfig {
            opencode: false,
            claude: true,
            agents: true,
            atomcode: true,
        };
        reg.load_all_from_with_compat(home, std::path::Path::new("/nonexistent-cwd"), &compat);

        let names: Vec<&str> = reg.list().iter().map(|s| s.name.as_str()).collect();
        assert!(
            !names.iter().any(|n| n.contains("oc-skill")),
            "opencode=false 时不应加载 oc-skill, got: {names:?}"
        );
        assert!(
            names.iter().any(|n| n.contains("cl-skill")),
            "claude=true 时应加载 cl-skill, got: {names:?}"
        );
    }

    #[test]
    fn test_user_skill_overrides_builtin() {
        // Simulate: load builtin first, then load a user skill with same base name
        let mut reg = SkillRegistry::new();
        reg.load_builtin();
        let before = reg.list().len();

        // Manually insert a user skill with same base name
        let user_skill = Skill {
            name: "skills:dtcloud-module-dev".into(),
            description: "User override".into(),
            template: "custom template".into(),
            skill_dir: PathBuf::from("."),
            disable_model_invocation: false,
            user_invocable: true,
            argument_hint: None,
            allowed_tools: Vec::new(),
        };
        reg.skills
            .insert("skills:dtcloud-module-dev".into(), user_skill);

        // Both exist (different namespaces)
        let after = reg.list().len();
        assert_eq!(after, before + 1, "user skill should add to registry");

        // Bare name should be ambiguous now (two namespaces)
        let bare = reg.get("dtcloud-module-dev");
        assert!(
            bare.is_none(),
            "bare name should be ambiguous with two namespaces"
        );
    }
}
