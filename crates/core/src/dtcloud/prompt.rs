//! 交互式命令行询问（stdin/stderr）。

use std::io::{self, BufRead, Write};

/// 询问用户是否正在开发 DTCloud 项目（默认是）。
pub fn ask_dtcloud_project() -> bool {
    eprint!("\n🔧 是否正在开发 DTCloud 项目？ [Y/n]: ");
    let _ = io::stderr().flush();

    let mut input = String::new();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return true; // 默认是
    }

    let trimmed = input.trim().to_lowercase();
    trimmed.is_empty() || trimmed == "y" || trimmed == "yes"
}

/// 简单的是/否确认提示。
pub(super) fn ask_confirm(prompt: &str, default_yes: bool) -> bool {
    let prompt = if default_yes {
        format!("{} [Y/n]: ", prompt)
    } else {
        format!("{} [y/N]: ", prompt)
    };
    eprint!("{}", prompt);
    let _ = io::stderr().flush();

    let mut input = String::new();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return default_yes;
    }

    let trimmed = input.trim().to_lowercase();
    if default_yes {
        !(trimmed == "n" || trimmed == "no")
    } else {
        trimmed == "y" || trimmed == "yes"
    }
}
