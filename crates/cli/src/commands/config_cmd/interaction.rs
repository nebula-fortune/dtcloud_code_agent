use std::io::{self, BufRead, Write};

pub(crate) fn read_line(default: &str) -> String {
    let mut input = String::new();
    let _ = io::stderr().flush();
    if io::stdin().lock().read_line(&mut input).is_err() {
        return default.to_string();
    }
    let trimmed = input.trim();
    if trimmed.is_empty() {
        default.to_string()
    } else {
        trimmed.to_string()
    }
}

/// 数字选择：打印选项，读入序号。越界/非数字返回 default。
pub(crate) fn select(prompt: &str, options: &[&str], default: usize) -> usize {
    eprintln!("\n\x1b[1m{prompt}\x1b[0m");
    for (i, opt) in options.iter().enumerate() {
        let marker = if i + 1 == default { " *" } else { "" };
        eprintln!("  {i}) {opt}{marker}");
    }
    eprint!("\n  选择 [{default}]: ");
    let input = read_line(&default.to_string());
    input
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0 && n <= options.len())
        .unwrap_or(default)
        - 1
}

pub(crate) fn confirm(prompt: &str, default_yes: bool) -> bool {
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    eprint!("\x1b[1m{prompt}\x1b[0m {hint}: ");
    let input = read_line(if default_yes { "y" } else { "n" }).to_lowercase();
    input.starts_with('y')
}

