//! Sandbox: file-write confinement and read restrictions.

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
            allow_write: allow_write.iter().map(|s| PathBuf::from(s)).collect(),
            forbid_read: forbid_read.iter().map(|s| PathBuf::from(s)).collect(),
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
            let forbidden_resolved = forbidden.canonicalize().unwrap_or_else(|_| forbidden.clone());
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

    /// Resolve a path: canonicalize if exists, otherwise normalize against workspace root.
    fn resolve_path(&self, path: &Path) -> PathBuf {
        // Try canonicalize (resolves symlinks and ..).
        if let Ok(canonical) = path.canonicalize() {
            return canonical;
        }

        // Path doesn't exist yet — normalize against workspace root.
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        }
    }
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
