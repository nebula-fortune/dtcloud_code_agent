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

    /// Replace the leading system message in-place, or insert one if absent.
    /// Used by the TUI's Plan/Build mode switcher to inject a mode-specific
    /// read-only constraint into the agent's system prompt without losing the
    /// rest of the conversation history.
    pub fn replace_system_message(&mut self, system: impl Into<String>) {
        let msg = Message::system(system);
        if self
            .messages
            .first()
            .is_some_and(|m| m.role == crate::message::Role::System)
        {
            self.messages[0] = msg;
        } else {
            self.messages.insert(0, msg);
        }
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

    /// Mutably borrow all messages. Used by the agent run loop to atomically
    /// swap in a truncated message vec after `truncate::post_process_tool_results`
    /// — keeps the swap atomic so the next LLM round sees uniform caps applied
    /// rather than a mix of pre/post-truncation content.
    pub fn messages_mut(&mut self) -> &mut Vec<Message> {
        &mut self.messages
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

    /// Replace the entire message vector. Used by `/resume` to load a prior
    /// session's history from SQLite: the caller loads via
    /// `session_store::load_session(id)` then installs it here. Preserves the
    /// leading system message if the new history lacks one — agents always
    /// expect a system message at index 0.
    pub fn set_messages(&mut self, messages: Vec<Message>) {
        let had_system = self.messages.first().is_some_and(|m| m.role == crate::message::Role::System);
        let new_has_system = messages.first().is_some_and(|m| m.role == crate::message::Role::System);
        if had_system && !new_has_system {
            let sys = self.messages.remove(0);
            let mut combined = Vec::with_capacity(messages.len() + 1);
            combined.push(sys);
            combined.extend(messages);
            self.messages = combined;
        } else {
            self.messages = messages;
        }
    }

    /// Append a batch of messages in order. Convenience over repeated `push`.
    pub fn extend_from(&mut self, messages: impl IntoIterator<Item = Message>) {
        self.messages.extend(messages);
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
    fn test_session_replace_system_message_existing() {
        let mut s = Session::with_system("original");
        s.push(Message::user("hi"));
        s.replace_system_message("PLAN MODE");
        assert_eq!(s.len(), 2); // system + user preserved
        assert_eq!(s.messages()[0].content, "PLAN MODE");
        assert_eq!(s.messages()[1].content, "hi");
    }

    #[test]
    fn test_session_replace_system_message_absent() {
        let mut s = Session::new();
        s.push(Message::user("hi"));
        s.replace_system_message("inserted");
        assert_eq!(s.len(), 2);
        assert_eq!(s.messages()[0].content, "inserted");
        assert_eq!(s.messages()[1].content, "hi");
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
