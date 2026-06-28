//! Project instructions: load .reasonix.md and inject into system prompt.

use std::path::{Path, PathBuf};

/// Load project instructions from .reasonix.md in the current or parent directories.
pub fn load_project_instructions() -> Option<String> {
    // Search from current dir upward.
    let mut dir = std::env::current_dir().ok()?;

    loop {
        let path = dir.join(".reasonix.md");
        if path.exists() {
            if let Ok(content) = std::fs::read_to_string(&path) {
                if !content.trim().is_empty() {
                    return Some(content);
                }
            }
        }
        if !dir.pop() {
            break;
        }
    }

    None
}

/// Build a system prompt that includes project instructions.
pub fn build_system_prompt(base_prompt: &str) -> String {
    let mut prompt = base_prompt.to_string();

    if let Some(instructions) = load_project_instructions() {
        prompt.push_str("\n\n## Project Instructions\n\n");
        prompt.push_str(&instructions);
    }

    prompt
}
