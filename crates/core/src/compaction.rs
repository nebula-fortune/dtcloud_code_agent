//! Context compaction: summarize old turns when context window fills up.
//!
//! When `prompt_tokens` reach compactRatio × `context_window`, fold the session:
//! - User turns are kept verbatim
//! - The remaining assistant/tool work (including **prior digests** outside the
//!   recent window — 增量合并,防 digest 逐次堆叠) is summarized in-place
//! - The compacted projection is persisted back to the sessions table
//!   (originals archived to `archived_messages`, audit in `compaction_events`),
//!   so resume loads the compacted view instead of bouncing back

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
///
/// `cancel` is plumbed into the LLM summarize call so Ctrl-C during
/// compaction aborts the provider request instead of hanging.
pub async fn compact(
    session: &mut Session,
    provider: &dyn Provider,
    config: &CompactionConfig,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<u32> {
    compact_with_session_id(session, provider, config, None, None, cancel).await
}

/// Configuration used by the manual `/compact` slash command: forces
/// compaction regardless of token thresholds (`context_window: 1` ⇒ enabled;
/// the phased entry points below bypass `should_compact`).
#[must_use]
pub fn manual_config() -> CompactionConfig {
    CompactionConfig {
        context_window: 1,
        compact_ratio: 0.0,
        archive_dir: default_archive_dir(),
        max_summary_tokens: 512,
        keep_recent: 6,
    }
}

/// A compaction plan produced by [`plan_and_archive`].
///
/// Carries everything the lock-free [`summarize_folded`] and the final
/// [`apply_plan`] need, so the slow LLM summarize call can run **without**
/// holding the agent lock — the `/compact` handler splits compaction into
/// three phases precisely to avoid freezing concurrent callers (`/bg`, serve)
/// for a whole LLM turn.
pub struct CompactionPlan {
    /// Messages to keep verbatim (system/user/digests + the recent window).
    pub kept: Vec<Message>,
    /// Messages folded into the summary.
    pub to_fold: Vec<Message>,
    /// Total message count at partition time. [`apply_plan`] preserves any
    /// messages appended by concurrent writers past this index, so dropping
    /// the lock during summarize never loses data.
    pub partition_len: usize,
    /// Token budget the summary must respect (carried so [`summarize_folded`]
    /// needs no extra config).
    pub max_summary_tokens: u32,
}

/// Phase 1 (hold the agent lock): partition the session into kept/folded and
/// archive the folded messages. Returns `None` when there is nothing to fold
/// (compaction disabled, too few messages, or nothing eligible).
pub async fn plan_and_archive(
    session: &Session,
    config: &CompactionConfig,
    session_id: Option<&str>,
) -> Result<Option<CompactionPlan>> {
    if !config.enabled() {
        return Ok(None);
    }

    let messages = session.messages();
    if messages.len() <= 4 {
        return Ok(None); // Too few messages to compact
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
                // 非最近窗口内的旧 digest 一并折叠进下一次摘要（增量合并，
                // 对标 OpenCode「增量更新旧摘要而非重来」）——否则多次压缩
                // 后 digest 逐条堆叠，摘要区越长越占上下文。旧 digest 的
                // 原文仍留 archived_messages，不丢信息。
                if is_recent {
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
        return Ok(None);
    }
    let partition_len = messages.len();

    // Archive the folded messages. `archive_messages_batch` is a synchronous
    // rusqlite big-transaction call — push it off the async worker.
    if let Some(sid) = session_id {
        let sid_owned = sid.to_string();
        let archived = to_fold.clone();
        let archive_result = tokio::task::spawn_blocking(move || {
            crate::session_store::archive_messages_batch(&sid_owned, &archived)
        })
        .await;
        match archive_result {
            Ok(Ok(())) => {
                tracing::debug!(session_id = %sid, "archived {} messages to SQLite", to_fold.len());
            }
            Ok(Err(e)) => {
                // SQLite archive is best-effort; fall back to .jsonl so compaction
                // never fails just because the DB is unwritable.
                tracing::warn!(error = %e, "SQLite archive failed, falling back to .jsonl");
                archive_messages(&to_fold, &config.archive_dir).await?;
            }
            Err(join_err) => {
                tracing::warn!(error = %join_err, "SQLite archive task failed, falling back to .jsonl");
                archive_messages(&to_fold, &config.archive_dir).await?;
            }
        }
    } else {
        archive_messages(&to_fold, &config.archive_dir).await?;
    }

    Ok(Some(CompactionPlan {
        kept,
        to_fold,
        partition_len,
        max_summary_tokens: config.max_summary_tokens,
    }))
}

/// Phase 2 (**no agent lock**): summarize the folded messages via the provider.
/// This is the slow LLM call; running it lock-free lets concurrent callers
/// (`/bg`, serve) proceed instead of freezing for the whole turn.
///
/// `cancel` aborts the provider request (Ctrl-C during a `/compact`).
pub async fn summarize_folded(
    plan: &CompactionPlan,
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<String> {
    summarize(&plan.to_fold, provider, plan.max_summary_tokens, cancel).await
}

/// Phase 3 (hold the agent lock): replace the folded prefix with a digest.
///
/// Messages appended by concurrent writers after
/// [`CompactionPlan::partition_len`] are preserved verbatim after the digest,
/// so the lock-free summarize window never causes data loss.
///
/// 2026-10 起投影同时落盘：`sessions` 表整体重写为压缩后视图（原件在
/// `archived_messages`、审计在 `compaction_events`），resume 加载的即压缩
/// 后上下文——此前仅改内存,resume 会把上下文「回弹」到压缩前。
///
/// `tokens_before` 记录触发时的 prompt token 数（自动压缩路径有值；手动
/// `/compact` 可传 `None`），随事件入库供阈值调优与审计。
pub async fn apply_plan(
    session: &mut Session,
    plan: &CompactionPlan,
    summary: String,
    session_id: Option<&str>,
    tokens_before: Option<u32>,
) -> u32 {
    // journal 化（omp 吸收）：digest 带轻量锚点（折叠数/分区边界），
    // 事件全量记录到 SQLite——压缩从「破坏性改写」变为「可审计的投影」。
    let digest = Message {
        role: Role::Assistant,
        content: format!(
            "[Compacted folded={} boundary={}] {summary}",
            plan.to_fold.len(),
            plan.partition_len
        ),
        tool_calls: Vec::new(),
        tool_call_id: None,
        is_error: None,
        attachments: Vec::new(),
    };

    let mut final_msgs = plan.kept.clone();
    final_msgs.push(digest);
    // Preserve any messages appended by concurrent writers (e.g. `/bg` tasks)
    // during the lock-free summarize window — never lose them.
    if let Some(tail) = session.messages().get(plan.partition_len..) {
        final_msgs.extend(tail.iter().cloned());
    }
    *session = Session::from_messages(final_msgs);

    let active_sid = session_id.filter(|sid| !sid.is_empty());
    if let Some(sid) = active_sid {
        // 投影落盘：先屏障刷净 batcher 的滞后队列（否则重写后迟到的消息
        // 会在尾部重复），再单事务整体重写会话行。失败仅告警——内存态
        // 仍是权威，损失的只是 resume 时的压缩视图（回退到旧行为）。
        crate::agent::batcher::flush_barrier().await;
        let msgs = session.messages().to_vec();
        let sid_owned = sid.to_string();
        let rewrite = move || crate::session_store::rewrite_session(&sid_owned, &msgs);
        let rewrite_result = if tokio::runtime::Handle::try_current().is_ok() {
            tokio::task::spawn_blocking(rewrite).await
        } else {
            Ok(rewrite())
        };
        if let Err(e) = rewrite_result.unwrap_or_else(|join_err| {
            Err(std::io::Error::other(format!(
                "rewrite join failed: {join_err}"
            )))
        }) {
            tracing::warn!(error = %e, "compaction projection rewrite failed (resume will see pre-compaction view)");
        }

        // journal：压缩事件落 SQLite（best-effort——审计增强，不阻塞主路径）。
        if let Err(e) = crate::session_store::record_compaction_event(
            sid,
            plan.to_fold.len(),
            plan.partition_len,
            plan.kept.len(),
            &summary,
            tokens_before,
        ) {
            tracing::warn!(error = %e, "compaction event journal write failed (non-fatal)");
        }
    }

    let folded_count = plan.to_fold.len() as u32;
    tracing::info!(folded = folded_count, "compaction complete");
    folded_count
}

/// Same as [`compact`] but also records the `session_id` on archived messages
/// so they can be looked up later via [`crate::session_store::load_archived`]. When
/// `session_id` is `None`, falls back to a legacy `.jsonl` archive file (the
/// pre-6.11 behavior) for backward compatibility with callers that don't have
/// a session id at hand.
pub async fn compact_with_session_id(
    session: &mut Session,
    provider: &dyn Provider,
    config: &CompactionConfig,
    session_id: Option<&str>,
    tokens_before: Option<u32>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<u32> {
    let Some(plan) = plan_and_archive(session, config, session_id).await? else {
        return Ok(0);
    };
    let summary = summarize_folded(&plan, provider, cancel).await?;
    Ok(apply_plan(session, &plan, summary, session_id, tokens_before).await)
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

/// Summarize folded messages using the provider.
async fn summarize(
    messages: &[Message],
    provider: &dyn Provider,
    max_summary_tokens: u32,
    cancel: &tokio_util::sync::CancellationToken,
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
        max_tokens: None,
    };

    let response = provider.complete(request, cancel).await?;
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

/// Get the `DTCode` home directory.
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

#[cfg(test)]
mod lock_split_tests {
    use super::*;

    /// `n` alternating user/assistant messages; non-recent assistant turns
    /// become foldable.
    fn alt_session(n: usize) -> Session {
        let mut msgs = Vec::new();
        for i in 0..n {
            if i % 2 == 0 {
                msgs.push(Message::user(format!("u{i}")));
            } else {
                msgs.push(Message::assistant(format!("a{i}")));
            }
        }
        Session::from_messages(msgs)
    }

    fn temp_config() -> CompactionConfig {
        CompactionConfig {
            context_window: 1,
            compact_ratio: 0.0,
            archive_dir: std::env::temp_dir().join(format!(
                "dtcloud-compact-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
            max_summary_tokens: 512,
            keep_recent: 6,
        }
    }

    #[tokio::test]
    async fn apply_plan_preserves_messages_appended_after_partition() {
        // 10 messages, keep_recent=6 → indices [0,4) foldable, so the two
        // non-recent assistant turns (at 1 and 3) fold. partition_len = 10.
        let cfg = temp_config();
        let mut session = alt_session(10);
        let plan = plan_and_archive(&session, &cfg, None)
            .await
            .expect("plan ok")
            .expect("something to fold");
        assert_eq!(plan.partition_len, 10);
        assert_eq!(plan.to_fold.len(), 2);

        // Simulate a concurrent writer (e.g. a `/bg` task) appending two
        // messages during the lock-free summarize window.
        session.messages_mut().push(Message::user("concurrent-1"));
        session.messages_mut().push(Message::user("concurrent-2"));

        let folded = apply_plan(&mut session, &plan, "SUM".to_string(), None, None).await;
        assert_eq!(folded, 2);

        let msgs = session.messages();
        // The digest replaces the folded prefix…
        let digest_idx = msgs
            .iter()
            .position(|m| m.content.starts_with("[Compacted") && m.content.ends_with("SUM"))
            .expect("digest present");
        // …and the two concurrently-appended messages survive, in order,
        // after it. This is the key invariant: dropping the lock during the
        // LLM summarize must never lose concurrent writes.
        let tail: Vec<String> = msgs[digest_idx + 1..]
            .iter()
            .map(|m| m.content.clone())
            .collect();
        assert_eq!(tail, vec!["concurrent-1", "concurrent-2"]);

        let _ = std::fs::remove_dir_all(&cfg.archive_dir);
    }

    #[tokio::test]
    async fn plan_returns_none_when_too_few_messages() {
        let cfg = temp_config();
        // 4 messages hits the "<= 4 ⇒ too few" boundary.
        let session = alt_session(4);
        assert!(plan_and_archive(&session, &cfg, None)
            .await
            .unwrap()
            .is_none());
        let _ = std::fs::remove_dir_all(&cfg.archive_dir);
    }

    /// 增量摘要:二次压缩时非最近窗口内的旧 digest 折叠进新摘要——最终
    /// 会话只保留一条 digest,而不是逐次堆叠(对标 OpenCode 的增量更新)。
    #[tokio::test]
    async fn second_compaction_folds_prior_digest_into_single_summary() {
        let cfg = temp_config();
        let mut session = alt_session(10);
        let plan1 = plan_and_archive(&session, &cfg, None)
            .await
            .unwrap()
            .expect("first fold");
        apply_plan(&mut session, &plan1, "SUM1".into(), None, None).await;
        assert_eq!(
            session
                .messages()
                .iter()
                .filter(|m| m.content.starts_with("[Compacted"))
                .count(),
            1,
            "one digest after first compaction"
        );

        // 追加更多轮次,把第一次的 digest 挤出 keep_recent 窗口。
        for i in 0..8 {
            let m = if i % 2 == 0 {
                Message::user(format!("extra-u{i}"))
            } else {
                Message::assistant(format!("extra-a{i}"))
            };
            session.messages_mut().push(m);
        }
        let plan2 = plan_and_archive(&session, &cfg, None)
            .await
            .unwrap()
            .expect("second fold");
        assert!(
            plan2
                .to_fold
                .iter()
                .any(|m| m.content.starts_with("[Compacted")),
            "prior digest outside the recent window must fold into the next summary"
        );
        apply_plan(&mut session, &plan2, "SUM2".into(), None, None).await;
        assert_eq!(
            session
                .messages()
                .iter()
                .filter(|m| m.content.starts_with("[Compacted"))
                .count(),
            1,
            "digests must merge, not stack"
        );
        let digest = session
            .messages()
            .iter()
            .find(|m| m.content.starts_with("[Compacted"))
            .unwrap();
        assert!(digest.content.contains("SUM2"));

        let _ = std::fs::remove_dir_all(&cfg.archive_dir);
    }
}
