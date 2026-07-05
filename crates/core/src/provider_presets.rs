//! Provider presets: built-in configurations for common model providers.

use crate::provider::ProviderConfig;
use std::collections::HashMap;

/// A provider preset template.
pub struct ProviderPreset {
    pub kind: String,
    pub base_url: String,
    pub model: String,
    pub api_key: String,
    pub api_key_env: String,
}

/// Get a provider preset by name.
#[must_use]
pub fn get_preset(name: &str) -> Option<ProviderPreset> {
    match name {
        "deepseek-chat" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.deepseek.com".to_string(),
            model: "deepseek-chat".to_string(),
            api_key: String::new(),
            api_key_env: "DEEPSEEK_API_KEY".to_string(),
        }),
        "deepseek-reasoner" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.deepseek.com".to_string(),
            model: "deepseek-reasoner".to_string(),
            api_key: String::new(),
            api_key_env: "DEEPSEEK_API_KEY".to_string(),
        }),
        "glm-4" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            model: "glm-4".to_string(),
            api_key: String::new(),
            api_key_env: "GLM_API_KEY".to_string(),
        }),
        "glm-4-flash" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            model: "glm-4-flash".to_string(),
            api_key: String::new(),
            api_key_env: "GLM_API_KEY".to_string(),
        }),
        "qwen-turbo" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            model: "qwen-turbo".to_string(),
            api_key: String::new(),
            api_key_env: "DASHSCOPE_API_KEY".to_string(),
        }),
        "qwen-plus" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            model: "qwen-plus".to_string(),
            api_key: String::new(),
            api_key_env: "DASHSCOPE_API_KEY".to_string(),
        }),
        "claude" => Some(ProviderPreset {
            // Anthropic Messages API is NOT OpenAI-compatible: different auth
            // header (x-api-key), top-level `system` field, `input_schema`
            // tools, and typed SSE events. Needs the dedicated "claude" kind.
            kind: "claude".to_string(),
            base_url: "https://api.anthropic.com/v1".to_string(),
            model: "claude-sonnet-4-20250514".to_string(),
            api_key: String::new(),
            api_key_env: "ANTHROPIC_API_KEY".to_string(),
        }),
        "ollama" => Some(ProviderPreset {
            // Ollama exposes an OpenAI-compatible /v1/chat/completions endpoint,
            // so it reuses the "openai" kind. It ignores the API key, but our
            // secrets chain errors on empty keys — pin a dummy value.
            kind: "openai".to_string(),
            base_url: "http://localhost:11434/v1".to_string(),
            model: "llama3".to_string(),
            api_key: "ollama".to_string(),
            api_key_env: "OLLAMA_API_KEY".to_string(),
        }),
        "siliconflow" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            model: "Qwen/Qwen2.5-7B-Instruct".to_string(),
            api_key: String::new(),
            api_key_env: "SILICONFLOW_API_KEY".to_string(),
        }),
        _ => None,
    }
}

/// Convert a preset to a `ProviderConfig`.
#[must_use]
pub fn preset_to_config(name: &str, preset: &ProviderPreset) -> ProviderConfig {
    ProviderConfig {
        name: name.to_string(),
        kind: preset.kind.clone(),
        base_url: preset.base_url.clone(),
        model: preset.model.clone(),
        api_key: preset.api_key.clone(),
        api_key_env: preset.api_key_env.clone(),
        extra: HashMap::new(),
    }
}

/// List all available presets.
#[must_use]
pub fn list_presets() -> Vec<(&'static str, &'static str)> {
    vec![
        ("deepseek-chat", "DeepSeek Chat (deepseek-chat)"),
        ("deepseek-reasoner", "DeepSeek Reasoner (deepseek-reasoner)"),
        ("glm-4", "智谱 GLM-4"),
        ("glm-4-flash", "智谱 GLM-4 Flash"),
        ("qwen-turbo", "通义千问 Turbo"),
        ("qwen-plus", "通义千问 Plus"),
        ("claude", "Claude Sonnet 4"),
        ("ollama", "Ollama (local, llama3)"),
        ("siliconflow", "SiliconFlow (Qwen2.5-7B)"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_known_presets() {
        let openai_kind = [
            "deepseek-chat",
            "deepseek-reasoner",
            "glm-4",
            "glm-4-flash",
            "qwen-turbo",
            "qwen-plus",
            "ollama",
            "siliconflow",
        ];
        for name in &openai_kind {
            let preset = get_preset(name);
            assert!(preset.is_some(), "preset '{name}' should exist");
            assert_eq!(preset.unwrap().kind, "openai", "preset '{name}' kind");
        }
        // Claude uses the dedicated Messages-API provider, not the OpenAI kind.
        let claude = get_preset("claude").expect("claude preset exists");
        assert_eq!(claude.kind, "claude");
    }

    #[test]
    fn test_ollama_preset_has_dummy_key() {
        // Ollama ignores the API key, but our secrets chain errors on empty
        // keys — the preset must pin a non-empty placeholder.
        let ollama = get_preset("ollama").expect("ollama preset exists");
        assert!(
            !ollama.api_key.is_empty(),
            "ollama preset needs a dummy key"
        );
    }

    #[test]
    fn test_claude_preset_targets_messages_api() {
        let claude = get_preset("claude").expect("claude preset exists");
        assert_eq!(claude.kind, "claude");
        assert!(
            claude.base_url.contains("anthropic.com"),
            "claude preset should point at Anthropic"
        );
    }

    #[test]
    fn test_get_unknown_preset() {
        assert!(get_preset("nonexistent-provider-xyz").is_none());
    }

    #[test]
    fn test_list_presets_count() {
        let list = list_presets();
        assert_eq!(list.len(), 9);
    }

    #[test]
    fn test_list_presets_includes_all() {
        let list = list_presets();
        let names: Vec<&str> = list.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"deepseek-chat"));
        assert!(names.contains(&"siliconflow"));
    }

    #[test]
    fn test_preset_to_config() {
        let preset = get_preset("deepseek-chat").unwrap();
        let config = preset_to_config("my-name", &preset);
        assert_eq!(config.name, "my-name");
        assert_eq!(config.kind, "openai");
        assert_eq!(config.model, "deepseek-chat");
    }
}
