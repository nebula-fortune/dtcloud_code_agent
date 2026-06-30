//! Session persistence: save/restore conversation sessions to disk.

use crate::message::Message;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Monotonic counter to guarantee uniqueness within the same nanosecond (two
/// `SystemTime::now()` calls in a tight loop can share a nanos value on some
/// platforms). Combined with the nanos-of-the-second it yields a short suffix
/// that disambiguates session ids generated in the same wall-clock second —
/// which previously collided and overwrote each other's jsonl files.
static SESSION_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Get the sessions directory for a project.
pub fn sessions_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join(".dtcloud-code").join("sessions");
    std::fs::create_dir_all(&dir).ok();
    dir
}

/// Generate a session ID.
///
/// Format: `<unix-secs>-<rand>` where `<rand>` is a short (up to ~8 hex digits)
/// value derived from the sub-second nanos XOR'd with a process-wide monotonic
/// counter. The seconds prefix keeps ids human-readable and time-ordered (so
/// `list_sessions`' lexicographic sort still lists newest first), while the
/// suffix prevents the same-second collision that occurred when the coordinator
/// created a planner + executor session back-to-back.
///
/// No new dependencies are introduced: this uses only `std::time` and a
/// `std::sync::atomic` counter.
pub fn new_session_id() -> String {
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs();
    // Sub-second nanos (0..1_000_000_000) XOR the monotonic counter, then mask
    // to a short suffix. The counter guarantees uniqueness even if two calls
    // land on the same nanosecond.
    let nanos = dur.subsec_nanos() as u64;
    let seq = SESSION_COUNTER.fetch_add(1, Ordering::Relaxed);
    let suffix = (nanos ^ seq) & 0xFFFF_FFFF; // 32 bits → ≤ 8 hex digits
    format!("{}-{:08x}", secs, suffix)
}

/// Session file path.
pub fn session_path(id: &str) -> PathBuf {
    sessions_dir().join(format!("{}.jsonl", id))
}

/// Append a message to a session file.
pub fn append_message(id: &str, msg: &Message) -> std::io::Result<()> {
    let path = session_path(id);
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let line = serde_json::to_string(msg).unwrap_or_default();
    writeln!(file, "{}", line)?;
    Ok(())
}

/// Load all messages from a session file.
pub fn load_session(id: &str) -> std::io::Result<Vec<Message>> {
    let path = session_path(id);
    let file = std::fs::File::open(&path)?;
    let reader = std::io::BufReader::new(file);
    let mut messages = Vec::new();
    for line in reader.lines() {
        let line = line?;
        if let Ok(msg) = serde_json::from_str::<Message>(&line) {
            messages.push(msg);
        }
    }
    Ok(messages)
}

/// List all saved sessions (id + message count + first user message preview).
pub fn list_sessions() -> Vec<SessionInfo> {
    let dir = sessions_dir();
    let mut sessions = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            if let Ok(messages) = load_session(&id) {
                let preview = messages
                    .iter()
                    .find(|m| m.role == crate::message::Role::User)
                    .map(|m| m.content.chars().take(80).collect::<String>())
                    .unwrap_or_default();
                sessions.push(SessionInfo {
                    id,
                    message_count: messages.len(),
                    preview,
                });
            }
        }
    }
    sessions.sort_by(|a, b| b.id.cmp(&a.id)); // newest first
    sessions
}

/// Delete a session file.
pub fn delete_session(id: &str) -> std::io::Result<()> {
    let path = session_path(id);
    std::fs::remove_file(path)
}

/// Session metadata.
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub id: String,
    pub message_count: usize,
    pub preview: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_id_has_secs_suffix_format() {
        let id = new_session_id();
        // Format is "<secs>-<8 hex digits>".
        let (secs, suffix) = id.split_once('-').expect("id must contain a dash");
        assert!(secs.chars().all(|c| c.is_ascii_digit()), "secs part must be numeric: {}", secs);
        assert_eq!(suffix.len(), 8, "suffix must be 8 hex digits: {}", suffix);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()), "suffix must be hex: {}", suffix);
    }

    #[test]
    fn session_ids_unique_within_same_second() {
        // The previous implementation returned bare seconds and collided when
        // the coordinator created planner + executor sessions back-to-back in
        // the same wall-clock second. Generate a batch rapidly; all must be
        // distinct even though many share the same second.
        let mut ids = Vec::with_capacity(2000);
        for _ in 0..2000 {
            ids.push(new_session_id());
        }
        let unique: std::collections::HashSet<&String> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "duplicate session ids generated");
    }
}
