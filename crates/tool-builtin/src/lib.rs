//! Built-in tools: read_file, write_file, edit_file, bash, ls, glob, grep, move_file,
//! search_replace, change_dir, auto_fix, todowrite, apply_patch.

mod apply_patch;
mod auto_fix;
mod bash;
mod change_dir;
mod edit_file;
mod glob_tool;
mod grep_tool;
mod ls;
mod memory_tools;
mod move_file;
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
        Arc::new(use_skill::UseSkill),
        Arc::new(memory_tools::Remember),
        Arc::new(memory_tools::Recall),
        Arc::new(memory_tools::Forget),
        Arc::new(read_image::ReadImage),
        Arc::new(todowrite::TodoWrite),
        Arc::new(apply_patch::ApplyPatch),
        Arc::new(subagent::Subagent),
    ]
}
