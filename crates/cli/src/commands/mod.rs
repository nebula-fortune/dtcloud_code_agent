//! CLI subcommand implementations.

pub mod setup;
pub mod run;
pub mod chat;
pub mod serve;
pub mod wizard;
pub mod plugin;
pub mod login;

pub async fn setup() -> anyhow::Result<()> {
    // Prefer the new 3-step wizard (language + provider preset + confirm),
    // which supersedes the legacy single-question config::loader::setup_wizard.
    crate::commands::wizard::first_run_wizard()
        .map_err(|e| anyhow::anyhow!("setup failed: {}", e))?;
    Ok(())
}

pub async fn run(
    prompt: &str,
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
    use_planner: bool,
) -> anyhow::Result<()> {
    // Load config.
    let config = dtcloud_code_config::loader::load(None, model_override)
        .map_err(|e| anyhow::anyhow!("config load failed: {}", e))?;

    if config.providers.is_empty() {
        anyhow::bail!(
            "No providers configured. Run `dtcloud-code setup` first or create a dtcloud-code."
        );
    }

    // Register the "openai" provider factory.
    dtcloud_code_provider_openai::register();

    // Instantiate the default provider.
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {}", e))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> = std::sync::Arc::from(provider);

    // Build tool registry with all built-ins + codegraph tools.
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins() {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    // Build permission gate.
    let permission_gate = build_permission_gate(&config, yolo);

    // Build agent config with session persistence and project instructions.
    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(&default_system_prompt());
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
    };

    // Create agent.
    let mut agent = dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate(gate);
    }

    // Wire up Ctrl-C.
    let cancel = agent.cancel_token();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
    })?;

    // Run via coordinator if --planner is set.
    if use_planner {
        let planner_session = dtcloud_code_core::session_store::new_session_id();
        let planner_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: config.agent.planner_max_steps,
            system_prompt: default_system_prompt(),
            session_id: planner_session,
        };
        let executor_session = dtcloud_code_core::session_store::new_session_id();
        let executor_config = dtcloud_code_core::agent::AgentConfig {
            max_steps: max_steps.unwrap_or(config.agent.max_steps),
            system_prompt: default_system_prompt(),
            session_id: executor_session,
        };
        let coord_config = dtcloud_code_core::coordinator::CoordinatorConfig {
            planner_config,
            executor_config,
        };
        let mut coord = dtcloud_code_core::coordinator::Coordinator::new(
            provider.clone(), provider, registry.clone(), registry, coord_config,
        );
        return match coord.run(prompt).await {
            Ok(()) => Ok(()),
            Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                eprintln!("\nCancelled.");
                Ok(())
            }
            Err(e) => Err(anyhow::anyhow!("coordinator error: {}", e)),
        };
    }

    // Run the agent.
    match agent.run(prompt).await {
        Ok(()) => Ok(()),
        Err(dtcloud_code_core::error::CoreError::Cancelled) => {
            eprintln!("\nCancelled.");
            Ok(())
        }
        Err(e) => Err(anyhow::anyhow!("agent error: {}", e)),
    }
}

/// Build a permission gate from config.
fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
) -> Option<dtcloud_code_core::agent::PermissionGate> {
    if yolo {
        return None;
    }

    let policy = dtcloud_code_permission::policy_from_config(
        &config.permissions.mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );

    Some(Box::new(move |tool_name, read_only, args| {
        let subject = extract_subject(tool_name, args);
        let decision = policy.decide(tool_name, read_only, &subject);
        match decision {
            dtcloud_code_permission::Decision::Allow => Ok(()),
            dtcloud_code_permission::Decision::Deny => {
                Err(format!("tool '{}' denied by permission policy", tool_name))
            }
            dtcloud_code_permission::Decision::Ask => Ok(()),
        }
    }))
}

fn extract_subject(tool_name: &str, args: &serde_json::Value) -> String {
    let obj = match args.as_object() {
        Some(o) => o,
        None => return String::new(),
    };
    if tool_name.eq_ignore_ascii_case("bash") {
        if let Some(v) = obj.get("command").and_then(|v| v.as_str()) {
            return v.to_string();
        }
    }
    if let Some(v) = obj.get("path").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("file_path").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    if let Some(v) = obj.get("pattern").and_then(|v| v.as_str()) {
        return v.to_string();
    }
    String::new()
}

pub fn default_system_prompt() -> String {
    String::from(
        "You are DtcloudCode, a DeepSeek-native AI coding agent. \
         Use the available tools to read, write, edit, search files and run commands \
         to accomplish the user's task. Always prefer tools over guessing file contents. \
         When editing files, use edit_file for targeted changes and write_file for new files or full rewrites.",
    )
}
