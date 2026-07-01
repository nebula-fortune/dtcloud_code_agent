//! Session: holds conversation messages.

use crate::message::Message;

/// A conversation session.
#[derive(Debug, Clone, Default)]
pub struct Session {
    messages: Vec<Message>,
}

impl Session {
    /// Create an empty session.
    #[must_use]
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
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Take all messages (for building a request).
    pub fn take_messages(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.messages)
    }

    /// Number of messages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// Whether the session is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Last message, if any.
    #[must_use]
    pub fn last(&self) -> Option<&Message> {
        self.messages.last()
    }

    /// Clear all messages.
    pub fn clear(&mut self) {
        self.messages.clear();
    }

    /// Create a session from existing messages (used after compaction).
    #[must_use]
    pub fn from_messages(messages: Vec<Message>) -> Self {
        Self { messages }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_session_new_is_empty() {
        let s = Session::new();
        assert!(s.is_empty());
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn test_session_with_system() {
        let s = Session::with_system("hello");
        assert!(!s.is_empty());
        assert_eq!(s.len(), 1);
        assert_eq!(s.messages()[0].content, "hello");
    }

    #[test]
    fn test_session_push_and_messages() {
        let mut s = Session::new();
        s.push(Message::user("hi"));
        s.push(Message::user("there"));
        assert_eq!(s.len(), 2);
        assert_eq!(s.messages()[1].content, "there");
    }

    #[test]
    fn test_session_last() {
        let mut s = Session::new();
        assert!(s.last().is_none());
        s.push(Message::user("final"));
        assert_eq!(s.last().unwrap().content, "final");
    }

    #[test]
    fn test_session_clear() {
        let mut s = Session::new();
        s.push(Message::user("x"));
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn test_session_take_messages() {
        let mut s = Session::new();
        s.push(Message::user("a"));
        s.push(Message::user("b"));
        let taken = s.take_messages();
        assert_eq!(taken.len(), 2);
        assert!(s.is_empty()); // original session is now empty
    }

    #[test]
    fn test_session_from_messages() {
        let msgs = vec![Message::system("s"), Message::user("u")];
        let s = Session::from_messages(msgs);
        assert_eq!(s.len(), 2);
    }
}
