//! Project instructions: load .dtcloud-code.md and inject into system prompt.

/// Load project instructions from .dtcloud-code.md in the current or parent directories.
#[must_use]
pub fn load_project_instructions() -> Option<String> {
    // Search from current dir upward.
    let mut dir = std::env::current_dir().ok()?;

    loop {
        let path = dir.join(".dtcloud-code.md");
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
#[must_use]
pub fn build_system_prompt(base_prompt: &str) -> String {
    let mut prompt = base_prompt.to_string();

    if let Some(instructions) = load_project_instructions() {
        prompt.push_str("\n\n## Project Instructions\n\n");
        prompt.push_str(&instructions);
    }

    prompt
}
