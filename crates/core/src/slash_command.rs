//! Slash commands: custom commands loaded from .dtcloud-code/commands/*.md

use std::collections::HashMap;
use std::path::Path;
use tracing;

/// A slash command definition.
#[derive(Debug, Clone)]
pub struct SlashCommand {
    /// Command name (e.g. "review").
    pub name: String,
    /// The prompt template (may contain $ARGUMENTS placeholder).
    pub template: String,
    /// Description (first line of the .md file, or filename).
    pub description: String,
}

/// Registry of slash commands.
#[derive(Debug, Default)]
pub struct SlashCommandRegistry {
    commands: HashMap<String, SlashCommand>,
}

impl SlashCommandRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Load commands from .dtcloud-code/commands/*.md in the given directory.
    pub fn load_from_dir(&mut self, dir: &Path) {
        let commands_dir = dir.join(".dtcloud-code").join("commands");
        if !commands_dir.exists() {
            return;
        }

        let entries = match std::fs::read_dir(&commands_dir) {
            Ok(e) => e,
            Err(_) => return,
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| !e.eq_ignore_ascii_case("md"))
            {
                continue;
            }

            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();

            if name.is_empty() {
                continue;
            }

            let content = match std::fs::read_to_string(&path) {
                Ok(c) => c,
                Err(_) => continue,
            };

            let description = content
                .lines()
                .next()
                .unwrap_or("")
                .trim_start_matches('#')
                .trim()
                .to_string();

            self.commands.insert(
                name.clone(),
                SlashCommand {
                    name,
                    template: content,
                    description,
                },
            );
        }

        tracing::debug!(count = self.commands.len(), "loaded slash commands");
    }

    /// Look up a command by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&SlashCommand> {
        self.commands.get(name)
    }

    /// Resolve a command with arguments.
    /// Replaces $ARGUMENTS in the template with the provided arguments.
    #[must_use]
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let cmd = self.commands.get(name)?;
        let resolved = cmd.template.replace("$ARGUMENTS", arguments);
        Some(resolved)
    }

    /// List all commands.
    #[must_use]
    pub fn list(&self) -> Vec<&SlashCommand> {
        let mut cmds: Vec<_> = self.commands.values().collect();
        cmds.sort_by_key(|c| c.name.clone());
        cmds
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_registry_new_is_empty() {
        let r = SlashCommandRegistry::new();
        assert!(r.list().is_empty());
        assert!(r.get("anything").is_none());
    }

    #[test]
    fn test_resolve_nonexistent() {
        let r = SlashCommandRegistry::new();
        assert!(r.resolve("nope", "args").is_none());
    }

    #[test]
    fn test_resolve_with_arguments() {
        let mut r = SlashCommandRegistry::new();
        r.commands.insert(
            "test".into(),
            SlashCommand {
                name: "test".into(),
                template: "Run: $ARGUMENTS".into(),
                description: "A test command".into(),
            },
        );
        let resolved = r.resolve("test", "my args").unwrap();
        assert_eq!(resolved, "Run: my args");
    }

    #[test]
    fn test_list_ordering() {
        let mut r = SlashCommandRegistry::new();
        r.commands.insert(
            "b".into(),
            SlashCommand {
                name: "b".into(),
                template: "b".into(),
                description: String::new(),
            },
        );
        r.commands.insert(
            "a".into(),
            SlashCommand {
                name: "a".into(),
                template: "a".into(),
                description: String::new(),
            },
        );
        let list = r.list();
        assert_eq!(list[0].name, "a");
        assert_eq!(list[1].name, "b");
    }

    #[test]
    fn test_get_command() {
        let mut r = SlashCommandRegistry::new();
        r.commands.insert(
            "review".into(),
            SlashCommand {
                name: "review".into(),
                template: "Review the code".into(),
                description: "Code review".into(),
            },
        );
        let cmd = r.get("review").unwrap();
        assert_eq!(cmd.description, "Code review");
        assert!(cmd.template.contains("Review"));
    }
}
