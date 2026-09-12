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
    /// Whether this model accepts inline image input (vision-capable, VL).
    /// Used by vision-model auto-selection: if the user does not pin a
    /// `vision_model` in config, the resolver picks the first vision-capable
    /// preset that is configured / has an API key.
    pub vision: bool,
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
            vision: false,
        }),
        "deepseek-reasoner" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.deepseek.com".to_string(),
            model: "deepseek-reasoner".to_string(),
            api_key: String::new(),
            api_key_env: "DEEPSEEK_API_KEY".to_string(),
            vision: false,
        }),
        // DeepSeek VL2 — native multimodal (DeepSeek official, 2024).
        // Same base_url as deepseek-chat; OpenAI-compatible /chat/completions
        // accepts `image_url` content parts.
        "deepseek-vl2" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.deepseek.com".to_string(),
            model: "deepseek-vl2".to_string(),
            api_key: String::new(),
            api_key_env: "DEEPSEEK_API_KEY".to_string(),
            vision: true,
        }),
        "glm-4" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            model: "glm-4".to_string(),
            api_key: String::new(),
            api_key_env: "GLM_API_KEY".to_string(),
            vision: false,
        }),
        "glm-4-flash" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            model: "glm-4-flash".to_string(),
            api_key: String::new(),
            api_key_env: "GLM_API_KEY".to_string(),
            vision: false,
        }),
        // 智谱 GLM-4V — 国产 VL 一等公民(对标 mimo vision_model 体系)。
        // GLM-4V 接 OpenAI 兼容 /chat/completions,image_url content part。
        "glm-4v" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://open.bigmodel.cn/api/paas/v4".to_string(),
            model: "glm-4v".to_string(),
            api_key: String::new(),
            api_key_env: "GLM_API_KEY".to_string(),
            vision: true,
        }),
        "qwen-turbo" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            model: "qwen-turbo".to_string(),
            api_key: String::new(),
            api_key_env: "DASHSCOPE_API_KEY".to_string(),
            vision: false,
        }),
        "qwen-plus" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            model: "qwen-plus".to_string(),
            api_key: String::new(),
            api_key_env: "DASHSCOPE_API_KEY".to_string(),
            vision: false,
        }),
        // 通义千问 VL Plus — 阿里 DashScope 多模态,OpenAI 兼容端点。
        "qwen-vl-plus" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            model: "qwen-vl-plus".to_string(),
            api_key: String::new(),
            api_key_env: "DASHSCOPE_API_KEY".to_string(),
            vision: true,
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
            // Claude Sonnet/Opus are natively multimodal (image content blocks),
            // so mark vision-capable for auto-selection.
            vision: true,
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
            vision: false,
        }),
        "siliconflow" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            model: "Qwen/Qwen2.5-7B-Instruct".to_string(),
            api_key: String::new(),
            api_key_env: "SILICONFLOW_API_KEY".to_string(),
            vision: false,
        }),
        // ── 国内常用大模型供应商 ──
        // MiniMax(MiniMax Tech): 多模态旗舰 MiniMax-M3 — 原生支持图片/视频/工具调用/
        // Interleaved Thinking(交错思考),OpenAI 兼容 /chat/completions 端点。
        // 国内 Token Plan / 订阅 Key: https://platform.minimax.io/user-center/payment/token-plan
        "MiniMax" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.minimaxi.com/v1".to_string(),
            model: "MiniMax-M3".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: true,
        }),
        // MiniMax Anthropic API 兼容端点。对已经使用 Anthropic SDK / Claude provider
        // 生态的用户，可直接把 base_url 切到 https://api.minimaxi.com/anthropic。
        // 支持模型：MiniMax-M3 / M2.7 / M2.7-highspeed / M2.5 / M2.5-highspeed /
        // M2.1 / M2.1-highspeed / M2。
        "minimax-m3" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M3".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: true,
        }),
        "minimax-m2.7" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.7".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2.7-highspeed" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.7-highspeed".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2.5" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.5".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2.5-highspeed" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.5-highspeed".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2.1" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.1".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2.1-highspeed" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2.1-highspeed".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        "minimax-m2" => Some(ProviderPreset {
            kind: "claude".to_string(),
            base_url: "https://api.minimaxi.com/anthropic".to_string(),
            model: "MiniMax-M2".to_string(),
            api_key: String::new(),
            api_key_env: "MINIMAX_API_KEY".to_string(),
            vision: false,
        }),
        // 小米 MiMo: 旗舰 mimo-v2.5-pro,OpenAI 兼容端点。
        // 注: MiMo 文档未明确列出 VL 多模态能力,默认按 text-only 标记;
        // 如需启用 vision,可在 wizard 选 "Custom OpenAI-compatible" 覆盖 model/base_url,
        // 或通过 ~/.dtcloud-code/preset_overrides.json 修正能力卡。
        // 国内 Token Plan 用户 base_url 应改为 https://token-plan-cn.xiaomimimo.com/v1。
        "MiMo" => Some(ProviderPreset {
            kind: "openai".to_string(),
            base_url: "https://api.xiaomimimo.com/v1".to_string(),
            model: "mimo-v2.5-pro".to_string(),
            api_key: String::new(),
            api_key_env: "MIMO_API_KEY".to_string(),
            vision: false,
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
        // Presets don't carry a short alias distinct from the wire model
        // id, so leave it `None` and let the provider fall back to `model`.
        model_alias: None,
        compat: None,
    }
}

/// List all available presets.
#[must_use]
pub fn list_presets() -> Vec<(&'static str, &'static str)> {
    vec![
        ("deepseek-chat", "DeepSeek Chat (deepseek-chat)"),
        ("deepseek-reasoner", "DeepSeek Reasoner (deepseek-reasoner)"),
        ("deepseek-vl2", "DeepSeek VL2 (vision)"),
        ("glm-4", "智谱 GLM-4"),
        ("glm-4-flash", "智谱 GLM-4 Flash"),
        ("glm-4v", "智谱 GLM-4V (vision)"),
        ("qwen-turbo", "通义千问 Turbo"),
        ("qwen-plus", "通义千问 Plus"),
        ("qwen-vl-plus", "通义千问 VL Plus (vision)"),
        ("claude", "Claude Sonnet 4 (vision)"),
        ("ollama", "Ollama (local, llama3)"),
        ("siliconflow", "SiliconFlow (Qwen2.5-7B)"),
        ("MiniMax", "MiniMax MiniMax-M3 OpenAI-compatible (vision)"),
        ("minimax-m3", "MiniMax M3 Anthropic-compatible (vision)"),
        ("minimax-m2.7", "MiniMax M2.7 Anthropic-compatible"),
        (
            "minimax-m2.7-highspeed",
            "MiniMax M2.7 Highspeed Anthropic-compatible",
        ),
        ("minimax-m2.5", "MiniMax M2.5 Anthropic-compatible"),
        (
            "minimax-m2.5-highspeed",
            "MiniMax M2.5 Highspeed Anthropic-compatible",
        ),
        ("minimax-m2.1", "MiniMax M2.1 Anthropic-compatible"),
        (
            "minimax-m2.1-highspeed",
            "MiniMax M2.1 Highspeed Anthropic-compatible",
        ),
        ("minimax-m2", "MiniMax M2 Anthropic-compatible"),
        ("MiMo", "小米 MiMo (mimo-v2.5-pro)"),
    ]
}

/// List all vision-capable presets (for vision-model auto-selection and
/// `actor models --vision`-style discovery). Order mirrors `list_presets`.
#[must_use]
pub fn list_vision_presets() -> Vec<(&'static str, &'static str)> {
    list_presets()
        .into_iter()
        .filter(|(name, _)| get_preset(name).is_some_and(|p| p.vision))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_known_presets() {
        let openai_kind = [
            "deepseek-chat",
            "deepseek-reasoner",
            "deepseek-vl2",
            "glm-4",
            "glm-4-flash",
            "glm-4v",
            "qwen-turbo",
            "qwen-plus",
            "qwen-vl-plus",
            "ollama",
            "siliconflow",
            "MiniMax",
            "MiMo",
        ];
        for name in &openai_kind {
            let preset = get_preset(name);
            assert!(preset.is_some(), "preset '{name}' should exist");
            assert_eq!(preset.unwrap().kind, "openai", "preset '{name}' kind");
        }
        // Claude / Anthropic Messages API provider, including MiniMax's
        // Anthropic-compatible endpoint which reuses the "claude" kind.
        let claude_kind = [
            "claude",
            "minimax-m3",
            "minimax-m2.7",
            "minimax-m2.7-highspeed",
            "minimax-m2.5",
            "minimax-m2.5-highspeed",
            "minimax-m2.1",
            "minimax-m2.1-highspeed",
            "minimax-m2",
        ];
        for name in &claude_kind {
            let preset = get_preset(name);
            assert!(preset.is_some(), "preset '{name}' should exist");
            assert_eq!(preset.unwrap().kind, "claude", "preset '{name}' kind");
        }
    }

    #[test]
    fn test_vision_flag_set_correctly() {
        // Vision-capable presets.
        for name in [
            "deepseek-vl2",
            "glm-4v",
            "qwen-vl-plus",
            "claude",
            "MiniMax",
            "minimax-m3",
        ] {
            let p = get_preset(name).unwrap_or_else(|| panic!("{name} exists"));
            assert!(p.vision, "{name} should be vision-capable");
        }
        // Text-only presets.
        for name in [
            "deepseek-chat",
            "deepseek-reasoner",
            "glm-4",
            "glm-4-flash",
            "qwen-turbo",
            "qwen-plus",
            "ollama",
            "siliconflow",
            "MiMo",
            "minimax-m2.7",
            "minimax-m2.7-highspeed",
            "minimax-m2.5",
            "minimax-m2.5-highspeed",
            "minimax-m2.1",
            "minimax-m2.1-highspeed",
            "minimax-m2",
        ] {
            let p = get_preset(name).unwrap_or_else(|| panic!("{name} exists"));
            assert!(!p.vision, "{name} should NOT be vision-capable");
        }
    }

    #[test]
    fn test_list_vision_presets() {
        let vision = list_vision_presets();
        let names: Vec<&str> = vision.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"deepseek-vl2"));
        assert!(names.contains(&"glm-4v"));
        assert!(names.contains(&"qwen-vl-plus"));
        assert!(names.contains(&"claude"));
        assert!(names.contains(&"MiniMax"));
        assert!(names.contains(&"minimax-m3"));
        // Text-only must be excluded.
        assert!(!names.contains(&"deepseek-chat"));
        assert!(!names.contains(&"ollama"));
        assert!(!names.contains(&"MiMo"));
        assert!(!names.contains(&"minimax-m2.7"));
        assert!(!names.contains(&"minimax-m2"));
        assert_eq!(names.len(), 6);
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
        assert_eq!(list.len(), 22);
    }

    #[test]
    fn test_list_presets_includes_all() {
        let list = list_presets();
        let names: Vec<&str> = list.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"deepseek-chat"));
        assert!(names.contains(&"siliconflow"));
        assert!(names.contains(&"MiniMax"));
        assert!(names.contains(&"minimax-m3"));
        assert!(names.contains(&"minimax-m2"));
        assert!(names.contains(&"MiMo"));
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
