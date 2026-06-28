//! Session persistence: save/restore conversation sessions to disk.

use crate::message::Message;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Get the sessions directory for a project.
pub fn sessions_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(home).join(".reasonix").join("sessions");
    std::fs::create_dir_all(&dir).ok();
    dir
}

/// Generate a session ID (timestamp-based).
pub fn new_session_id() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{}", secs)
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
