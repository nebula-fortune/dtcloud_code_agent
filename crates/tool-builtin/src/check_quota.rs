//! `check_quota` tool: report remaining token quota for a configured model.
//!
//! Model may call this at any point in the conversation to learn how much
//! of the named model's hourly / weekly budget is left, and decide whether
//! to keep the conversation concise or wrap up early. The model name is
//! the same one used in the API call header, so the model always knows it.

use async_trait::async_trait;
use chrono::Utc;
use dtcloud_code_config::quota::QuotaConfig;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::quota_log::UsageLog;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;
use std::sync::Arc;

pub struct CheckQuota {
    pub config: Arc<QuotaConfig>,
    pub log: Arc<UsageLog>,
}

impl CheckQuota {
    #[must_use]
    pub fn new(config: Arc<QuotaConfig>, log: Arc<UsageLog>) -> Self {
        Self { config, log }
    }
}

#[derive(Debug, Default, Deserialize)]
struct CheckQuotaArgs {
    /// Provider/model name (e.g. "claude-3-5-sonnet"). REQUIRED — model
    /// always knows its own name from the API call.
    #[serde(default)]
    model: Option<String>,
}

#[async_trait]
impl Tool for CheckQuota {
    fn name(&self) -> &'static str {
        "check_quota"
    }

    fn description(&self) -> &'static str {
        "Query remaining token quota for a configured model. Required arg: \
         `{\"model\": \"<name>\"}` (use the same name as in your API call header). \
         Returns hourly window + weekly remaining (prompt + completion tokens; \
         cached excluded). Returns \"no quota configured\" when the model has \
         no entry in dtcloud-code.toml `[quota.*]`."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "model": {
                    "type": "string",
                    "description": "Provider/model name (e.g. \"claude-3-5-sonnet\"). Use the same name as in your API call header."
                }
            },
            "required": ["model"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    fn parallel_safe(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: CheckQuotaArgs = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;
        let model = args.model.ok_or_else(|| {
            dtcloud_code_core::error::CoreError::ToolError(
                "missing required arg: model (call with {\"model\": \"<your-model-name>\"})".into(),
            )
        })?;
        if model.is_empty() {
            return Ok("empty model name — call with {\"model\": \"<name>\"}".to_string());
        }
        let quota = match self.config.models.get(&model) {
            Some(q) => q,
            None => {
                // Round-2 review fix: when the model name the model called
                // us with doesn't match any `[quota.*]` key, try to find a
                // near-match (substring in either direction) and surface it
                // as a `did you mean`. This unblocks the common case where
                // the model uses its wire id (`claude-3-5-sonnet-20240620`)
                // but the user wrote the short family name
                // (`claude-3-5-sonnet`) in their config. Stays quiet when
                // nothing resembles the input so the legacy "no quota
                // configured" message remains truthful for unknowns.
                let suggestion = self
                    .config
                    .models
                    .keys()
                    .find(|k| k.contains(&model) || model.contains(k.as_str()))
                    .map(|k| format!(" (did you mean `{k}`?)"));
                return Ok(format!(
                    "no quota configured for model '{model}'{maybe}",
                    maybe = suggestion.unwrap_or_default(),
                ));
            }
        };
        let now = Utc::now();
        let (used_w, used_week, max_w, max_week) =
            self.log.aggregate(&model, quota, now).map_err(|e| {
                dtcloud_code_core::error::CoreError::ToolError(format!("usage log error: {e}"))
            })?;
        let rem_w = max_w.saturating_sub(used_w);
        let pct_w = if max_w > 0 {
            100.0 * (rem_w as f64) / (max_w as f64)
        } else {
            100.0
        };
        let window_line = format!(
            "  window:    used {used_w_fmt} / {max_w_fmt} tokens ({rem_w_fmt} remaining, {pct_w:.1}% left)",
            used_w_fmt = fmt_thousands(used_w),
            max_w_fmt = fmt_thousands(max_w),
            rem_w_fmt = fmt_thousands(rem_w),
        );
        // When `weekly_tokens` is None (or 0) we previously printed
        // "used 0 / 0 tokens (100.0% remaining)" — which misled the model into
        // thinking the weekly budget was fully intact. Be explicit instead.
        let weekly_line = if max_week > 0 {
            let rem_week = max_week.saturating_sub(used_week);
            let pct_week = 100.0 * (rem_week as f64) / (max_week as f64);
            format!(
                "  weekly:    used {used_week_fmt} / {max_week_fmt} tokens ({rem_week_fmt} remaining, {pct_week:.1}% left)",
                used_week_fmt = fmt_thousands(used_week),
                max_week_fmt = fmt_thousands(max_week),
                rem_week_fmt = fmt_thousands(rem_week),
            )
        } else {
            "  weekly:    not configured".to_string()
        };
        Ok(format!("{model} quota:\n{window_line}\n{weekly_line}",))
    }
}

/// Format `n` with comma thousands separators (e.g. 120000 -> "120,000").
/// No external dep needed — keeps the tool self-contained.
fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    if s.len() <= 3 {
        return s;
    }
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, b) in bytes.iter().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.insert(0, ',');
        }
        out.insert(0, *b as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use dtcloud_code_config::quota::{ModelQuota, QuotaConfig, WindowType};
    use dtcloud_code_core::quota_log::{UsageEntry, UsageLog};
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn build_check_quota(quota: QuotaConfig, log: &Arc<UsageLog>) -> CheckQuota {
        CheckQuota::new(Arc::new(quota), Arc::clone(log))
    }

    fn quota_with(week_total: u64) -> QuotaConfig {
        let mut models = HashMap::new();
        models.insert(
            "claude-3-5-sonnet".into(),
            ModelQuota {
                window: WindowType::Rolling,
                window_hours: 5,
                tokens_per_window: 200_000,
                weekly_tokens: Some(week_total),
            },
        );
        QuotaConfig {
            models,
            ..Default::default()
        }
    }

    fn add_entry(log: &UsageLog, model: &str, mins_ago: i64, prompt: u32, completion: u32) {
        let ts = Utc::now() - Duration::minutes(mins_ago);
        log.append_strict(&UsageEntry {
            ts,
            provider: "test".into(),
            model: model.into(),
            // Match production: tests pre-C2 passed only the model id; the
            // aggregate path now also consults `model_alias`, so the tests
            // here intentionally leave it None (the old behaviour still works).
            model_alias: None,
            prompt,
            completion,
            cached: 0,
        })
        .unwrap();
    }

    #[tokio::test]
    async fn reports_remaining_when_configured() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        // `mins_ago = 1` 让 entry 落在当前 minute——避免周一 00:00 UTC
        // 边界时 30 分钟前的 entry 落在上周，导致 weekly 聚合得 0。
        // （CI 在 UTC 跑；本地在 UTC+8 跑也安全——entry 始终在 now 之前 < 1min）
        add_entry(&log, "claude-3-5-sonnet", 1, 100_000, 20_000);

        let tool = build_check_quota(quota_with(750_000), &log);
        let out = tool
            .execute(serde_json::json!({"model": "claude-3-5-sonnet"}))
            .await
            .unwrap();
        assert!(out.contains("claude-3-5-sonnet"), "{out}");
        assert!(out.contains("120,000"), "used 120k should appear: {out}");
        assert!(out.contains("200,000"), "max 200k should appear: {out}");
        assert!(out.contains("40.0%"), "40% remaining (80k of 200k): {out}");
        assert!(out.contains("630,000"), "weekly remaining: {out}");
    }

    #[tokio::test]
    async fn rejects_missing_model_arg() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let tool = build_check_quota(QuotaConfig::default(), &log);
        let err = tool.execute(serde_json::json!({})).await.unwrap_err();
        assert!(
            err.to_string().contains("missing required arg"),
            "got: {err}"
        );
    }

    #[tokio::test]
    async fn says_no_quota_when_model_unconfigured() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        let tool = build_check_quota(quota_with(0), &log);
        let out = tool
            .execute(serde_json::json!({"model": "unknown-model"}))
            .await
            .unwrap();
        assert!(out.contains("no quota configured"), "{out}");
        // 无相似键时不应有 did-you-mean 后缀.
        assert!(!out.contains("did you mean"), "{out}");
    }

    /// Round-2 review fix: when the queried model doesn't match a config
    /// key but a substring-overlapping key exists, surface it as a
    /// `did you mean` hint so the model/user can spot the typo or alias
    /// mismatch instead of staring at a blank "no quota configured".
    /// Conversely, an unrelated name must NOT trigger a misleading hint.
    #[tokio::test]
    async fn reports_did_you_mean_on_partial_match() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        // Scenario 1: config uses the short family name, model queries
        // with the dated wire id — substring match in the model-to-key
        // direction surfaces the configured key.
        let tool = build_check_quota(quota_with(0), &log);
        let out = tool
            .execute(serde_json::json!({"model": "claude-3-5-sonnet-20240620"}))
            .await
            .unwrap();
        assert!(
            out.contains("did you mean `claude-3-5-sonnet`?"),
            "did-you-mean should hint at the configured short name, got: {out}"
        );

        // Scenario 2: config uses the dated wire id, model queries
        // with the short family name — substring match in the
        // key-to-model direction.
        let dir2 = TempDir::new().unwrap();
        let log2 = Arc::new(UsageLog::open(dir2.path().join("u.jsonl")));
        let mut models = HashMap::new();
        models.insert(
            "claude-3-5-sonnet-20240620".into(),
            ModelQuota {
                window: WindowType::Rolling,
                window_hours: 5,
                tokens_per_window: 200_000,
                weekly_tokens: Some(750_000),
            },
        );
        let tool = build_check_quota(
            QuotaConfig {
                models,
                ..Default::default()
            },
            &log2,
        );
        let out = tool
            .execute(serde_json::json!({"model": "claude-3-5-sonnet"}))
            .await
            .unwrap();
        assert!(
            out.contains("did you mean `claude-3-5-sonnet-20240620`?"),
            "did-you-mean should hint at the configured long name, got: {out}"
        );

        // Scenario 3: completely unrelated name must NOT trigger a hint —
        // silence is more truthful than a wrong suggestion.
        let out = tool
            .execute(serde_json::json!({"model": "totally-different-name"}))
            .await
            .unwrap();
        assert!(
            !out.contains("did you mean"),
            "irrelevant input must not trigger did-you-mean, got: {out}"
        );
    }

    #[tokio::test]
    async fn respects_explicit_model_argument() {
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        add_entry(&log, "gpt-4o", 5, 5_000, 1_000);
        let tool = build_check_quota(QuotaConfig::default(), &log);
        let out = tool
            .execute(serde_json::json!({"model": "gpt-4o"}))
            .await
            .unwrap();
        assert!(
            out.contains("no quota configured for model 'gpt-4o'"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn weekly_tokens_unconfigured_says_not_configured() {
        // Models without weekly_tokens must NOT report a misleading
        // "100% remaining" line. Show "not configured" instead.
        let dir = TempDir::new().unwrap();
        let log = Arc::new(UsageLog::open(dir.path().join("u.jsonl")));
        add_entry(&log, "claude-3-5-sonnet", 30, 50_000, 10_000);

        let mut models = HashMap::new();
        models.insert(
            "claude-3-5-sonnet".into(),
            ModelQuota {
                window: WindowType::Rolling,
                window_hours: 5,
                tokens_per_window: 200_000,
                weekly_tokens: None,
            },
        );
        let cfg = QuotaConfig {
            models,
            ..Default::default()
        };

        let tool = build_check_quota(cfg, &log);
        let out = tool
            .execute(serde_json::json!({"model": "claude-3-5-sonnet"}))
            .await
            .unwrap();
        assert!(
            out.contains("weekly:    not configured"),
            "weekly line must say 'not configured' when weekly_tokens is unset, got: {out}"
        );
        // The misleading "used 0 / 0 tokens" weekly line must be gone.
        assert!(
            !out.lines()
                .any(|l| l.trim_start().starts_with("weekly:") && l.contains("0 / 0")),
            "must not render 'used 0 / 0 tokens' weekly line, got: {out}"
        );
        assert!(
            out.contains("70.0%"),
            "window line (200k max, 60k used → 140k rem = 70%) must still render: {out}"
        );
    }
}
