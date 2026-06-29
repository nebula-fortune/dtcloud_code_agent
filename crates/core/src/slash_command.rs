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
            if path.extension().and_then(|e| e.to_str()) != Some("md") {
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
    pub fn get(&self, name: &str) -> Option<&SlashCommand> {
        self.commands.get(name)
    }

    /// Resolve a command with arguments.
    /// Replaces $ARGUMENTS in the template with the provided arguments.
    pub fn resolve(&self, name: &str, arguments: &str) -> Option<String> {
        let cmd = self.commands.get(name)?;
        let resolved = cmd.template.replace("$ARGUMENTS", arguments);
        Some(resolved)
    }

    /// List all commands.
    pub fn list(&self) -> Vec<&SlashCommand> {
        let mut cmds: Vec<_> = self.commands.values().collect();
        cmds.sort_by_key(|c| c.name.clone());
        cmds
    }
}
