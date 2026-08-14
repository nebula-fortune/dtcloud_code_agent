//! `open_file`: open a file or directory in the user's default GUI application.
//!
//! Cross-platform dispatch mirroring `commands/login.rs`:
//! - macOS → `open`
//! - Windows → `explorer.exe <path>`（直接 argv 传参，不经 `cmd /C` 整行拼接：
//!   `cmd /C start "" <path>` 会把 argv 重新拼接成一行再解析，路径里的 `&`
//!   或引号可注入任意命令；explorer 直接收 argv，无 shell 再解析环节）
//! - Linux/BSD → `xdg-open` (WSL users get `wslview` if present, else `xdg-open`)
//!
//! The opener is spawned **detached** (std spawn + detached), so the tool
//! returns immediately without waiting for the GUI app to close.

use async_trait::async_trait;
use dtcloud_code_core::error::{CoreError, Result};
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::path::Path;
use tokio::process::Command;

pub struct OpenFile;

#[derive(Deserialize)]
struct Args {
    file_path: String,
}

/// Pick the platform's default opener binary name.
///
/// Pure function for testability; the actual spawn lives in [`OpenFile::execute`].
/// On Linux we prefer `wslview` when running inside WSL (detected via
/// `WSL_DISTRO_NAME` / `/proc/version`), otherwise `xdg-open`.
#[must_use]
pub fn opener_program() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "open"
    }
    #[cfg(target_os = "windows")]
    {
        "explorer"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if is_wsl() {
            "wslview"
        } else {
            "xdg-open"
        }
    }
}

/// Detect WSL by env var first (cheap), then `/proc/version` signature.
#[cfg(all(unix, not(target_os = "macos")))]
fn is_wsl() -> bool {
    if std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some() {
        return true;
    }
    std::fs::read_to_string("/proc/version")
        .map(|s| s.to_ascii_lowercase().contains("microsoft"))
        .unwrap_or(false)
}

/// Build the spawn argv for `path`, platform-specific.
///
/// Exposed so tests can assert the exact argv shape without spawning.
#[must_use]
pub fn opener_argv(path: &str) -> Vec<String> {
    // Windows: pass the path straight to explorer.exe as one argv element —
    // no `cmd /C` re-parse, so `&`/quotes in the path stay inert. Other
    // platforms already pass the path as a single argv element.
    vec![path.into()]
}

/// Reject paths containing control characters: they are never valid in real
/// file names and are the classic vector for smuggling shell/terminal escape
/// sequences into opener command lines.
fn validate_path_chars(path: &str) -> Result<()> {
    if path.chars().any(|c| c.is_control()) {
        return Err(CoreError::ToolError(
            "file_path contains control characters".to_string(),
        ));
    }
    Ok(())
}

#[async_trait]
impl Tool for OpenFile {
    fn name(&self) -> &'static str {
        "open_file"
    }

    fn description(&self) -> &'static str {
        "Open a file or directory in the user's default GUI application \
         (browser for HTML, image viewer for PNG/JPG, PDF reader for PDF, \
         file manager for directories). USE ONLY when the user asks to \
         preview/open/view a file or directory."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "file_path": {
                    "type": "string",
                    "description": "Absolute or relative path of the file/directory to open."
                }
            },
            "required": ["file_path"]
        })
    }

    /// Opening a GUI window is a visible side effect → not read-only, even
    /// though the workspace filesystem is untouched. This prevents auto-run
    /// in read-only / plan sandboxes.
    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args)
            .map_err(|e| CoreError::ToolError(format!("invalid args: {e}")))?;

        validate_path_chars(&args.file_path)?;

        let path = Path::new(&args.file_path);
        if !path.exists() {
            return Err(CoreError::ToolError(format!(
                "path '{}' does not exist",
                args.file_path
            )));
        }

        let program = opener_program();
        let argv = opener_argv(&args.file_path);

        // Spawn detached so we don't block on the GUI app's lifetime.
        // stdin/stdout/stderr inherited = null so a chatty opener can't
        // pollute the agent's stream.
        let mut cmd = Command::new(program);
        cmd.args(&argv);
        cmd.stdin(std::process::Stdio::null());
        cmd.stdout(std::process::Stdio::null());
        cmd.stderr(std::process::Stdio::null());

        let spawn_result = cmd.spawn();
        match spawn_result {
            Ok(child) => {
                // Truly detach: drop the handle so closing the agent doesn't
                // kill the user's viewer.
                drop(child);
                Ok(format!(
                    "Opened '{}' in the default application ({program}).",
                    args.file_path
                ))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Err(CoreError::ToolError(format!(
                    "no opener binary found: '{program}' is not installed. \
                 On Linux install `xdg-utils` (xdg-open) or `wslu` (wslview); \
                 macOS ships `open`; Windows ships `explorer`."
                )))
            }
            Err(e) => Err(CoreError::ToolError(format!(
                "failed to spawn opener '{program}': {e}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_tmp_path(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-of-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[test]
    fn opener_program_returns_platform_default() {
        let prog = opener_program();
        #[cfg(target_os = "macos")]
        assert_eq!(prog, "open");
        #[cfg(target_os = "windows")]
        assert_eq!(prog, "explorer");
        #[cfg(all(unix, not(target_os = "macos")))]
        assert!(
            prog == "xdg-open" || prog == "wslview",
            "expected xdg-open or wslview, got {prog}"
        );
    }

    #[test]
    fn opener_argv_shape_is_stable() {
        // Every platform now passes the path as a single argv element with
        // no shell wrapper (the old Windows `cmd /C start "" <path>` form
        // re-parsed the line and allowed `&`-injection).
        let argv = opener_argv("/tmp/foo.html");
        assert_eq!(argv, vec!["/tmp/foo.html"]);
    }

    #[test]
    fn validate_path_chars_rejects_control_characters() {
        assert!(validate_path_chars("normal/path & file.txt").is_ok());
        for bad in ["a\nb", "a\rb", "a\u{7}b", "a\0b"] {
            assert!(validate_path_chars(bad).is_err(), "should reject: {bad:?}");
        }
    }

    #[tokio::test]
    async fn open_file_rejects_control_chars_before_touching_fs() {
        let err = OpenFile
            .execute(serde_json::json!({ "file_path": "foo\n& calc" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("control characters"), "got: {err}");
    }

    #[tokio::test]
    async fn open_file_invalid_args_errors() {
        let err = OpenFile
            .execute(serde_json::json!({ "wrong": "field" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("invalid args"));
    }

    #[tokio::test]
    async fn open_file_missing_path_errors() {
        let err = OpenFile
            .execute(serde_json::json!({ "file_path": "/tmp/dtcloud-of-no-such-zzz" }))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("does not exist"));
    }

    #[tokio::test]
    async fn open_file_existing_path_spawns_or_reports_missing_opener() {
        let p = unique_tmp_path("exists");
        std::fs::write(&p, "hi").unwrap();

        let res = OpenFile
            .execute(serde_json::json!({ "file_path": p.to_str().unwrap() }))
            .await;

        match res {
            Ok(msg) => assert!(
                msg.contains("Opened") && msg.contains("default application"),
                "got: {msg}"
            ),
            Err(e) => {
                // Acceptable in CI without a GUI opener — but only this specific error.
                let s = e.to_string();
                assert!(
                    s.contains("no opener binary found"),
                    "unexpected error (neither success nor missing-opener): {s}"
                );
            }
        }

        let _ = std::fs::remove_file(&p);
    }

    #[tokio::test]
    async fn open_file_directory_path_is_accepted() {
        let dir = unique_tmp_path("dir");
        std::fs::create_dir_all(&dir).unwrap();

        let res = OpenFile
            .execute(serde_json::json!({ "file_path": dir.to_str().unwrap() }))
            .await;
        // Either spawns a file manager, or reports missing opener — both fine.
        assert!(
            res.is_ok()
                || res
                    .as_ref()
                    .unwrap_err()
                    .to_string()
                    .contains("no opener binary found")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
