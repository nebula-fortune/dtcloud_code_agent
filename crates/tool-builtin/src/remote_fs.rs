//! Remote FileSystem helper (档B SSH workspace): shared SSH execution path
//! for the file-tool built-ins (`read_file` / `ls` / `glob` / `grep` /
//! `write_file` / `move_file` / `edit_file`).
//!
//! Mirrors the档A approach taken by `bash.rs`: we shell out to the system
//! `ssh` client with `BatchMode=yes` + `ConnectTimeout=10` + port handling,
//! so the user's `~/.ssh/config` aliases, ControlMaster multiplexing, and
//! agent forwarding all keep working without an SSH library dependency.
//!
//! Each档B file tool carries an `Option<Arc<remote::RemoteTarget>>` field
//! (attached via `with_remote` from `all_builtins` when `--remote` is
//! active) and branches at the top of `execute`: when `Some`, route over
//! SSH via this module; when `None`, operate locally as before. This keeps
//! the local path unchanged and lets the tool registry decide routing.
//!
//! `open_file` / `read_image` / `change_dir` / `search_replace` (multi-file)
//! are intentionally NOT proxied here: `open_file` needs a local GUI, binary
//! base64 transport is too heavy for档B, `change_dir` mutates process-local
//! cwd (no远端 analogue), and multi-file `search_replace` walks too many
//! paths to be efficient over one-shot SSH — those留档C.

use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::remote::RemoteTarget;

/// Wall-clock bound (seconds) for a single remote SSH command.
///
/// The file-tool SSH helpers (`execute_ssh` / `execute_ssh_raw` /
/// `execute_ssh_stdin`) wrap their `ssh` await in `tokio::time::timeout` with
/// this duration so a hung remote (dead host, stalled ControlMaster, frozen
/// `cat`/`tee`) surfaces as a tool error instead of blocking the agent loop
/// forever. `ConnectTimeout=10` only bounds TCP connect; this bounds the whole
/// call. File tools carry no per-call `timeout_seconds` arg (unlike `bash.rs`),
/// so a module-level default is the right granularity.
const REMOTE_SSH_TIMEOUT: u64 = 60;

/// Render a remote command's stdout/stderr into a single LLM-facing string,
/// reusing the bash Token-Efficient cleaner for consistency with档A.
///
/// Surfaced here (not in `bash.rs`) because档B file tools need the same
/// rendering and we don't want a circular `mod` dependency. The cleaner
/// strips ANSI/progress noise and redacts secrets; never-worse gate keeps
/// raw bytes if cleaning didn't shrink output.
fn render(stdout: &[u8], stderr: &[u8], status: std::process::ExitStatus) -> String {
    let raw_stdout = String::from_utf8_lossy(stdout);
    let raw_stderr = String::from_utf8_lossy(stderr);
    let stdout = crate::output_clean::clean_bash_output(&raw_stdout).0;
    let stderr = crate::output_clean::clean_bash_output(&raw_stderr).0;

    let mut result = String::new();
    if !stdout.is_empty() {
        result.push_str(&stdout);
    }
    if !stderr.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str("[stderr] ");
        result.push_str(&stderr);
    }
    if !status.success() {
        result.push_str(&format!("\n[exit code: {}]", status.code().unwrap_or(-1)));
    }
    result
}

/// Like [`render`] but returns the **raw** stdout/stderr without running
/// `clean_bash_output` — no secret redaction, no ANSI stripping, just
/// UTF-8-lossy conversion and the same stderr/exit-code framing.
///
/// Used by the file-*content* tools (`read_file`, `edit_file`) where the
/// remote `cat` output IS the file's literal bytes: redacting an
/// `api_key=…` / JWT / PEM block inside a config or source file we just read
/// would corrupt it in memory, and `edit_file` would then write that
/// corruption back to disk.
fn render_raw(stdout: &[u8], stderr: &[u8], status: std::process::ExitStatus) -> String {
    let stdout = String::from_utf8_lossy(stdout);
    let stderr = String::from_utf8_lossy(stderr);

    let mut result = String::new();
    if !stdout.is_empty() {
        result.push_str(&stdout);
    }
    if !stderr.is_empty() {
        if !result.is_empty() {
            result.push('\n');
        }
        result.push_str("[stderr] ");
        result.push_str(&stderr);
    }
    if !status.success() {
        result.push_str(&format!("\n[exit code: {}]", status.code().unwrap_or(-1)));
    }
    result
}

/// Run `command` on the remote host via SSH, returning the cleaned
/// stdout+stderr as a single string. The caller chooses the command
/// (e.g. `cat /path`, `ls -1p /path`, `find … -name …`).
///
/// Uses the same SSH options as档A bash: `BatchMode=yes` refuses interactive
/// prompts (no hung passphrase mid-run), `ConnectTimeout=10` bounds the wait,
/// `StrictHostKeyChecking=accept-new` accepts first-seen hosts without
/// prompting but errors on known-host mismatch.
///
/// # Errors
///
/// Returns [`CoreError::ToolError`] on spawn failure, timeout, or non-zero
/// exit (the cleaned stdout/stderr is still surfaced so the LLM sees the
/// remote error message, but tagged as a tool error so the agent loop can
/// react). The caller decides whether a non-zero exit is fatal — most file
/// tools (read_file, ls) treat it as a missing-path error.
pub async fn execute_ssh(target: &RemoteTarget, command: &str) -> Result<String> {
    let mut ssh = tokio::process::Command::new("ssh");
    ssh.args(["-o", "BatchMode=yes"]);
    ssh.args(["-o", "ConnectTimeout=10"]);
    ssh.args(["-o", "StrictHostKeyChecking=accept-new"]);
    if let Some(port) = target.port() {
        ssh.arg("-p").arg(port.to_string());
    }
    ssh.arg(target.host_arg()).arg(command);
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(REMOTE_SSH_TIMEOUT),
        ssh.output(),
    )
    .await
    .map_err(|_| {
        CoreError::ToolError(format!("remote ssh timed out after {REMOTE_SSH_TIMEOUT}s"))
    })?
    .map_err(|e| CoreError::ToolError(format!("failed to run remote command: {e}")))?;
    Ok(render(&output.stdout, &output.stderr, output.status))
}

/// Like [`execute_ssh`] but returns the **raw** stdout without the
/// `clean_bash_output` pass — no secret redaction, no ANSI stripping.
///
/// The cleaned variant (`execute_ssh`) is right for *command output* (bash,
/// ls, grep, glob, …) where an `api_key=` or token printed by a command
/// should be redacted before reaching the LLM. But the file-content tools
/// `read_file` / `edit_file` treat the remote `cat` output as the file's
/// literal bytes: redacting `api_key=…` inside a just-read source file
/// corrupts it in memory, and `edit_file` would then *write* that
/// corruption back to disk. Those tools call this raw variant instead.
///
/// # Errors
///
/// Same error shape as [`execute_ssh`].
pub async fn execute_ssh_raw(target: &RemoteTarget, command: &str) -> Result<String> {
    let mut ssh = tokio::process::Command::new("ssh");
    ssh.args(["-o", "BatchMode=yes"]);
    ssh.args(["-o", "ConnectTimeout=10"]);
    ssh.args(["-o", "StrictHostKeyChecking=accept-new"]);
    if let Some(port) = target.port() {
        ssh.arg("-p").arg(port.to_string());
    }
    ssh.arg(target.host_arg()).arg(command);
    let output = tokio::time::timeout(
        std::time::Duration::from_secs(REMOTE_SSH_TIMEOUT),
        ssh.output(),
    )
    .await
    .map_err(|_| {
        CoreError::ToolError(format!("remote ssh timed out after {REMOTE_SSH_TIMEOUT}s"))
    })?
    .map_err(|e| CoreError::ToolError(format!("failed to run remote command: {e}")))?;
    Ok(render_raw(&output.stdout, &output.stderr, output.status))
}

/// Like [`execute_ssh`] but pipes `stdin_bytes` to the remote command's
/// stdin. Used by `write_file` (heredoc via `cat > path`) and `edit_file`
/// (tee with computed new content) so we transfer file content over the
/// SSH channel itself — zero extra round-trips, no `scp` dependency.
///
/// # Errors
///
/// Same error shape as [`execute_ssh`].
pub async fn execute_ssh_stdin(
    target: &RemoteTarget,
    command: &str,
    stdin_bytes: &[u8],
) -> Result<String> {
    use tokio::io::AsyncWriteExt;
    let mut ssh = tokio::process::Command::new("ssh");
    ssh.args(["-o", "BatchMode=yes"]);
    ssh.args(["-o", "ConnectTimeout=10"]);
    ssh.args(["-o", "StrictHostKeyChecking=accept-new"]);
    if let Some(port) = target.port() {
        ssh.arg("-p").arg(port.to_string());
    }
    ssh.arg(target.host_arg()).arg(command);
    ssh.stdin(std::process::Stdio::piped());
    ssh.stdout(std::process::Stdio::piped());
    ssh.stderr(std::process::Stdio::piped());

    let mut child = ssh
        .spawn()
        .map_err(|e| CoreError::ToolError(format!("failed to spawn remote command: {e}")))?;

    // Write stdin then close so the remote `cat`/`tee` sees EOF.
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| CoreError::ToolError("remote command stdin not captured".to_string()))?;
        stdin
            .write_all(stdin_bytes)
            .await
            .map_err(|e| CoreError::ToolError(format!("failed to send stdin to remote: {e}")))?;
        stdin
            .shutdown()
            .await
            .map_err(|e| CoreError::ToolError(format!("failed to close remote stdin: {e}")))?;
    }

    let output = tokio::time::timeout(
        std::time::Duration::from_secs(REMOTE_SSH_TIMEOUT),
        child.wait_with_output(),
    )
    .await
    .map_err(|_| {
        CoreError::ToolError(format!("remote ssh timed out after {REMOTE_SSH_TIMEOUT}s"))
    })?
    .map_err(|e| CoreError::ToolError(format!("failed to await remote command: {e}")))?;
    Ok(render(&output.stdout, &output.stderr, output.status))
}

/// Single-quote a string for safe embedding in a remote shell command.
///
/// We build remote commands as `ssh host 'cat /path'` — the inner string is
/// quoted to survive the local shell (ssh joins argv with spaces and sends
/// the result to the remote shell). Wrapping a path in single quotes defends
/// against paths containing spaces / `;` / `&` / `$()`. Inside single quotes
/// the only char that needs escaping is `'` itself, which we close-quote,
/// insert `\'`, reopen-quote.
///
/// This is NOT a general shell-escape — it assumes the input is a filesystem
/// path or short literal, not arbitrary user-controlled shell. The dangerous-
/// command heuristic in `bash.rs` already refuses destructive patterns before
/// we get here, and paths come from the agent (not raw user input).
#[must_use]
pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''"); // close, escaped quote, reopen
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quote_plain_path_unchanged() {
        assert_eq!(shell_quote("/tmp/foo/bar.txt"), "'/tmp/foo/bar.txt'");
    }

    #[test]
    fn shell_quote_path_with_space() {
        assert_eq!(
            shell_quote("/tmp/my dir/file.txt"),
            "'/tmp/my dir/file.txt'"
        );
    }

    #[test]
    fn shell_quote_path_with_single_quote() {
        // A literal ' inside a path is the only char that needs escaping:
        // close the wrapping quotes, insert \' (which the outer shell sees as
        // a literal quote joined onto our string), then reopen.
        assert_eq!(shell_quote("/tmp/o'brien.txt"), "'/tmp/o'\\''brien.txt'");
    }

    #[test]
    fn shell_quote_empty_string() {
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn shell_quote_shell_metachars_are_inert_inside_single_quotes() {
        // ; & $() etc. are all inert inside single quotes — no special casing.
        let q = shell_quote("/tmp/a; rm -rf / &&  echo $HOME");
        assert!(q.starts_with("'/tmp/a"));
        assert!(q.ends_with("'"));
        // The dangerous metachars appear verbatim (they're inert inside quotes).
        assert!(q.contains("; rm -rf / &&  echo $HOME"));
    }
}
