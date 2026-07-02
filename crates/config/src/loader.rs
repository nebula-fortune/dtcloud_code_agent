//! Configuration loader: flag > project file > user file > defaults.

use crate::types::Config;
use std::path::Path;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum LoadError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("TOML parse error: {0}")]
    Parse(#[from] toml::de::Error),
}

pub type Result<T> = std::result::Result<T, LoadError>;

/// Load configuration with the standard resolution order:
/// 1. Built-in defaults
/// 2. User config (~/.dtcloud-code/config.toml)
/// 3. Project config (./dtcloud-code)
/// 4. CLI flag overrides (passed as arguments)
pub fn load(project_config: Option<&Path>, model_override: Option<&str>) -> Result<Config> {
    // Start with defaults.
    let mut config = Config::default();

    // Layer 2: user config.
    if let Some(user_path) = user_config_path() {
        if user_path.exists() {
            let text = std::fs::read_to_string(&user_path)?;
            let user_cfg: Config = toml::from_str(&text)?;
            merge_into(&mut config, user_cfg);
        }
    }

    // Layer 3: project config.
    if let Some(path) = project_config {
        if path.exists() {
            let text = std::fs::read_to_string(path)?;
            let proj_cfg: Config = toml::from_str(&text)?;
            merge_into(&mut config, proj_cfg);
        }
    } else {
        // Default project config: ./dtcloud-code
        let default_path = Path::new("dtcloud-code.toml");
        if default_path.exists() {
            let text = std::fs::read_to_string(default_path)?;
            let proj_cfg: Config = toml::from_str(&text)?;
            merge_into(&mut config, proj_cfg);
        }
    }

    // Layer 4: flag overrides.
    if let Some(model) = model_override {
        config.default_model = model.to_string();
    }

    Ok(config)
}

/// Load configuration, or auto-create a default from environment variables
/// when no config file exists. This enables zero-config operation:
/// `dtcloud-code "explain this"` works immediately if `DEEPSEEK_API_KEY` is set.
pub fn load_or_auto(model_override: Option<&str>) -> Config {
    // Apply persisted credentials (from ~/.dtcloud-code/credentials) to the
    // current process BEFORE the env-var scan below, so a key saved by the
    // interactive prompt or `setup` is picked up. Real env vars always win.
    crate::credentials::apply_to_env();

    // Try the standard load chain first.
    if let Ok(cfg) = load(None, model_override) {
        if !cfg.providers.is_empty() {
            return cfg;
        }
    }

    // No config found — try auto-config from environment.
    let mut config = Config::default();

    // Try common API key env vars.
    let env_vars = [
        (
            "DEEPSEEK_API_KEY",
            "deepseek-chat",
            "https://api.deepseek.com",
        ),
        ("OPENAI_API_KEY", "gpt-4o", "https://api.openai.com/v1"),
        (
            "ANTHROPIC_API_KEY",
            "claude-sonnet-4-20250514",
            "https://api.anthropic.com/v1",
        ),
    ];

    for (key_var, default_model, base_url) in &env_vars {
        if let Ok(api_key) = std::env::var(key_var) {
            if !api_key.is_empty() && api_key != "***" {
                config.default_model = if let Some(m) = model_override {
                    m.to_string()
                } else {
                    default_model.to_string()
                };
                // All presets use the "openai"-compatible factory.
                config.providers.push(crate::types::ProviderEntry {
                    name: config.default_model.clone(),
                    kind: "openai".to_string(),
                    base_url: base_url.to_string(),
                    model: default_model.to_string(),
                    api_key: api_key.clone(),
                    api_key_env: String::new(),
                    models: vec![],
                    extra: std::collections::HashMap::new(),
                });
                return config;
            }
        }
    }

    config
}

/// Get the user config path.
fn user_config_path() -> Option<std::path::PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(Path::new(&home).join(".dtcloud-code").join("config.toml"))
}

/// Merge `overlay` into `base` (overlay wins for non-empty fields).
fn merge_into(base: &mut Config, overlay: Config) {
    if !overlay.default_model.is_empty() {
        base.default_model = overlay.default_model;
    }
    if overlay.language.is_some() {
        base.language = overlay.language;
    }
    if !overlay.providers.is_empty() {
        // Smart merge: overlay entries by name, preserving missing fields from base.
        let mut merged = base.providers.clone();
        for ov in &overlay.providers {
            if let Some(base_p) = merged.iter_mut().find(|p| p.name == ov.name) {
                // Merge fields: overlay wins, but preserve base's api_key if overlay's is empty.
                if !ov.base_url.is_empty() {
                    base_p.base_url = ov.base_url.clone();
                }
                if !ov.model.is_empty() {
                    base_p.model = ov.model.clone();
                }
                if !ov.api_key_env.is_empty() {
                    base_p.api_key_env = ov.api_key_env.clone();
                }
                // api_key: only override if overlay has a non-empty one
                if !ov.api_key.is_empty() {
                    base_p.api_key = ov.api_key.clone();
                }
                if !ov.kind.is_empty() {
                    base_p.kind = ov.kind.clone();
                }
                if !ov.extra.is_empty() {
                    base_p.extra = ov.extra.clone();
                }
            } else {
                merged.push(ov.clone());
            }
        }
        base.providers = merged;
    }
    if !overlay.tools.enabled.is_empty() {
        base.tools.enabled = overlay.tools.enabled;
    }
    if overlay.tools.bash_timeout_seconds != 120 {
        base.tools.bash_timeout_seconds = overlay.tools.bash_timeout_seconds;
    }
    if !overlay.permissions.mode.is_empty() {
        base.permissions = overlay.permissions;
    }
    if overlay.agent.max_steps != 0 {
        base.agent.max_steps = overlay.agent.max_steps;
    }
    if overlay.agent.planner_model.is_some() {
        base.agent.planner_model = overlay.agent.planner_model;
    }
    if !overlay.sandbox.workspace_root.is_empty() {
        base.sandbox = overlay.sandbox;
    }
    if !overlay.plugins.is_empty() {
        base.plugins = overlay.plugins;
    }
}

/// Run the setup wizard: create a minimal dtcloud-code.
pub fn setup_wizard() -> Result<()> {
    let path = Path::new("dtcloud-code.toml");
    if path.exists() {
        println!("dtcloud-code already exists. Skipping setup.");
        return Ok(());
    }

    println!("DTCloud Code Agent Setup Wizard");
    println!("=====================");
    println!();

    // Ask for API key env var name.
    println!("DeepSeek API key environment variable name [DEEPSEEK_API_KEY]:");
    let mut api_key_env = String::new();
    std::io::stdin().read_line(&mut api_key_env).ok();
    let api_key_env = api_key_env.trim();
    let api_key_env = if api_key_env.is_empty() {
        "DEEPSEEK_API_KEY"
    } else {
        api_key_env
    };

    let content = format!(
        r#"default_model = "deepseek-flash"

[[providers]]
name        = "deepseek-flash"
kind        = "openai"
base_url    = "https://api.deepseek.com"
model       = "deepseek-chat"
api_key_env = "{api_key_env}"

[tools]
enabled = []
bash_timeout_seconds = 120

[permissions]
mode  = "ask"
deny  = ["Bash(rm -rf*)", "Bash(git push*)"]
allow = []
"#
    );

    std::fs::write(path, &content)?;
    println!("\nCreated dtcloud-code");
    println!("Make sure your API key is set: export {api_key_env}=sk-...");
    Ok(())
}

#[cfg(test)]
mod tests {

    /// Shared mutex serializing the three `load_or_auto_*` tests, which
    /// mutate process-wide env vars (`DEEPSEEK_API_KEY` etc.) and `HOME`.
    /// The mutex MUST be shared — one per test would defeat its purpose.
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    use super::*;

    #[test]
    fn test_merge_into_empty_overlay() {
        let mut base = Config::default();
        let overlay = Config::default();
        merge_into(&mut base, overlay);
        assert_eq!(base.default_model, "");
    }

    #[test]
    fn test_merge_into_overrides_model() {
        let mut base = Config::default();
        let overlay = Config {
            default_model: "test-model".into(),
            ..Default::default()
        };
        merge_into(&mut base, overlay);
        assert_eq!(base.default_model, "test-model");
    }

    #[test]
    fn test_merge_into_overrides_providers() {
        let mut base = Config::default();
        let mut overlay = Config::default();
        overlay.providers.push(crate::types::ProviderEntry {
            name: "p".into(),
            kind: "openai".into(),
            base_url: "u".into(),
            model: "m".into(),
            api_key: String::new(),
            api_key_env: "k".into(),
            models: vec![],
            extra: Default::default(),
        });
        merge_into(&mut base, overlay);
        assert_eq!(base.providers.len(), 1);
    }

    #[test]
    fn test_merge_into_empty_providers_does_not_override() {
        let mut base = Config {
            default_model: "base-model".into(),
            ..Default::default()
        };
        let overlay = Config::default();
        merge_into(&mut base, overlay);
        assert_eq!(base.default_model, "base-model");
    }

    fn unique_tmp_dir(label: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "dtcloud-cfg-{}-{}-{}",
            std::process::id(),
            label,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn load_returns_defaults_when_no_files_exist() {
        let path = unique_tmp_dir("empty").join("dtcloud-code.toml");
        // Pass an explicit path that doesn't exist — load should ignore missing
        // files and return defaults.
        let cfg = load(Some(&path), None).unwrap();
        assert_eq!(cfg.default_model, ""); // Config::default() has empty default_model
        assert!(cfg.providers.is_empty());
    }

    #[test]
    fn load_reads_project_config() {
        let dir = unique_tmp_dir("project");
        let path = dir.join("dtcloud-code.toml");
        std::fs::write(
            &path,
            r#"
default_model = "test-model"

[[providers]]
name = "p1"
kind = "openai"
base_url = "https://api.test"
model = "m1"
api_key_env = "TEST_KEY"
"#,
        )
        .unwrap();
        let cfg = load(Some(&path), None).unwrap();
        assert_eq!(cfg.default_model, "test-model");
        assert_eq!(cfg.providers.len(), 1);
        assert_eq!(cfg.providers[0].name, "p1");
        assert_eq!(cfg.providers[0].base_url, "https://api.test");
    }

    #[test]
    fn load_model_override_wins_over_project_config() {
        let dir = unique_tmp_dir("override");
        let path = dir.join("dtcloud-code.toml");
        std::fs::write(
            &path,
            r#"
default_model = "from-file"

[[providers]]
name = "p1"
kind = "openai"
base_url = "https://api.test"
model = "m1"
"#,
        )
        .unwrap();
        let cfg = load(Some(&path), Some("flag-model")).unwrap();
        assert_eq!(cfg.default_model, "flag-model");
    }

    #[test]
    fn load_returns_err_on_invalid_toml() {
        let dir = unique_tmp_dir("invalid");
        let path = dir.join("dtcloud-code.toml");
        std::fs::write(&path, "this is not valid toml === !!!\n").unwrap();
        let result = load(Some(&path), None);
        assert!(result.is_err());
    }

    #[test]
    fn load_or_auto_picks_up_deepseek_env_var() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());

        // Point HOME at an empty dir FIRST — `apply_to_env` runs at the start
        // of load_or_auto, so any existing ~/.dtcloud-code/credentials must
        // not be picked up.
        let dir = unique_tmp_dir("auto-home");
        let prev_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &dir);

        // Snapshot & clear competing env vars so the test is deterministic.
        let saved_deepseek = std::env::var("DEEPSEEK_API_KEY").ok();
        let saved_openai = std::env::var("OPENAI_API_KEY").ok();
        let saved_anthropic = std::env::var("ANTHROPIC_API_KEY").ok();
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("ANTHROPIC_API_KEY");
        std::env::set_var("DEEPSEEK_API_KEY", "sk-test-1234567890abcdef");

        let result = load_or_auto(None);

        // Restore env.
        match saved_deepseek {
            Some(v) => std::env::set_var("DEEPSEEK_API_KEY", v),
            None => std::env::remove_var("DEEPSEEK_API_KEY"),
        }
        if let Some(v) = saved_openai {
            std::env::set_var("OPENAI_API_KEY", v);
        }
        if let Some(v) = saved_anthropic {
            std::env::set_var("ANTHROPIC_API_KEY", v);
        }
        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            !result.providers.is_empty(),
            "expected auto-config from DEEPSEEK_API_KEY"
        );
        let p = &result.providers[0];
        assert_eq!(p.kind, "openai");
        assert_eq!(p.base_url, "https://api.deepseek.com");
        assert_eq!(p.model, "deepseek-chat");
        assert!(p.api_key.contains("sk-test"));
        assert_eq!(result.default_model, p.name);
    }

    #[test]
    fn load_or_auto_returns_empty_when_no_env_vars() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());

        // Save ALL three env vars that `load_or_auto` inspects. They are
        // process-global and `apply_to_env` populates them from the real
        // ~/.dtcloud-code/credentials file (if present), so failing to save
        // and restore any of them causes the next test to inherit leaked
        // values.
        let saved_deepseek = std::env::var("DEEPSEEK_API_KEY").ok();
        let saved_openai = std::env::var("OPENAI_API_KEY").ok();
        let saved_anthropic = std::env::var("ANTHROPIC_API_KEY").ok();
        std::env::remove_var("DEEPSEEK_API_KEY");
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("ANTHROPIC_API_KEY");

        let dir = unique_tmp_dir("auto-empty");
        let prev_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &dir);

        let result = load_or_auto(None);

        // Restore.
        if let Some(v) = saved_deepseek {
            std::env::set_var("DEEPSEEK_API_KEY", v);
        }
        if let Some(v) = saved_openai {
            std::env::set_var("OPENAI_API_KEY", v);
        }
        if let Some(v) = saved_anthropic {
            std::env::set_var("ANTHROPIC_API_KEY", v);
        }
        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            result.providers.is_empty(),
            "expected no providers when no env vars set"
        );
    }

    #[test]
    fn load_or_auto_skips_placeholder_env_value() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|p| p.into_inner());

        // Save all three env vars (see `load_or_auto_returns_empty_when_no_env_vars`
        // for the rationale). The placeholder test sets only DEEPSEEK_API_KEY
        // but `load_or_auto` checks all three, so a leaked value from
        // `apply_to_env` (which reads ~/.dtcloud-code/credentials) would
        // cause this test to spuriously pass auto-config.
        let saved_deepseek = std::env::var("DEEPSEEK_API_KEY").ok();
        let saved_openai = std::env::var("OPENAI_API_KEY").ok();
        let saved_anthropic = std::env::var("ANTHROPIC_API_KEY").ok();
        // Clear all three so `***` is the only thing in the env.
        std::env::remove_var("DEEPSEEK_API_KEY");
        std::env::remove_var("OPENAI_API_KEY");
        std::env::remove_var("ANTHROPIC_API_KEY");

        let dir = unique_tmp_dir("auto-placeholder");
        let prev_home = std::env::var("HOME").ok();
        std::env::set_var("HOME", &dir);

        // The placeholder value "***" must NOT trigger auto-config.
        std::env::set_var("DEEPSEEK_API_KEY", "***");

        let result = load_or_auto(None);

        match saved_deepseek {
            Some(v) => std::env::set_var("DEEPSEEK_API_KEY", v),
            None => std::env::remove_var("DEEPSEEK_API_KEY"),
        }
        match saved_openai {
            Some(v) => std::env::set_var("OPENAI_API_KEY", v),
            None => std::env::remove_var("OPENAI_API_KEY"),
        }
        match saved_anthropic {
            Some(v) => std::env::set_var("ANTHROPIC_API_KEY", v),
            None => std::env::remove_var("ANTHROPIC_API_KEY"),
        }
        match prev_home {
            Some(v) => std::env::set_var("HOME", v),
            None => std::env::remove_var("HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            result.providers.is_empty(),
            "placeholder value '***' must not auto-configure"
        );
    }
}
