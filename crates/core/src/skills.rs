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
    pub fn new() -> Self {
        Self::default()
    }

    /// Load skills from both global and project directories.
    pub fn load_all(&mut self) {
        // Global: ~/.dtcloud-code/skills/
        if let Ok(home) = std::env::var("HOME") {
            let global_dir = PathBuf::from(home).join(".dtcloud-code").join("skills");
            self.load_from_dir(&global_dir);
        }
        // Project: .dtcloud-code/skills/
        let project_dir = PathBuf::from(".dtcloud-code").join("skills");
        self.load_from_dir(&project_dir);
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
            } else if path.extension().and_then(|e| e.to_str()) == Some("md") {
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

        // Check for YAML frontmatter (between --- delimiters).
        if let Some(stripped) = content.strip_prefix("---") {
            if let Some(end) = stripped.find("---") {
                let frontmatter = &stripped[..end];
                let body = stripped[end + 3..].trim().to_string();

                // Parse frontmatter as simple key: value.
                let mut name = name_from_file;
                let mut description = String::new();

                for line in frontmatter.lines() {
                    let line = line.trim();
                    if let Some(rest) = line.strip_prefix("name:") {
                        name = rest.trim().trim_matches('"').to_string();
                    } else if let Some(rest) = line.strip_prefix("description:") {
                        description = rest.trim().trim_matches('"').to_string();
                    }
                }

                return Some(Skill {
                    name,
                    description,
                    template: body,
                });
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
        let template = content.clone();

        Some(Skill {
            name: name_from_file,
            description,
            template,
        })
    }

    /// Look up a skill by name.
    pub fn get(&self, name: &str) -> Option<&Skill> {
        self.skills.get(name)
    }

    /// Resolve a skill with arguments (replace $ARGUMENTS).
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let skill = self.skills.get(name)?;
        let resolved = skill.template.replace("$ARGUMENTS", arguments);
        Some(resolved)
    }

    /// List all skills.
    pub fn list(&self) -> Vec<&Skill> {
        let mut skills: Vec<_> = self.skills.values().collect();
        skills.sort_by_key(|s| s.name.clone());
        skills
    }
}
