//! Vision-model auto-selection (mimo/OpenCode `vision_model` parity).
//!
//! When the active model is NOT vision-capable, the agent must know it cannot
//! see images and (if a vision model is available) dispatch a vision subagent
//! for any image task. This module resolves which model to use for vision and
//! produces the `<vision-capability>` system-prompt notice injected by the CLI.
//!
//! Resolution order (mirrors mimo `provider.ts::getVisionModel`):
//! 1. Explicit `vision_model` from config (`provider/model` or provider name).
//! 2. The first configured provider whose preset is vision-capable, preferring
//!    in-house / 国产 VL (deepseek-vl2 / glm-4v / qwen-vl-plus) then Claude.
//! 3. `None` if no vision-capable model is configured.
//!
//! `core` does not depend on the `config` crate, so callers pass a slice of
//! [`ProviderInfo`] (built from `config::Config.providers`) plus the optional
//! explicit `vision_model` string.

use crate::provider_presets::{get_preset, list_vision_presets};

/// Minimal provider info for vision resolution — built from
/// `config::ProviderEntry` by the caller. We avoid a hard dependency on the
/// `config` crate here.
#[derive(Debug, Clone)]
pub struct ProviderInfo {
    /// Provider entry name (e.g. "glm-4v", "claude", "my-vision").
    pub name: String,
    /// Model id (e.g. "glm-4v", "claude-sonnet-4-20250514").
    pub model: String,
}

/// The resolved vision model: a `provider/model` reference string suitable for
/// passing to `subagent --model` or a `Request.model` override, plus whether
/// it came from an explicit config pin or auto-selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionModel {
    /// `provider/model` reference (or just `provider` if model is implicit).
    pub reference: String,
    /// True if the user pinned `vision_model` in config; false if auto-selected.
    pub explicit: bool,
}

/// Resolve the vision model to use for image tasks.
///
/// `explicit` is the raw `config.vision_model` string (may be `None`).
/// `providers` is the list of configured providers (from `Config.providers`),
/// in config-file order. `active_model` is the currently-selected model
/// reference (used only to short-circuit: if the active model is itself
/// vision-capable, returns `None` — no separate vision model needed).
#[must_use]
pub fn resolve_vision_model(
    explicit: Option<&str>,
    providers: &[ProviderInfo],
    active_model: Option<&str>,
) -> Option<VisionModel> {
    // If the active model is already vision-capable, no separate vision model
    // is needed — the agent can read images inline.
    if let Some(active) = active_model {
        if is_vision_capable(active, providers) {
            return None;
        }
    }

    // 1. Explicit pin wins. We do NOT validate it against the provider list
    //    here (mimo catches ModelNotFoundError at call time) — just pass it
    //    through so a misconfigured `vision_model` surfaces as a real provider
    //    error when dispatched, rather than silently auto-selecting a fallback.
    if let Some(pin) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(VisionModel {
            reference: pin.to_string(),
            explicit: true,
        });
    }

    // 2. Auto-select: first configured provider whose preset is vision-capable.
    //    Walk providers in config order; check both the entry name and the
    //    model id against presets (a user may name their entry "my-glm" but
    //    set model: "glm-4v").
    for p in providers {
        if is_vision_capable(&p.model, providers) || is_vision_capable(&p.name, providers) {
            return Some(VisionModel {
                reference: format!("{}/{}", p.name, p.model),
                explicit: false,
            });
        }
    }

    // 3. Nothing configured — caller will inject a "no vision model" notice.
    None
}

/// Whether a given model/provider reference is vision-capable.
///
/// Checks the preset table by name first (cheap, authoritative), then falls
/// back to a name heuristic for custom entries whose model id contains a VL
/// marker (`-vl`, `-vl2`, `4v`, `vision`, `-vl-plus`). The heuristic lets users
/// point at e.g. a self-hosted `my-org/qwen-vl-plus` without us knowing the
/// preset.
#[must_use]
pub fn is_vision_capable(reference: &str, _providers: &[ProviderInfo]) -> bool {
    // The reference may be "provider/model" or just a model id / preset name.
    // Try the capabilities table (preferred) on the last path segment first;
    // fall back to the legacy preset.vision flag if no capability card exists.
    let last = reference.rsplit('/').next().unwrap_or(reference);
    // ── 优先查结构化能力卡（capabilities.rs），消除 vision 特例 ──
    if let Some(caps) = crate::capabilities::preset_capabilities(last) {
        return caps.hard.vision;
    }
    if let Some(caps) = crate::capabilities::preset_capabilities(reference) {
        return caps.hard.vision;
    }
    // ── 能力卡未覆盖的自定义模型：回退到旧 preset.vision（向前兼容）──
    if let Some(preset) = get_preset(last) {
        return preset.vision;
    }
    if let Some(preset) = get_preset(reference) {
        return preset.vision;
    }
    // Heuristic: common VL model-name markers.
    let lower = last.to_ascii_lowercase();
    lower.contains("-vl")
        || lower.contains("-vl2")
        || lower.contains("4v")
        || lower.contains("vision")
        || lower.contains("vl-plus")
        || lower.contains("vl2")
}

/// Build the `<vision-capability>` system-prompt notice (mimo `system.ts`
/// parity). Returns `None` when no notice is needed:
/// - `active_is_vision` true → the agent can see images, no notice.
/// - no vision model resolves AND active is not vision → returns a "no vision
///   support" notice (tells the agent to ask the user / use OCR), still `Some`.
///
/// When a vision model resolves, the notice tells the agent it cannot see
/// images and must dispatch a vision subagent via the `subagent` tool with
/// `--model <reference>`, passing the image path.
#[must_use]
pub fn vision_capability_notice(
    active_is_vision: bool,
    vision_model: Option<&VisionModel>,
) -> Option<String> {
    if active_is_vision {
        return None;
    }
    let vision_ref = vision_model.map(|v| v.reference.as_str());
    let body = match vision_ref {
        Some(r) => format!(
            "You CANNOT see or interpret image content — this model has no vision support.\n\
             Never attempt to analyze an image's visual content yourself. If a task needs image understanding, dispatch a vision-capable subagent via the `subagent` tool with `--model {r}`, passing the image file path so the subagent can read_image it.\n\
             Alternatively, use the read_image tool with metadata_only=true to get dimensions/format, or an OCR tool to extract text — but never claim to 'see' the image."
        ),
        None => String::from(
            "You CANNOT see or interpret image content — this model has no vision support, and no vision-capable model is configured.\n\
             Never attempt to analyze an image's visual content yourself. If a task needs image understanding, ask the user to configure a vision model (e.g. glm-4v, qwen-vl-plus, deepseek-vl2), or use an OCR tool to extract text.",
        ),
    };
    Some(format!("<vision-capability>\n{body}\n</vision-capability>"))
}

/// Convenience: list vision-capable preset names (for diagnostics / a future
/// `actor models --vision` discovery command). Thin wrapper around
/// `list_vision_presets` so callers don't need to import `provider_presets`.
#[must_use]
pub fn available_vision_presets() -> Vec<(&'static str, &'static str)> {
    list_vision_presets()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, model: &str) -> ProviderInfo {
        ProviderInfo {
            name: name.to_string(),
            model: model.to_string(),
        }
    }

    #[test]
    fn active_model_vision_returns_none() {
        // glm-4v is a known vision preset; active model is vision-capable
        // → no separate vision model needed.
        let providers = [p("glm-4v", "glm-4v")];
        let r = resolve_vision_model(None, &providers, Some("glm-4v"));
        assert!(r.is_none());
    }

    #[test]
    fn explicit_pin_wins() {
        let providers = [p("glm-4v", "glm-4v")];
        let r = resolve_vision_model(
            Some("claude/claude-sonnet-4"),
            &providers,
            Some("deepseek-chat"),
        )
        .expect("explicit pin resolves");
        assert!(r.explicit);
        assert_eq!(r.reference, "claude/claude-sonnet-4");
    }

    #[test]
    fn auto_selects_first_vision_provider() {
        // First two are text-only, third is vision-capable by model id.
        let providers = [
            p("ds", "deepseek-chat"),
            p("glm", "glm-4"),
            p("glm-v", "glm-4v"),
        ];
        let r = resolve_vision_model(None, &providers, Some("deepseek-chat"))
            .expect("auto-select finds glm-4v");
        assert!(!r.explicit);
        assert_eq!(r.reference, "glm-v/glm-4v");
    }

    #[test]
    fn auto_select_by_entry_name_not_model() {
        // Entry named "glm-4v" but model field is custom — should still match
        // via the entry name against the preset table.
        let providers = [p("ds", "deepseek-chat"), p("glm-4v", "some-custom-model")];
        let r = resolve_vision_model(None, &providers, Some("deepseek-chat"))
            .expect("entry name matches preset");
        assert_eq!(r.reference, "glm-4v/some-custom-model");
    }

    #[test]
    fn heuristic_detects_custom_vl_model() {
        // Not in preset table, but name contains "-vl-plus".
        let providers = [p("myorg", "myorg/qwen-vl-plus")];
        let r = resolve_vision_model(None, &providers, Some("deepseek-chat"))
            .expect("heuristic matches -vl-plus");
        assert_eq!(r.reference, "myorg/myorg/qwen-vl-plus");
    }

    #[test]
    fn no_vision_model_when_none_configured() {
        let providers = [p("ds", "deepseek-chat")];
        let r = resolve_vision_model(None, &providers, Some("deepseek-chat"));
        assert!(r.is_none(), "no vision-capable provider configured");
    }

    #[test]
    fn no_active_model_still_resolves() {
        // active_model None (e.g. before first request) — still try to resolve.
        let providers = [p("glm-4v", "glm-4v")];
        let r = resolve_vision_model(None, &providers, None).expect("resolves without active");
        assert!(!r.explicit);
    }

    #[test]
    fn is_vision_capable_preset_lookup() {
        let providers = [];
        assert!(is_vision_capable("glm-4v", &providers));
        assert!(is_vision_capable("qwen-vl-plus", &providers));
        assert!(is_vision_capable("deepseek-vl2", &providers));
        assert!(is_vision_capable("claude", &providers));
        assert!(!is_vision_capable("deepseek-chat", &providers));
        assert!(!is_vision_capable("ollama", &providers));
    }

    #[test]
    fn is_vision_capable_provider_slash_model() {
        let providers = [];
        // "my-provider/glm-4v" → last segment "glm-4v" is a vision preset.
        assert!(is_vision_capable("my-provider/glm-4v", &providers));
        assert!(!is_vision_capable("my-provider/glm-4", &providers));
    }

    #[test]
    fn is_vision_capable_heuristic() {
        let providers = [];
        assert!(is_vision_capable("my-org/custom-vl", &providers));
        assert!(is_vision_capable("foo-4v-bar", &providers));
        assert!(is_vision_capable("something-vision", &providers));
        assert!(!is_vision_capable("plain-chat", &providers));
    }

    #[test]
    fn notice_none_when_active_is_vision() {
        assert_eq!(vision_capability_notice(true, None), None);
        let vm = VisionModel {
            reference: "glm-4v".into(),
            explicit: false,
        };
        assert_eq!(vision_capability_notice(true, Some(&vm)), None);
    }

    #[test]
    fn notice_with_vision_model_dispatches_subagent() {
        let vm = VisionModel {
            reference: "glm-4v/glm-4v".into(),
            explicit: false,
        };
        let notice = vision_capability_notice(false, Some(&vm)).expect("notice present");
        assert!(notice.contains("<vision-capability>"));
        assert!(notice.contains("no vision support"));
        assert!(notice.contains("subagent"));
        assert!(notice.contains("--model glm-4v/glm-4v"));
    }

    #[test]
    fn notice_without_vision_model_asks_user() {
        let notice = vision_capability_notice(false, None).expect("notice present");
        assert!(notice.contains("no vision-capable model is configured"));
        assert!(notice.contains("ask the user"));
        // Should NOT mention a dispatch reference when there's no model.
        assert!(!notice.contains("--model"));
    }

    #[test]
    fn available_vision_presets_lists_known_vl() {
        let v = available_vision_presets();
        let names: Vec<&str> = v.iter().map(|(n, _)| *n).collect();
        assert!(names.contains(&"glm-4v"));
        assert!(names.contains(&"qwen-vl-plus"));
        assert!(names.contains(&"deepseek-vl2"));
        assert!(names.contains(&"claude"));
    }

    #[test]
    fn empty_explicit_string_treated_as_unset() {
        // Trimmed empty string should fall through to auto-select, not return
        // an explicit VisionModel with empty reference.
        let providers = [p("glm-4v", "glm-4v")];
        let r = resolve_vision_model(Some("   "), &providers, Some("deepseek-chat"))
            .expect("falls through to auto-select");
        assert!(!r.explicit);
        assert_eq!(r.reference, "glm-4v/glm-4v");
    }
}
