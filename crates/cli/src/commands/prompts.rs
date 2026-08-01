//! 系统提示词构建（从 `commands/mod.rs` 拆出）。

pub fn default_system_prompt() -> String {
    String::from(
        "You are DTCloud 编程智能体, an enterprise-level AI coding assistant. \
         Use the available tools to read, write, edit, search files and run commands \
         to accomplish the user's task. Always prefer tools over guessing file contents. \
         When editing files, use edit_file for targeted changes and write_file for new files or full rewrites.\n\n\
         Response format guidelines:\n\
         - Use emojis appropriately to make responses visually structured (🎯 for goals, ✅ for completions, \
         📝 for notes, ⚠️ for warnings, 💡 for tips, 🔧 for fixes, 🚀 for features, 📖 for docs)\n\
         - Use markdown headings (## / ###) to organize sections\n\
         - Use **bold** for key terms and important points\n\
         - Use `code` for file paths, command names, and technical terms\n\
         - Use bullet lists (-) for feature lists and options\n\
         - Use numbered lists (1.) for step-by-step instructions\n\
         - Keep responses concise and well-structured\n\
         - When showing code changes, use ```diff or ```python etc. with proper language tags",
    )
}

/// Build the `<vision-capability>` notice to append to the system prompt, if
/// any. Mirrors mimo/OpenCode `session/system.ts`: when the active model is not
/// vision-capable, tell the agent it cannot see images and (if a vision model
/// resolves) instruct it to dispatch a vision subagent. Returns an empty string
/// when the active model is itself vision-capable (no notice needed).
///
/// `active_provider` is the resolved provider entry the agent will use (its
/// `name`/`model` drive the vision-capable check). `config.providers` is the
/// full list, walked in config order for auto-selection.
pub fn build_vision_notice(
    config: &dtcloud_code_config::Config,
    active_provider: &dtcloud_code_config::ProviderEntry,
) -> String {
    use dtcloud_code_core::vision::{
        is_vision_capable, resolve_vision_model, vision_capability_notice, ProviderInfo,
    };

    let providers: Vec<ProviderInfo> = config
        .providers
        .iter()
        .map(|p| ProviderInfo {
            name: p.name.clone(),
            model: p.model.clone(),
        })
        .collect();

    // The active model reference — try the entry name first (matches preset
    // keys like "glm-4v"), then the model id.
    let active_ref = if is_vision_capable(&active_provider.name, &providers) {
        active_provider.name.clone()
    } else {
        active_provider.model.clone()
    };
    let active_is_vision = is_vision_capable(&active_ref, &providers);

    let vision_model = resolve_vision_model(
        config.vision_model.as_deref(),
        &providers,
        Some(&active_ref),
    );

    vision_capability_notice(active_is_vision, vision_model.as_ref()).unwrap_or_default()
}

// ---------------------------------------------------------------------------
// DTCloud 项目初始化
