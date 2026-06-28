//! CLI subcommand implementations.

pub mod setup;
pub mod run;

pub async fn setup() -> anyhow::Result<()> {
    reasonix_config::loader::setup_wizard()
        .map_err(|e| anyhow::anyhow!("setup failed: {}", e))?;
    Ok(())
}

pub async fn run(
    prompt: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    _yolo: bool,
) -> anyhow::Result<()> {
    // Load config.
    let config = reasonix_config::loader::load(None, model_override)
        .map_err(|e| anyhow::anyhow!("config load failed: {}", e))?;

    if config.providers.is_empty() {
        anyhow::bail!(
            "No providers configured. Run `reasonix setup` first or create a reasonix.toml."
        );
    }

    // Register the "openai" provider factory.
    reasonix_provider_openai::register();

    // Instantiate the default provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = reasonix_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = reasonix_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {}", e))?;
    let provider = std::sync::Arc::from(provider);

    // Build tool registry with all built-ins.
    let mut registry = reasonix_core::tool::Registry::new();
    for tool in reasonix_tool_builtin::all_builtins() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    // Build agent config.
    let agent_config = reasonix_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps).max(1),
        system_prompt: default_system_prompt(),
    };

    // Run the agent.
    let mut agent = reasonix_core::agent::Agent::new(provider, registry, agent_config);
    agent
        .run(prompt)
        .await
        .map_err(|e| anyhow::anyhow!("agent error: {}", e))?;

    Ok(())
}

fn default_system_prompt() -> String {
    String::from(
        "You are Reasonix, a DeepSeek-native AI coding agent. \
         Use the available tools to read, write, edit, search files and run commands \
         to accomplish the user's task. Always prefer tools over guessing file contents. \
         When editing files, use edit_file for targeted changes and write_file for new files or full rewrites.",
    )
}
