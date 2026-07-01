//! Undo/redo file snapshot manager.
//!
//! Before every write-tool execution, the active file is backed up to
//! `~/.dtcloud-code/undo/<session_id>/`.  `/undo` restores the most
//! recent snapshot (pop); `/redo` reapplies the most recently popped
//! snapshot (push back).
//!
//! Snapshots are plain copies named `<timestamp_nanos>-<file_path_escaped>.bak`.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// Maximum number of snapshots retained per session.
const MAX_SNAPSHOTS: usize = 50;

/// A record of a file change operation.
#[derive(Debug, Clone)]
pub struct ChangeRecord {
    /// Tool that made the change (e.g. "`write_file`", "`edit_file`").
    pub tool: String,
    /// Path of the file that was changed.
    pub file: String,
    /// Wall-clock timestamp (nanos since epoch).
    pub nanos: u128,
}

/// Thread-safe undo/redo stack.
///
/// Each entry stores the file path and the path to a snapshot file that
/// represents the file's state at the time of entry creation.
/// - `undo_stack`: entries whose restoration rolls the file BACK
/// - `redo_stack`: entries whose restoration rolls the file FORWARD
pub struct UndoManager {
    session_id: String,
    /// Stack of (`file_path`, `snapshot_path`) — snapshot is the state before a write.
    undo_stack: RwLock<VecDeque<(PathBuf, PathBuf)>>,
    /// Stack of (`file_path`, `snapshot_path`) — snapshot was captured at undo time.
    redo_stack: RwLock<VecDeque<(PathBuf, PathBuf)>>,
    /// Change log: records every file modification with tool name and timestamp.
    change_log: RwLock<VecDeque<ChangeRecord>>,
}

impl UndoManager {
    /// Create a new undo manager for the given session.
    #[must_use]
    pub fn new(session_id: &str) -> Self {
        Self {
            session_id: session_id.to_string(),
            undo_stack: RwLock::new(VecDeque::with_capacity(MAX_SNAPSHOTS)),
            redo_stack: RwLock::new(VecDeque::new()),
            change_log: RwLock::new(VecDeque::with_capacity(100)),
        }
    }

    /// Record a file modification in the change log.
    pub fn record_change(&self, tool: &str, file_path: &Path) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let mut log = self.change_log.write().unwrap();
        log.push_front(ChangeRecord {
            tool: tool.to_string(),
            file: file_path.to_string_lossy().to_string(),
            nanos,
        });
        while log.len() > 100 {
            log.pop_back();
        }
    }

    /// Return the most recent file changes (newest first).
    pub fn recent_changes(&self, max: usize) -> Vec<ChangeRecord> {
        let log = self.change_log.read().unwrap();
        log.iter().take(max).cloned().collect()
    }

    /// Snapshot a file before it is modified. Also records the change.
    pub fn snapshot(&self, tool_name: &str, file_path: &Path) -> std::io::Result<PathBuf> {
        self.record_change(tool_name, file_path);
        let snapshot_path = self.create_snapshot_file(file_path)?;
        let mut stack = self.undo_stack.write().unwrap();
        stack.push_front((file_path.to_path_buf(), snapshot_path.clone()));
        while stack.len() > MAX_SNAPSHOTS {
            stack.pop_back();
        }
        // New snapshot invalidates redo history.
        self.redo_stack.write().unwrap().clear();
        Ok(snapshot_path)
    }

    /// Take a one-off snapshot of the current file, returning the bak path.
    /// Used internally by undo/redo to capture the state before flipping.
    fn capture_current(&self, file_path: &Path) -> std::io::Result<PathBuf> {
        self.create_snapshot_file(file_path)
    }

    /// Undo the most recent snapshot. Returns a description of what was done.
    pub fn undo(&self) -> Option<String> {
        let (file_path, pre_bak) = self.undo_stack.write().unwrap().pop_front()?;
        let desc = format!("{}", file_path.display());

        // Before restoring the pre-state, snapshot the current state so redo can restore it.
        let redo_bak = self.capture_current(&file_path).ok()?;

        // Restore the pre-write snapshot.
        self.restore_snapshot(&file_path, &pre_bak);

        // Push the current-state snapshot onto the redo stack.
        self.redo_stack
            .write()
            .unwrap()
            .push_front((file_path, redo_bak));

        Some(format!("Undid: {desc}"))
    }

    /// Redo the most recently undone snapshot.
    pub fn redo(&self) -> Option<String> {
        let (file_path, post_bak) = self.redo_stack.write().unwrap().pop_front()?;
        let desc = format!("{}", file_path.display());

        // Before restoring the redo state, snapshot the current state so undo can restore it.
        let undo_bak = self.capture_current(&file_path).ok()?;

        // Restore the redo snapshot.
        self.restore_snapshot(&file_path, &post_bak);

        // Push the current-state snapshot onto the undo stack.
        self.undo_stack
            .write()
            .unwrap()
            .push_front((file_path, undo_bak));

        Some(format!("Redid: {desc}"))
    }

    /// Create a snapshot file for the given file path.
    fn create_snapshot_file(&self, file_path: &Path) -> std::io::Result<PathBuf> {
        let snapshot_dir = self.snapshot_dir();
        std::fs::create_dir_all(&snapshot_dir)?;

        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();

        let safe_name = file_path.to_string_lossy().replace(['/', '\\'], "_");
        let snapshot_path = snapshot_dir.join(format!("{ts}-{safe_name}.bak"));

        if file_path.exists() {
            std::fs::copy(file_path, &snapshot_path)?;
        } else {
            std::fs::write(&snapshot_path, b"")?;
        }

        Ok(snapshot_path)
    }

    /// Restore a file from a snapshot. Empty snapshot = file was new → delete.
    fn restore_snapshot(&self, file_path: &Path, snapshot_path: &Path) {
        let is_empty = snapshot_path.metadata().map_or(0, |m| m.len()) == 0;
        if is_empty {
            let _ = std::fs::remove_file(file_path);
        } else {
            let _ = std::fs::copy(snapshot_path, file_path);
        }
    }

    /// Return the base directory for snapshots.
    fn snapshot_dir(&self) -> PathBuf {
        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_default();
        home.join(".dtcloud-code")
            .join("undo")
            .join(&self.session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_snapshot_and_undo() {
        let dir = std::env::temp_dir().join("undo_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let test_file = dir.join("test.txt");
        fs::write(&test_file, b"original content").unwrap();

        let mgr = UndoManager::new("test-session");
        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"modified content").unwrap();

        // Undo should restore original.
        let result = mgr.undo();
        assert!(result.is_some());
        let content = fs::read_to_string(&test_file).unwrap();
        assert_eq!(content, "original content");

        // Redo should re-apply modification.
        let result = mgr.redo();
        assert!(result.is_some());
        let content = fs::read_to_string(&test_file).unwrap();
        assert_eq!(content, "modified content");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_new_file_undo_deletes() {
        let dir = std::env::temp_dir().join("undo_test_new");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let test_file = dir.join("new.txt");
        let mgr = UndoManager::new("test-session");
        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"created").unwrap();
        // Undo should delete the file.
        let result = mgr.undo();
        assert!(result.is_some());
        assert!(!test_file.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_redo_cleared_on_new_snapshot() {
        let dir = std::env::temp_dir().join("undo_test_redo");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let test_file = dir.join("redo.txt");
        fs::write(&test_file, b"v1").unwrap();
        let mgr = UndoManager::new("test-session");

        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"v2").unwrap();
        mgr.undo(); // pop v2 → back to v1

        // New snapshot should clear redo.
        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"v3").unwrap();
        // Redo should be empty now.
        assert!(mgr.redo().is_none());

        // Undo should go back to v1 (from the second snapshot).
        let result = mgr.undo();
        assert!(result.is_some());
        let content = fs::read_to_string(&test_file).unwrap();
        assert_eq!(content, "v1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_undo_nothing_to_undo() {
        let mgr = UndoManager::new("empty-session");
        assert!(mgr.undo().is_none());
        assert!(mgr.redo().is_none());
    }

    #[test]
    fn test_multiple_snapshots_chain() {
        let dir = std::env::temp_dir().join("undo_test_chain");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let test_file = dir.join("chain.txt");
        let mgr = UndoManager::new("test-session");

        fs::write(&test_file, b"v1").unwrap();
        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"v2").unwrap();
        mgr.snapshot("test", &test_file).unwrap();
        fs::write(&test_file, b"v3").unwrap();

        // Undo twice: v3 → v2 → v1
        let r1 = mgr.undo();
        assert!(r1.is_some());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "v2");

        let r2 = mgr.undo();
        assert!(r2.is_some());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "v1");

        // Third undo should fail
        assert!(mgr.undo().is_none());

        // Redo twice
        assert!(mgr.redo().is_some());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "v2");
        assert!(mgr.redo().is_some());
        assert_eq!(fs::read_to_string(&test_file).unwrap(), "v3");
        assert!(mgr.redo().is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_snapshot_non_existent_file() {
        let dir = std::env::temp_dir().join("undo_test_missing");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let test_file = dir.join("missing.txt");
        let mgr = UndoManager::new("test-session");
        // Snapshot of a file that doesn't exist yet (new file creation).
        let result = mgr.snapshot("test", &test_file);
        assert!(result.is_ok());

        let _ = fs::remove_dir_all(&dir);
    }
}
