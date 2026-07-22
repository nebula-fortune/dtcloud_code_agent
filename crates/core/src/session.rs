//! Session: holds conversation messages.

use crate::message::Message;
use std::sync::Arc;

/// A conversation session.
///
/// Messages are stored in an `Arc<Vec<Message>>` so that building a provider
/// `Request` (`messages_arc`) is an O(1) refcount bump rather than cloning the
/// entire history every LLM round — the dominant O(n²) cost over a long
/// session. Mutations (`push`, `extend`, truncation) use `Arc::make_mut`
/// (copy-on-write): since a `Request` is consumed/dropped before the next
/// mutation, the COW clone rarely fires, keeping appends amortized O(1).
#[derive(Debug, Clone, Default)]
pub struct Session {
    messages: Arc<Vec<Message>>,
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
        s.push(Message::system(system));
        s
    }

    /// Replace the leading system message in-place, or insert one if absent.
    /// Used by the TUI's Plan/Build mode switcher to inject a mode-specific
    /// read-only constraint into the agent's system prompt without losing the
    /// rest of the conversation history.
    pub fn replace_system_message(&mut self, system: impl Into<String>) {
        let msg = Message::system(system);
        let msgs = Arc::make_mut(&mut self.messages);
        if msgs
            .first()
            .is_some_and(|m| m.role == crate::message::Role::System)
        {
            msgs[0] = msg;
        } else {
            msgs.insert(0, msg);
        }
    }

    /// Add a message to the session.
    pub fn push(&mut self, msg: Message) {
        Arc::make_mut(&mut self.messages).push(msg);
    }

    /// Get all messages.
    #[must_use]
    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Cheap O(1) snapshot of all messages as a shared `Arc` — for building a
    /// provider `Request` without cloning the whole history each round.
    #[must_use]
    pub fn messages_arc(&self) -> Arc<Vec<Message>> {
        Arc::clone(&self.messages)
    }

    /// Mutably borrow all messages. Used by the agent run loop to truncate tool
    /// results in place after `truncate::post_process_tool_results` — keeps the
    /// edit atomic so the next LLM round sees uniform caps applied rather than a
    /// mix of pre/post-truncation content.
    pub fn messages_mut(&mut self) -> &mut Vec<Message> {
        Arc::make_mut(&mut self.messages)
    }

    /// Take all messages (for building a request).
    pub fn take_messages(&mut self) -> Vec<Message> {
        let arc = std::mem::take(&mut self.messages); // self.messages ← empty
        match Arc::try_unwrap(arc) {
            Ok(v) => v,
            // A Request elsewhere still holds a clone — copy out.
            Err(shared) => (*shared).clone(),
        }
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
        Arc::make_mut(&mut self.messages).clear();
    }

    /// Create a session from existing messages (used after compaction).
    #[must_use]
    pub fn from_messages(messages: Vec<Message>) -> Self {
        Self {
            messages: Arc::new(messages),
        }
    }

    /// Replace the entire message vector. Used by `/resume` to load a prior
    /// session's history from SQLite: the caller loads via
    /// `session_store::load_session(id)` then installs it here. Preserves the
    /// leading system message if the new history lacks one — agents always
    /// expect a system message at index 0.
    pub fn set_messages(&mut self, messages: Vec<Message>) {
        let had_system = self
            .messages
            .first()
            .is_some_and(|m| m.role == crate::message::Role::System);
        let new_has_system = messages
            .first()
            .is_some_and(|m| m.role == crate::message::Role::System);
        if had_system && !new_has_system {
            // Pull the existing system message out without cloning the whole vec
            // when possible (we're about to replace storage anyway).
            let mut combined = Vec::with_capacity(messages.len() + 1);
            if let Some(sys) = self.messages.first().cloned() {
                combined.push(sys);
            }
            combined.extend(messages);
            self.messages = Arc::new(combined);
        } else {
            self.messages = Arc::new(messages);
        }
    }

    /// Append a batch of messages in order. Convenience over repeated `push`.
    pub fn extend_from(&mut self, messages: impl IntoIterator<Item = Message>) {
        Arc::make_mut(&mut self.messages).extend(messages);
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
