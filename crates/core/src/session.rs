//! Session: holds conversation messages.

use crate::message::Message;

/// A conversation session.
#[derive(Debug, Clone, Default)]
pub struct Session {
    messages: Vec<Message>,
}

impl Session {
    /// Create an empty session.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a session with an initial system prompt.
    pub fn with_system(system: impl Into<String>) -> Self {
        let mut s = Self::new();
        s.messages.push(Message::system(system));
        s
    }

    /// Add a message to the session.
    pub fn push(&mut self, msg: Message) {
        self.messages.push(msg);
    }

    /// Get all messages.
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Take all messages (for building a request).
    pub fn take_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.messages)
    }

    /// Number of messages.
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether the session is empty.
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Last message, if any.
    pub fn last(&self) -> Option<&Message> {
        self.messages.last()
    }

    /// Clear all messages.
    pub fn clear(&mut self) {
        self.messages.clear();
    }

    /// Create a session from existing messages (used after compaction).
    pub fn from_messages(messages: Vec<Message>) -> Self {
        Self { messages }
    }
}
