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
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A skill definition loaded from a SKILL.md file.
#[derive(Debug, Clone, Deserialize)]
pub struct Skill {
    /// Skill name (from frontmatter or filename).
    #[serde(default)]
    pub name: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// The prompt template body (after frontmatter).
    #[serde(default)]
    pub template: String,
    /// Directory containing the skill file (used for `${CLAUDE_SKILL_DIR}`).
    /// Defaults to "." for skills parsed from raw content without a real file.
    #[serde(default = "default_skill_dir")]
    pub skill_dir: PathBuf,
}

fn default_skill_dir() -> PathBuf {
    PathBuf::from(".")
}

/// Registry of loaded skills.
#[derive(Debug, Default)]
pub struct SkillRegistry {
    skills: HashMap<String, Skill>,
}

impl SkillRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load skills from both a caller-supplied home directory (treated as
    /// `~/.dtcloud-code/skills/`) and the current working directory
    /// (treated as `./.dtcloud-code/skills/`).
    ///
    /// Exists so tests can pass a temp `HOME` and `cwd` instead of mutating
    /// the process-global env (which is racy across parallel test binaries).
    pub fn load_all_from(&mut self, home: &Path, cwd: &Path) {
        let global_dir = home.join(".dtcloud-code").join("skills");
        self.load_from_dir(&global_dir);
        let project_dir = cwd.join(".dtcloud-code").join("skills");
        self.load_from_dir(&project_dir);
    }

    /// Load skills from both global and project directories.
    pub fn load_all(&mut self) {
        // Global: ~/.dtcloud-code/skills/
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        // Project: .dtcloud-code/skills/ (relative to cwd)
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        self.load_all_from(&home, &cwd);
    }

    /// Load skills from a directory of SKILL.md files.
    pub fn load_from_dir(&mut self, dir: &Path) {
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
                    if let Some(skill) = Self::parse_skill_file(&skill_file) {
                        self.skills.insert(skill.name.clone(), skill);
                    }
                }
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md"))
            {
                if let Some(skill) = Self::parse_skill_file(&path) {
                    self.skills.insert(skill.name.clone(), skill);
                }
            }
        }
    }

    /// Parse a SKILL.md file with optional YAML frontmatter.
    fn parse_skill_file(path: &Path) -> Option<Skill> {
        let content = std::fs::read_to_string(path).ok()?;
        let name_from_file = path.file_stem()?.to_str()?.to_string();
        let skill_dir = path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        Some(Self::parse_skill_content_with_dir(
            &content,
            &name_from_file,
            &skill_dir,
        ))
    }

    /// Parse skill content (with optional YAML frontmatter) into a Skill struct.
    /// Public for testing — separate parsing from IO.
    /// Records `skill_dir = "."` (caller supplied no real file).
    #[cfg(test)]
    pub(crate) fn parse_skill_content(content: &str, name_from_file: &str) -> Skill {
        Self::parse_skill_content_with_dir(content, name_from_file, Path::new("."))
    }

    /// Parse skill content with an explicit skill_dir (for `${CLAUDE_SKILL_DIR}`).
    pub(crate) fn parse_skill_content_with_dir(
        content: &str,
        name_from_file: &str,
        skill_dir: &Path,
    ) -> Skill {
        let skill_dir = skill_dir.to_path_buf();
        // Check for YAML frontmatter (between --- delimiters).
        if let Some(stripped) = content.strip_prefix("---") {
            if let Some(end) = stripped.find("---") {
                let frontmatter = &stripped[..end];
                let body = stripped[end + 3..].trim().to_string();

                // Parse frontmatter as simple key: value.
                let mut name = name_from_file.to_string();
                let mut description = String::new();

                for line in frontmatter.lines() {
                    let line = line.trim();
                    if let Some(rest) = line.strip_prefix("name:") {
                        name = rest.trim().trim_matches('"').to_string();
                    } else if let Some(rest) = line.strip_prefix("description:") {
                        description = rest.trim().trim_matches('"').to_string();
                    }
                }

                return Skill {
                    name,
                    description,
                    template: body,
                    skill_dir,
                };
            }
        }

        // No frontmatter — use first line as description.
        let mut lines = content.lines();
        let description = lines
            .next()
            .unwrap_or("")
            .trim_start_matches('#')
            .trim()
            .to_string();
        let template = content.to_string();

        Skill {
            name: name_from_file.to_string(),
            description,
            template,
            skill_dir,
        }
    }

    /// Look up a skill by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.get(name)
    }

    /// Resolve a skill with arguments using the full expansion protocol
    /// (对标参仓 `Skill::expand`)。Reads `DTCLOUD_CODE_SESSION_ID` env var
    /// for `${CLAUDE_SESSION_ID}` substitution (agent exports it on run).
    ///
    /// Versus legacy `resolve_legacy`: this supports `$ARGUMENTS[N]` positional,
    /// `$N` shorthand, `${CLAUDE_SESSION_ID}`, `${CLAUDE_SKILL_DIR}`, and
    /// `` !`cmd` `` shell pre-injection in addition to plain `$ARGUMENTS`.
    #[must_use]
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let skill = self.skills.get(name)?;
        let session_id = std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_default();
        Some(expand_template(
            &skill.template,
            arguments,
            &session_id,
            &skill.skill_dir,
        ))
    }

    /// List all skills.
    #[must_use]
    pub fn list(&self) -> Vec<&Skill> {
        let mut skills: Vec<_> = self.skills.values().collect();
        skills.sort_by_key(|s| s.name.clone());
        skills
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

    loop {
        let Some(start) = result.find("!`") else {
            break;
        };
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
        assert_eq!(skill.description, "My Skill");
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
        );
        assert_eq!(skill.skill_dir, PathBuf::from("/custom/dir"));
    }
}
