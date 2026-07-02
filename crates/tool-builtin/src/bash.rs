//! bash tool: run a shell command.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use dtcloud_code_permission::bash_safety::check_dangerous_command;
use serde::Deserialize;
use std::sync::atomic::{AtomicU64, Ordering};

/// Local handle counter for background commands (used to label log files).
/// The real OS pid is returned to the caller; this only disambiguates log paths.
static BG_HANDLE: AtomicU64 = AtomicU64::new(1);

/// Log path keyed by a local handle (disambiguates files), NOT the OS pid.
fn bg_log_path(handle: u64) -> String {
    let dir = dirs_like_bg_dir();
    format!("{dir}/{handle}.log")
}

/// Resolve the background log directory, creating it if needed.
fn dirs_like_bg_dir() -> String {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = format!("{home}/.dtcloud-code/bg");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub struct Bash;

#[derive(Deserialize)]
struct Args {
    command: String,
    #[serde(default = "default_timeout")]
    timeout_seconds: u64,
    /// If true, spawn the command detached and return immediately with a pid + log path.
    #[serde(default)]
    run_in_background: bool,
}

fn default_timeout() -> u64 {
    120
}

#[async_trait]
impl Tool for Bash {
    fn name(&self) -> &'static str {
        "Bash"
    }

    fn description(&self) -> &'static str {
        "Run a shell command and return its stdout and stderr. Use timeout_seconds to limit execution time (default 120s). Set run_in_background=true to spawn a detached command and return immediately with the OS pid + log path (use Bash `tail -f ~/.dtcloud-code/bg/<handle>.log` to follow)."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "Shell command to run" },
                "timeout_seconds": { "type": "integer", "description": "Timeout in seconds (default 120). Ignored when run_in_background=true." },
                "run_in_background": { "type": "boolean", "description": "If true, spawn detached and return the OS pid + log path immediately instead of waiting for output.", "default": false }
            },
            "required": ["command"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        // Pre-flight safety net: refuse obviously destructive commands
        // (rm -rf /, dd to device, mkfs, fork bombs, …). This runs regardless
        // of permission policy, since policy is string-pattern based and the
        // dangerous-command heuristics catch aliases the policy may miss.
        if let Some(reason) = check_dangerous_command(&args.command) {
            return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "Refused by bash safety check: {reason}. If this is a false positive, run the command manually."
            )));
        }

        if args.run_in_background {
            return self.spawn_background(&args.command).await;
        }

        let output = tokio::time::timeout(
            std::time::Duration::from_secs(args.timeout_seconds),
            tokio::process::Command::new("bash")
                .arg("-c")
                .arg(&args.command)
                .output(),
        )
        .await
        .map_err(|_| {
            dtcloud_code_core::error::CoreError::ToolError("command timed out".to_string())
        })?
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("failed to run command: {e}"))
        })?;

        let raw_stdout = String::from_utf8_lossy(&output.stdout);
        let raw_stderr = String::from_utf8_lossy(&output.stderr);

        // Clean stdout/stderr before sending to the LLM (MiMo Token Efficient
        // Mode): strip ANSI/progress noise, redact secrets, elide long lines.
        // Never-worse gate keeps raw bytes if cleaning didn't shrink output.
        // NB: only the inline LLM-facing text is cleaned — disk/TUI keep raw.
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

        if !output.status.success() {
            result.push_str(&format!(
                "\n[exit code: {}]",
                output.status.code().unwrap_or(-1)
            ));
        }

        Ok(result)
    }
}

impl Bash {
    /// Spawn a detached command, redirecting stdout+stderr to a log file,
    /// and return immediately with the real OS pid + log path.
    async fn spawn_background(&self, command: &str) -> Result<String> {
        // Local handle only labels the log file; it is NOT the pid we return.
        let handle = BG_HANDLE.fetch_add(1, Ordering::SeqCst);
        let log_path = bg_log_path(handle);

        let log_for_spawn = log_path.clone();
        let cmd_for_spawn = command.to_string();

        // Detached spawn: std{out,err} → log file, stdin → /dev/null,
        // process detached from the agent's process group.
        // We return the real OS pid reported by the kernel so callers can
        // actually `kill <pid>` (previously we returned this counter, which
        // made the advertised pid useless).
        let pid = tokio::task::spawn_blocking(move || -> std::io::Result<u32> {
            use std::os::unix::process::CommandExt;
            let log_file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&log_for_spawn)?;

            let mut child = std::process::Command::new("bash");
            child.arg("-c").arg(&cmd_for_spawn);
            child.stdin(std::process::Stdio::null());
            child.stdout(log_file.try_clone()?);
            child.stderr(log_file);

            unsafe {
                child.pre_exec(|| {
                    // Become a new session leader so we detach from the
                    // controlling terminal and survive parent exit.
                    let _ = setsid();
                    Ok(())
                });
            }

            // `spawn` returns a detached child (we never wait on it); its id()
            // is the kernel pid. The child keeps running after this closure
            // returns because setsid() detached it from our session.
            let child = child.spawn()?;
            Ok(child.id())
        })
        .await
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("spawn task failed: {e}"))
        })?
        .map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!(
                "failed to spawn background command: {e}"
            ))
        })?;

        Ok(format!(
            "Started in background.\npid: {pid}\nlog: {log_path}\nFollow output with: tail -f {log_path}"
        ))
    }
}

// setsid(2) detaches the child from the controlling terminal. Declared inline
// to avoid pulling in the libc crate for this single call site.
extern "C" {
    fn setsid() -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bash_foreground_returns_stdout() {
        let out = Bash
            .execute(serde_json::json!({ "command": "echo foreground-ok", "timeout_seconds": 5 }))
            .await
            .unwrap();
        assert!(out.contains("foreground-ok"));
    }

    #[tokio::test]
    async fn bash_background_writes_log_file() {
        // Use a marker string unique enough to detect.
        let marker = "dtcloud-code-bg-marker-9f3a";
        let out = Bash
            .execute(serde_json::json!({
                "command": format!("echo {}", marker),
                "run_in_background": true,
            }))
            .await
            .unwrap();

        // Reply must advertise pid + log path.
        assert!(out.contains("pid:"), "reply missing pid: {out}");
        let log_line = out
            .lines()
            .find(|l| l.starts_with("log: "))
            .expect("reply missing log: line");
        let log_path = log_line.trim_start_matches("log: ").trim();

        // The detached process may still be flushing; poll the log file
        // briefly until the marker shows up.
        let mut seen = false;
        for _ in 0..20 {
            if let Ok(contents) = std::fs::read_to_string(log_path) {
                if contents.contains(marker) {
                    seen = true;
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(seen, "marker not found in log file {log_path}");
    }
}
