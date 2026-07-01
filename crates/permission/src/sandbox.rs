//! Sandbox: file-write confinement and read restrictions.

use dtcloud_code_core::sandbox::FileSandbox;
use std::path::{Path, PathBuf};

/// Sandbox configuration.
#[derive(Debug, Clone)]
pub struct Sandbox {
    /// Workspace root: file writers confined here (empty = current dir).
    pub workspace_root: PathBuf,
    /// Extra directories where writes are allowed.
    pub allow_write: Vec<PathBuf>,
    /// Directories the agent must not read or list.
    pub forbid_read: Vec<PathBuf>,
}

impl Sandbox {
    /// Create a sandbox from config values.
    #[must_use]
    pub fn from_config(
        workspace_root: &str,
        allow_write: &[String],
        forbid_read: &[String],
    ) -> Self {
        let workspace_root = if workspace_root.is_empty() {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        } else {
            PathBuf::from(workspace_root)
        };

        Self {
            workspace_root: workspace_root.canonicalize().unwrap_or(workspace_root),
            // Normalize entries that don't exist on disk so a relative `..`
            // in an allow/forbid path can't defeat `starts_with`.
            allow_write: allow_write
                .iter()
                .map(|s| {
                    let p = PathBuf::from(s);
                    p.canonicalize().unwrap_or_else(|_| normalize_lexical(&p))
                })
                .collect(),
            forbid_read: forbid_read
                .iter()
                .map(|s| {
                    let p = PathBuf::from(s);
                    p.canonicalize().unwrap_or_else(|_| normalize_lexical(&p))
                })
                .collect(),
        }
    }

    /// Check if a path is allowed for writing.
    /// Resolves symlinks and `..` to prevent escape.
    pub fn check_write(&self, path: &Path) -> Result<(), String> {
        let resolved = self.resolve_path(path);

        // Check workspace root.
        if resolved.starts_with(&self.workspace_root) {
            return Ok(());
        }

        // Check extra allowed dirs.
        for allowed in &self.allow_write {
            let allowed_resolved = allowed.canonicalize().unwrap_or_else(|_| allowed.clone());
            if resolved.starts_with(&allowed_resolved) {
                return Ok(());
            }
        }

        Err(format!(
            "path '{}' is outside sandbox workspace '{}'",
            path.display(),
            self.workspace_root.display()
        ))
    }

    /// Check if a path is allowed for reading.
    pub fn check_read(&self, path: &Path) -> Result<(), String> {
        let resolved = self.resolve_path(path);

        for forbidden in &self.forbid_read {
            let forbidden_resolved = forbidden
                .canonicalize()
                .unwrap_or_else(|_| forbidden.clone());
            if resolved.starts_with(&forbidden_resolved) {
                return Err(format!(
                    "path '{}' is in forbidden read directory '{}'",
                    path.display(),
                    forbidden.display()
                ));
            }
        }

        Ok(())
    }

    /// Resolve a path: canonicalize if exists, otherwise normalize lexically
    /// (collapsing `..`) against the workspace root. The previous version just
    /// `join`ed non-existent paths without resolving `..`, which let
    /// `workspace_root/../etc/passwd` defeat the sandbox on write.
    fn resolve_path(&self, path: &Path) -> PathBuf {
        // Try canonicalize (resolves symlinks and ..).
        if let Ok(canonical) = path.canonicalize() {
            return canonical;
        }

        // Path doesn't exist yet — normalize lexically so `..` segments are
        // collapsed (a relative `foo/../../etc/passwd` must not slip past the
        // workspace-root check just because the leaf doesn't exist on disk).
        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        };
        normalize_lexical(&joined)
    }
}

/// Lexically normalize a path: resolve `.` and `..` segments without touching
/// the filesystem. Used when a path does not exist yet (canonicalize fails) so
/// that `..` cannot escape the sandbox on write/create operations.
///
/// Preserves absolute roots on Unix (`/`) and Windows (`C:\`); a leading `..`
/// that would escape above the root is kept (and will naturally fail any
/// `starts_with(workspace_root)` check, which is the intended outcome).
fn normalize_lexical(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut out: Vec<Component> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                // Pop the last normal component if possible. We never pop a
                // RootDir/Prefix, so escaping above `/` or `C:\` is impossible.
                match out.last() {
                    Some(Component::Normal(_)) => {
                        out.pop();
                    }
                    _ => out.push(comp),
                }
            }
            Component::CurDir => { /* drop `.` */ }
            other => out.push(other),
        }
    }
    let mut ret = out.into_iter().collect::<PathBuf>();
    if ret.as_os_str().is_empty() {
        ret.push(".");
    }
    ret
}

impl Default for Sandbox {
    fn default() -> Self {
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self {
            workspace_root: workspace_root.canonicalize().unwrap_or(workspace_root),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
        }
    }
}

/// Wire the concrete `Sandbox` into the core crate's `FileSandbox` trait object
/// shape that `Agent::execute_tool` consumes. This is the dependency-inversion
/// seam: `core` cannot name `permission::Sandbox` (permission depends on core),
/// so core defines the trait and permission provides the implementation.
impl FileSandbox for Sandbox {
    fn check_write(&self, path: &Path) -> std::result::Result<(), String> {
        Sandbox::check_write(self, path)
    }

    fn check_read(&self, path: &Path) -> std::result::Result<(), String> {
        Sandbox::check_read(self, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox_in(root: &Path) -> Sandbox {
        Sandbox {
            workspace_root: root.canonicalize().unwrap_or_else(|_| root.to_path_buf()),
            allow_write: Vec::new(),
            forbid_read: Vec::new(),
        }
    }

    #[test]
    fn write_inside_workspace_allowed() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_allow");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        // Non-existent file inside workspace: must be allowed.
        assert!(sb.check_write(&tmp.join("src/new_file.rs")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn write_escape_via_dotdot_rejected() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_escape");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        // Non-existent path that escapes via .. — the bug this fixes.
        let escaped = tmp.join("../../../etc/passwd");
        let res = sb.check_write(&escaped);
        assert!(
            res.is_err(),
            "escape via .. must be rejected, got {res:?}"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn write_absolute_outside_rejected() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_abs");
        std::fs::create_dir_all(&tmp).unwrap();
        let sb = sandbox_in(&tmp);
        let res = sb.check_write(Path::new("/etc/passwd"));
        assert!(
            res.is_err(),
            "absolute path outside workspace must be rejected"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn forbid_read_blocks_sensitive_dir() {
        let tmp = std::env::temp_dir().join("dtcloud_sb_read");
        let secret = tmp.join("secrets");
        std::fs::create_dir_all(&secret).unwrap();
        let sb = Sandbox {
            workspace_root: tmp.canonicalize().unwrap(),
            allow_write: Vec::new(),
            forbid_read: vec![secret.canonicalize().unwrap()],
        };
        let res = sb.check_read(&secret.join("id_rsa"));
        assert!(res.is_err(), "forbid_read must block, got {res:?}");
        // A file outside the forbidden dir is fine.
        assert!(sb.check_read(&tmp.join("ok.txt")).is_ok());
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn normalize_lexical_collapses_dotdot() {
        let p = normalize_lexical(Path::new("/a/b/../c/./d"));
        assert_eq!(p, PathBuf::from("/a/c/d"));
        // Escaping above root keeps the leading `..` (and will fail any
        // starts_with(workspace) check — intended).
        let p = normalize_lexical(Path::new("/a/../../../etc"));
        assert_eq!(p, PathBuf::from("/../../etc"));
    }
}
