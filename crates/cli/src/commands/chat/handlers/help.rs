use super::*;

pub(super) fn handle_quit() -> SlashCommandResult {
    eprintln!("再见！");
    SlashCommandResult::Quit
}

pub(super) fn handle_help() -> SlashCommandResult {
    eprintln!(
        "{}",
        crate::commands::slash_catalog::render_help("repl", false)
    );
    SlashCommandResult::Continue
}
pub(super) fn print_slash_help() {
    eprintln!(
        "{}",
        crate::commands::slash_catalog::render_help("repl", true)
    );
    eprintln!("  输入 \x1b[1m!<cmd>\x1b[0m 直接执行 shell 命令");
    eprintln!("  输入 \x1b[1m/help\x1b[0m 查看完整帮助");
}
