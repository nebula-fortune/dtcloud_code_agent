//! Context compaction: summarize old turns when context window fills up.
//!
//! When `prompt_tokens` reach compactRatio × `context_window`, fold the session:
//! - User turns and prior digests are kept verbatim
//! - The remaining assistant/tool work is summarized in-place
//! - Dropped originals are archived to `~/.dtcloud-code/archive/{timestamp}.jsonl`

use crate::error::Result;
use crate::message::{Message, Role};
use crate::provider::{Provider, Request};
use crate::session::Session;
use std::path::{Path, PathBuf};
use tracing;

/// Compaction configuration.
#[derive(Debug, Clone)]
pub struct CompactionConfig {
    /// Context window in tokens (0 = disable compaction).
    pub context_window: u32,
    /// Ratio of context window to trigger compaction (default 0.8).
    pub compact_ratio: f64,
    /// Directory for archived messages.
    pub archive_dir: PathBuf,
    /// Maximum tokens for the summary digest (0 = no limit).
    pub max_summary_tokens: u32,
    /// Number of most recent messages to always keep verbatim (bypass folding).
    /// This preserves recent context even during compaction.
    pub keep_recent: usize,
}

impl Default for CompactionConfig {
    fn default() -> Self {
        let archive_dir = dirs::dtcloud_code_home().join("archive");
        Self {
            context_window: 0,
            compact_ratio: 0.8,
            archive_dir,
            max_summary_tokens: 500,
            keep_recent: 6,
        }
    }
}

impl CompactionConfig {
    /// Whether compaction is enabled.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.context_window > 0
    }

    /// Token threshold to trigger compaction.
    #[must_use]
    pub fn threshold(&self) -> u32 {
        (f64::from(self.context_window) * self.compact_ratio) as u32
    }

    /// Check if compaction should trigger based on current prompt tokens.
    #[must_use]
    pub fn should_compact(&self, prompt_tokens: u32) -> bool {
        self.enabled() && prompt_tokens >= self.threshold()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compaction_disabled() {
        let cfg = CompactionConfig {
            context_window: 0,
            compact_ratio: 0.8,
            archive_dir: PathBuf::from("/tmp"),
            max_summary_tokens: 500,
            keep_recent: 6,
        };
        assert!(!cfg.enabled());
        assert!(!cfg.should_compact(100));
    }

    #[test]
    fn test_compaction_threshold() {
        let cfg = CompactionConfig {
            context_window: 1000,
            compact_ratio: 0.8,
            archive_dir: PathBuf::from("/tmp"),
            max_summary_tokens: 500,
            keep_recent: 6,
        };
        assert_eq!(cfg.threshold(), 800);
    }

    #[test]
    fn test_compaction_should_compact() {
        let cfg = CompactionConfig {
            context_window: 1000,
            compact_ratio: 0.7,
            archive_dir: PathBuf::from("/tmp"),
            max_summary_tokens: 500,
            keep_recent: 6,
        };
        // 700 is the threshold (1000 * 0.7)
        assert!(!cfg.should_compact(699));
        assert!(cfg.should_compact(700));
        assert!(cfg.should_compact(999));
    }

    #[test]
    fn test_compaction_enabled() {
        let cfg = CompactionConfig {
            context_window: 4096,
            compact_ratio: 0.5,
            archive_dir: PathBuf::from("/tmp"),
            max_summary_tokens: 500,
            keep_recent: 6,
        };
        assert!(cfg.enabled());
    }

    #[test]
    fn test_keep_recent_default() {
        let cfg = CompactionConfig::default();
        assert_eq!(cfg.keep_recent, 6);
    }

    #[test]
    fn test_max_summary_tokens_default() {
        let cfg = CompactionConfig::default();
        assert_eq!(cfg.max_summary_tokens, 500);
    }
}

/// Perform compaction on a session.
/// Returns the number of messages that were folded.
pub async fn compact(
    session: &mut Session,
    provider: &dyn Provider,
    config: &CompactionConfig,
) -> Result<u32> {
    compact_with_session_id(session, provider, config, None).await
}

/// Same as [`compact`] but also records the `session_id` on archived messages
/// so they can be looked up later via [`session_store::load_archived`]. When
/// `session_id` is `None`, falls back to a legacy `.jsonl` archive file (the
/// pre-6.11 behavior) for backward compatibility with callers that don't have
/// a session id at hand.
pub async fn compact_with_session_id(
    session: &mut Session,
    provider: &dyn Provider,
    config: &CompactionConfig,
    session_id: Option<&str>,
) -> Result<u32> {
    if !config.enabled() {
        return Ok(0);
    }

    let messages = session.messages();
    if messages.len() <= 4 {
        return Ok(0); // Too few messages to compact
    }

    tracing::info!(messages = messages.len(), "starting context compaction");

    // Partition: keep system/user/digest messages verbatim + keep_recent most
    // recent messages regardless of role (preserves active context).
    let mut kept = Vec::new();
    let mut to_fold = Vec::new();
    let recent_start = messages.len().saturating_sub(config.keep_recent);

    for (i, msg) in messages.iter().enumerate() {
        let is_recent = i >= recent_start;
        match msg.role {
            Role::System | Role::User => {
                kept.push(msg.clone());
            }
            Role::Assistant => {
                if is_digest(msg) || is_recent {
                    kept.push(msg.clone());
                } else {
                    to_fold.push(msg.clone());
                }
            }
            Role::Tool => {
                if is_recent {
                    kept.push(msg.clone());
                } else {
                    to_fold.push(msg.clone());
                }
            }
        }
    }

    if to_fold.is_empty() {
        return Ok(0);
    }

    // Archive the folded messages.
    if let Some(sid) = session_id {
        match crate::session_store::archive_messages_batch(sid, &to_fold) {
            Ok(()) => {
                tracing::debug!(session_id = %sid, "archived {} messages to SQLite", to_fold.len());
            }
            Err(e) => {
                // SQLite archive is best-effort; fall back to .jsonl so compaction
                // never fails just because the DB is unwritable.
                tracing::warn!(error = %e, "SQLite archive failed, falling back to .jsonl");
                archive_messages(&to_fold, &config.archive_dir).await?;
            }
        }
    } else {
        archive_messages(&to_fold, &config.archive_dir).await?;
    }

    // Summarize the folded content.
    let summary = summarize(&to_fold, provider, config.max_summary_tokens).await?;

    // Build the compacted session.
    let digest = Message {
        role: Role::Assistant,
        content: format!("[Compacted] {summary}"),
        tool_calls: Vec::new(),
        tool_call_id: None,
        is_error: None,
    };

    kept.push(digest);

    // Replace session messages.
    *session = Session::from_messages(kept);

    let folded_count = to_fold.len() as u32;
    tracing::info!(folded = folded_count, "compaction complete");
    Ok(folded_count)
}

/// Check if an assistant message is a digest from prior compaction.
/// Default archive directory: `~/.dtcloud-code/archive`.
#[must_use]
pub fn default_archive_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join(".dtcloud-code").join("archive")
    } else {
        PathBuf::from(".dtcloud-code").join("archive")
    }
}

fn is_digest(msg: &Message) -> bool {
    msg.content.starts_with("[Compacted]")
}

/// Summarize folded messages using the provider.
async fn summarize(
    messages: &[Message],
    provider: &dyn Provider,
    max_summary_tokens: u32,
) -> Result<String> {
    let context: Vec<String> = messages
        .iter()
        .map(|m| {
            let role = match m.role {
                Role::System => "system",
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::Tool => "tool",
            };
            format!(
                "{}: {}",
                role,
                m.content.chars().take(500).collect::<String>()
            )
        })
        .collect();

    let prompt = format!(
        "Summarize the following conversation turns concisely, preserving key facts, decisions, and outcomes:\n\n{}",
        context.join("\n")
    );

    let request = Request {
        messages: std::sync::Arc::new(vec![Message::user(&prompt)]),
        tools: std::sync::Arc::new(Vec::new()),
        model: None,
        reasoning_effort: None,
    };

    let response = provider.complete(request).await?;
    let text = response.text;

    // Truncate summary if it exceeds budget (rough estimate: 4 chars ≈ 1 token).
    // `max_summary_tokens == 0` 表示不限。按字符(非字节)截断，避免多字节 UTF-8
    // 字符中间切断导致 panic（中文/emoji summary）。
    let budget_chars = (max_summary_tokens as usize).saturating_mul(4);
    if budget_chars > 0 && text.chars().count() > budget_chars {
        let truncated: String = text.chars().take(budget_chars).collect();
        Ok(format!("{truncated}…"))
    } else {
        Ok(text)
    }
}

/// Archive messages to a JSONL file. Legacy fallback path; the primary
/// archive target since 6.11 is the SQLite `archived_messages` table via
/// [`crate::session_store::archive_messages_batch`].
async fn archive_messages(messages: &[Message], archive_dir: &Path) -> Result<()> {
    tokio::fs::create_dir_all(archive_dir).await.map_err(|e| {
        crate::error::CoreError::ConfigError(format!("failed to create archive dir: {e}"))
    })?;

    let timestamp = chrono_now();
    let path = archive_dir.join(format!("{timestamp}.jsonl"));

    let mut lines = Vec::new();
    for msg in messages {
        let line = serde_json::to_string(msg).unwrap_or_default();
        lines.push(line);
    }

    let content = lines.join("\n");
    tokio::fs::write(&path, content).await.map_err(|e| {
        crate::error::CoreError::ConfigError(format!("failed to write archive: {e}"))
    })?;

    tracing::debug!(path = %path.display(), "archived {} messages", messages.len());
    Ok(())
}

/// Simple timestamp for archive filenames.
fn chrono_now() -> String {
    // Use std::time as a simple fallback.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{secs}")
}

/// Get the `DTCloud Code Agent` home directory.
mod dirs {
    use std::path::PathBuf;
    pub fn dtcloud_code_home() -> PathBuf {
        if let Ok(home) = std::env::var("HOME") {
            PathBuf::from(home).join(".dtcloud-code")
        } else {
            PathBuf::from(".dtcloud-code")
        }
    }
}
