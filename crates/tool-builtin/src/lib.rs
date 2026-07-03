//! Built-in tools: `read_file`, `write_file`, `edit_file`, bash, ls, glob, grep, `move_file`,
//! `search_replace`, `change_dir`, `auto_fix`, todowrite, `apply_patch`, `open_file`.

mod apply_patch;
mod auto_fix;
mod bash;
mod change_dir;
mod code_review;
mod edit_file;
mod glob_tool;
mod grep_tool;
mod ls;
mod memory_tools;
mod move_file;
mod open_file;
mod output_clean;
mod read_file;
pub mod read_image;
mod search_replace;
mod subagent;
mod todowrite;
mod use_skill;
mod write_file;

use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

/// Return all built-in tools as an explicit array.
#[must_use]
pub fn all_builtins() -> Vec<Arc<dyn Tool>> {
    vec![
        Arc::new(read_file::ReadFile),
        Arc::new(write_file::WriteFile),
        Arc::new(edit_file::EditFile),
        Arc::new(bash::Bash),
        Arc::new(ls::Ls),
        Arc::new(glob_tool::Glob),
        Arc::new(grep_tool::Grep),
        Arc::new(move_file::MoveFile),
        Arc::new(search_replace::SearchReplace),
        Arc::new(change_dir::ChangeDir),
        Arc::new(auto_fix::AutoFix),
        Arc::new(code_review::CodeReview),
        Arc::new(use_skill::UseSkill),
        Arc::new(memory_tools::Remember),
        Arc::new(memory_tools::Recall),
        Arc::new(memory_tools::Forget),
        Arc::new(read_image::ReadImage),
        Arc::new(todowrite::TodoWrite),
        Arc::new(apply_patch::ApplyPatch),
        Arc::new(subagent::Subagent),
        Arc::new(open_file::OpenFile),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_builtins_count() {
        let tools = all_builtins();
        assert_eq!(tools.len(), 21);
    }

    #[test]
    fn test_all_builtins_names() {
        let tools = all_builtins();
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert!(names.contains(&"Bash"));
        assert!(names.contains(&"read_file"));
        assert!(names.contains(&"write_file"));
        assert!(names.contains(&"edit_file"));
        assert!(names.contains(&"ls"));
        assert!(names.contains(&"glob"));
        assert!(names.contains(&"grep"));
        assert!(names.contains(&"move_file"));
        assert!(names.contains(&"search_replace"));
        assert!(names.contains(&"change_dir"));
        assert!(names.contains(&"auto_fix"));
        assert!(names.contains(&"code_review"));
        assert!(names.contains(&"use_skill"));
        assert!(names.contains(&"todowrite"));
        assert!(names.contains(&"apply_patch"));
        assert!(names.contains(&"subagent"));
        assert!(names.contains(&"read_image"));
        assert!(names.contains(&"open_file"));
    }

    #[test]
    fn test_all_builtins_unique() {
        let tools = all_builtins();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len());
    }

    #[test]
    fn test_memory_tools_present() {
        let tools = all_builtins();
        let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        assert!(names.contains(&"remember"));
        assert!(names.contains(&"recall"));
        assert!(names.contains(&"forget"));
    }
}
