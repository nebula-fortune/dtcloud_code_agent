//! Skills system: load SKILL.md files with YAML frontmatter.

use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
        Some(Self::parse_skill_content(&content, &name_from_file))
    }

    /// Parse skill content (with optional YAML frontmatter) into a Skill struct.
    /// Public for testing — separate parsing from IO.
    pub(crate) fn parse_skill_content(content: &str, name_from_file: &str) -> Skill {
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
        }
    }

    /// Look up a skill by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.get(name)
    }

    /// Resolve a skill with arguments (replace $ARGUMENTS).
    #[must_use]
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let skill = self.skills.get(name)?;
        let resolved = skill.template.replace("$ARGUMENTS", arguments);
        Some(resolved)
    }

    /// List all skills.
    #[must_use]
    pub fn list(&self) -> Vec<&Skill> {
        let mut skills: Vec<_> = self.skills.values().collect();
        skills.sort_by_key(|s| s.name.clone());
        skills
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
        };
        reg.skills.insert("test".into(), skill);
        let resolved = reg.resolve("test", "my args").unwrap();
        assert_eq!(resolved, "Do: my args");
    }

    #[test]
    fn test_skill_resolve_nonexistent() {
        let reg = SkillRegistry::new();
        assert!(reg.resolve("nope", "x").is_none());
    }
}
