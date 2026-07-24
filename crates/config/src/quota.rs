//! Token quota configuration per model.
//!
//! Loaded from `[quota.<model>]` sections in `dtcloud-code.toml`. Unconfigured =
//! no quota tracking (zero overhead).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowType {
    /// Rolling window: now - window_hours.
    Rolling,
    /// Natural hour: current clock hour (00:00 - now).
    NaturalHour,
    /// Natural week: Monday 00:00 UTC - now.
    NaturalWeek,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelQuota {
    pub window: WindowType,
    /// Only meaningful for `WindowType::Rolling`. Ignored otherwise.
    #[serde(default)]
    pub window_hours: u32,
    pub tokens_per_window: u64,
    /// Optional weekly cap. When absent, weekly aggregation is skipped.
    #[serde(default)]
    pub weekly_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuotaConfig {
    #[serde(default)]
    pub quota_enforcement: bool,
    /// Model name (e.g. "claude-3-5-sonnet", "gpt-4o") -> its quota config.
    /// TOML keys come from `[quota.<model>]` subtables; flatten captures them.
    #[serde(flatten)]
    pub models: HashMap<String, ModelQuota>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rolling_window_quota() {
        let toml = r#"
[claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000
weekly_tokens = 750_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        let m = q.models.get("claude-3-5-sonnet").expect("present");
        assert_eq!(m.window, WindowType::Rolling);
        assert_eq!(m.window_hours, 5);
        assert_eq!(m.tokens_per_window, 200_000);
        assert_eq!(m.weekly_tokens, Some(750_000));
    }

    #[test]
    fn parses_natural_hour_quota() {
        let toml = r#"
[gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        let m = q.models.get("gpt-4o").expect("present");
        assert_eq!(m.window, WindowType::NaturalHour);
        assert_eq!(m.window_hours, 0); // default
        assert_eq!(m.tokens_per_window, 100_000);
        assert_eq!(m.weekly_tokens, None); // optional default
    }

    #[test]
    fn empty_config_is_default() {
        let q: QuotaConfig = toml::from_str("").expect("parse empty");
        assert!(q.models.is_empty());
        assert!(!q.quota_enforcement);
    }

    #[test]
    fn parses_quota_enforcement_opt_in() {
        let q: QuotaConfig = toml::from_str("quota_enforcement = true").expect("parse");
        assert!(q.quota_enforcement);
    }

    #[test]
    fn multiple_models_decoded() {
        let toml = r#"
[claude-3-5-sonnet]
window = "rolling"
window_hours = 5
tokens_per_window = 200_000

[openai-gpt-4o]
window = "natural_hour"
tokens_per_window = 100_000
"#;
        let q: QuotaConfig = toml::from_str(toml).expect("parse");
        assert_eq!(q.models.len(), 2);
        assert!(q.models.contains_key("claude-3-5-sonnet"));
        assert!(q.models.contains_key("openai-gpt-4o"));
    }
}
