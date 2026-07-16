//! Bash safety: detect shell operator injection in prefix-approved commands.

/// Shell operators that should not appear in a prefix-approved command.
const SHELL_OPERATORS: &[&str] = &[
    "&&", "||", ";", "|", "&", "$(", "`", ">", ">>", "<", "<<", "$((", "#", "!", "~",
];

/// Operators that introduce a *new* command (command separators / command
/// substitution). Used by the gate to decide whether a prefix-allowed bash
/// command still needs explicit approval — without this, prompt-injection can
/// ride an allow rule like `Bash(npm run:*)` to run `npm run && rm -rf /`.
///
/// We deliberately exclude bare `&`/`>`/`<` here (common in `2>&1`, redirects)
/// and focus on the execution-introducing separators. Naive substring match
/// (does not skip string literals) — consistent with `check_bash_prefix_safety`
/// and erring on the side of caution: a quoted `&&` triggers an extra prompt,
/// which is safe if occasionally annoying.
///
/// **Includes `\n`/`\r`**: bash treats a newline as a command separator, so
/// `ls\nrm -rf /` must be treated as compound just like `ls && rm -rf /` —
/// otherwise the guard is trivially bypassed by swapping `&&` for a newline.
const COMMAND_SEPARATORS: &[&str] = &["&&", "||", ";", "|", "$(", "`", "\n", "\r"];

/// Whether a raw bash command string introduces additional commands via shell
/// separators / command substitution.
#[must_use]
pub fn has_command_separator(command: &str) -> bool {
    COMMAND_SEPARATORS.iter().any(|op| command.contains(op))
}

/// Check if a command introduces shell operators beyond the approved prefix.
///
/// When a user approves a prefix like `go test:*`, we need to ensure that
/// subsequent commands matching that prefix don't introduce shell operators
/// that would allow arbitrary execution (e.g. `go test ./... && rm -rf /`).
///
/// Returns `Ok(())` if the command is safe, `Err(reason)` if it contains
/// shell operators after the prefix.
pub fn check_bash_prefix_safety(prefix: &str, command: &str) -> Result<(), String> {
    // The command must start with the prefix.
    if !command.starts_with(prefix) {
        return Err(format!(
            "command '{command}' does not match approved prefix '{prefix}'"
        ));
    }

    // Check the remainder (after the prefix) for shell operators.
    let remainder = &command[prefix.len()..];

    for op in SHELL_OPERATORS {
        if remainder.contains(op) {
            return Err(format!(
                "command '{command}' contains shell operator '{op}' after approved prefix '{prefix}' — this could allow arbitrary execution"
            ));
        }
    }

    Ok(())
}

/// Check if a raw command contains dangerous patterns.
/// Returns a warning message if dangerous patterns are detected, or None if safe.
#[must_use]
pub fn check_dangerous_command(command: &str) -> Option<String> {
    let lower = command.trim().to_lowercase();

    // rm -rf / or rm -rf /*
    if lower.starts_with("rm")
        && lower.contains("-rf")
        && (lower.contains(" /") || lower.contains(" /*") || lower.contains(" ~"))
    {
        return Some("⚠ Dangerous: 'rm -rf' targeting root or home directory".to_string());
    }

    // dd if=... of=/dev/...
    if lower.starts_with("dd") && lower.contains("/dev/") {
        return Some("⚠ Dangerous: dd writing to device".to_string());
    }

    // mkfs
    if lower.starts_with("mkfs") {
        return Some("⚠ Dangerous: filesystem format command".to_string());
    }

    // :(){ :|:& };: (fork bomb)
    if command.contains(":(){ :|:& };:") || command.contains(":(){:|:&};:") {
        return Some("⚠ Dangerous: fork bomb pattern detected".to_string());
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_separator_detection() {
        assert!(has_command_separator("npm run dev && rm -rf tmp"));
        assert!(has_command_separator("go test; cat /etc/passwd"));
        assert!(has_command_separator("ls | grep foo"));
        assert!(has_command_separator("echo $(whoami)"));
        assert!(has_command_separator("echo `whoami`"));
        assert!(!has_command_separator("cargo build"));
        assert!(!has_command_separator("npm run dev"));
        assert!(!has_command_separator("git commit -m 'a'"));
    }

    #[test]
    fn test_prefix_safety_clean() {
        assert!(check_bash_prefix_safety("go test", "go test ./...").is_ok());
        assert!(check_bash_prefix_safety("cargo", "cargo build").is_ok());
    }

    #[test]
    fn test_prefix_safety_shell_operator() {
        assert!(check_bash_prefix_safety("go test", "go test ./... && rm -rf tmp").is_err());
        assert!(check_bash_prefix_safety("go test", "go test; cat /etc/passwd").is_err());
        assert!(check_bash_prefix_safety("go test", "go test | tee output").is_err());
    }

    #[test]
    fn test_dangerous_command() {
        assert!(check_dangerous_command("rm -rf /").is_some());
        assert!(check_dangerous_command("rm -rf /*").is_some());
        assert!(check_dangerous_command("rm -rf /home").is_some());
        assert!(check_dangerous_command("dd if=/dev/zero of=/dev/sda").is_some());
        assert!(check_dangerous_command("cargo build").is_none());
        assert!(check_dangerous_command("go test ./...").is_none());
    }
}
