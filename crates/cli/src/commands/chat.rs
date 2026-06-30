//! Chat command: interactive multi-turn conversation.

use std::io::{self, BufRead, Write};

/// Run an interactive chat loop.
pub async fn chat(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    yolo: bool,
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
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(&super::default_system_prompt());
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
    };

    // Create agent (shared via Arc<Mutex> so BgManager can spawn tasks on it).
    let mut agent = dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    if let Some(gate) = permission_gate {
        agent = agent.with_permission_gate(gate);
    }
    agent = agent.with_sandbox(super::build_sandbox(&config));
    // Wire subagent capability.
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());
    // Wire undo manager.
    {
        let sid = agent.session_id().to_string();
        if !sid.is_empty() {
            agent = agent.with_undo_manager(
                std::sync::Arc::new(dtcloud_code_core::undo::UndoManager::new(&sid))
            );
        }
    }
    let agent: std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>> =
        std::sync::Arc::new(tokio::sync::Mutex::new(agent));

    // Wire up Ctrl-C (use a dedicated token; agent is behind the mutex now).
    let cancel = tokio_util::sync::CancellationToken::new();
    let cancel_clone = cancel.clone();
    ctrlc::set_handler(move || {
        cancel_clone.cancel();
    })?;

    // Background session manager + completion notifications.
    let mut bg_manager = dtcloud_code_core::bg_session::BgManager::new();
    let (bg_tx, mut bg_rx) = tokio::sync::mpsc::unbounded_channel::<(usize, dtcloud_code_core::bg_session::BgStatus)>();

    // Print welcome.
    eprintln!("\x1b[1mDtcloudCode\x1b[0m — DeepSeek-native AI coding agent");
    eprintln!("Type your prompt and press Enter. Ctrl-C to cancel, Ctrl-D to quit.\n");

    let stdin = io::stdin();
    let mut stdin_lock = stdin.lock();

    loop {
        // Flush any completed background sessions before reading next input.
        while let Ok((id, status)) = bg_rx.try_recv() {
            bg_manager.update_status(id, status.clone());
            match status {
                dtcloud_code_core::bg_session::BgStatus::Done => {
                    eprintln!("\n\x1b[1;36m[bg #{} done]\x1b[0m", id);
                }
                dtcloud_code_core::bg_session::BgStatus::Error(e) => {
                    eprintln!("\n\x1b[1;31m[bg #{} error: {}]\x1b[0m", id, e);
                }
                _ => {}
            }
        }

        // Check if cancelled.
        if cancel.is_cancelled() {
            eprintln!("\nCancelled.");
            break;
        }

        // Print prompt.
        eprint!("\x1b[1;32m❯\x1b[0m ");
        io::stderr().flush()?;

        // Read input.
        let mut input = String::new();
        match stdin_lock.read_line(&mut input) {
            Ok(0) => {
                // EOF (Ctrl-D).
                eprintln!();
                break;
            }
            Ok(_) => {}
            Err(e) => {
                anyhow::bail!("read error: {}", e);
            }
        }

        let input = input.trim();
        if input.is_empty() {
            continue;
        }

        // Handle `\e` — external editor for long messages.
        let input = if input == "\\e" || input.starts_with("\\e ") {
            let initial = input.strip_prefix("\\e").unwrap_or("").trim();
            match edit_with_external_editor(initial) {
                Ok(text) => text,
                Err(e) => {
                    eprintln!("\x1b[31mEditor error: {}\x1b[0m", e);
                    continue;
                }
            }
        } else {
            input.to_string()
        };

        // Handle slash commands.
        if input.starts_with('/') {
            match handle_slash_command(&input, &mut bg_manager, &agent, &bg_tx).await {
                SlashCommandResult::Continue => continue,
                SlashCommandResult::Quit => break,
            }
        }

        // Run agent.
        let mut agent = agent.lock().await;
        let result = agent.run(&input).await;
        drop(agent);
        match result {
            Ok(()) => {}
            Err(dtcloud_code_core::error::CoreError::Cancelled) => {
                eprintln!("\n\x1b[33mCancelled.\x1b[0m");
                break;
            }
            Err(dtcloud_code_core::error::CoreError::MaxStepsExceeded) => {
                eprintln!("\n\x1b[33mMax steps exceeded.\x1b[0m");
            }
            Err(e) => {
                eprintln!("\n\x1b[31mError:\x1b[0m {}", e);
            }
        }
    }

    Ok(())
}

pub async fn chat_tui(
    model_override: Option<&str>,
    max_steps: Option<u32>,
    _yolo: bool,
) -> anyhow::Result<()> {
    // Load config.
    let config = dtcloud_code_config::loader::load(None, model_override)
        .map_err(|e| anyhow::anyhow!("config load failed: {}", e))?;

    if config.providers.is_empty() {
        anyhow::bail!("No providers configured. Run `dtcloud-code setup` first.");
    }

    dtcloud_code_provider_openai::register();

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

    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins() {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    let session_id = dtcloud_code_core::session_store::new_session_id();
    let system_prompt = dtcloud_code_core::project_instructions::build_system_prompt(&super::default_system_prompt());
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: max_steps.unwrap_or(config.agent.max_steps),
        system_prompt,
        session_id,
    };

    crate::tui::app::run_tui(
        provider,
        registry,
        agent_config,
        build_permission_gate(&config, _yolo),
        super::build_sandbox(&config),
    )
    .await
}

/// Build a permission gate from config.
/// `chat` is interactive: an `ask` policy prompts the user (with session-grant
/// memoization). Previously Ask silently allowed, bypassing the policy entirely.
fn build_permission_gate(
    config: &dtcloud_code_config::Config,
    yolo: bool,
) -> Option<dtcloud_code_core::agent::PermissionGate> {
    if yolo {
        // YOLO mode: allow everything.
        return None;
    }
    let policy = dtcloud_code_permission::policy_from_config(
        &config.permissions.mode,
        &config.permissions.deny,
        &config.permissions.allow,
        &config.permissions.ask,
    );
    Some(
        dtcloud_code_permission::Gate::new(policy, /* interactive */ true)
            .into_permission_gate(),
    )
}

enum SlashCommandResult {
    Continue,
    Quit,
}

async fn handle_slash_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) -> SlashCommandResult {
    match input {
        "/quit" | "/exit" | "/q" => {
            eprintln!("Goodbye!");
            SlashCommandResult::Quit
        }
        "/help" | "/h" => {
            eprintln!("\n\x1b[1mSlash Commands:\x1b[0m");
            eprintln!("  /help, /h                    — Show this help");
            eprintln!("  /quit, /q                    — Quit");
            eprintln!("  /clear                       — Clear conversation history");
            eprintln!("  /undo                        — Undo the last write tool (snapshot rollback)");
            eprintln!("  /redo                        — Redo the last undone write");
            eprintln!("  /changes                     — Show recent file changes in this session");
            eprintln!("  /image <path>                — Read an image file (base64 + metadata for vision models)");
            eprintln!("  /bg <prompt>                 — Run a prompt in the background");
            eprintln!("  /bg list                     — List background sessions");
            eprintln!("  /bg drop <N>                 — Drop background session N");
            eprintln!("  /plugin install <git-url>    — Clone a plugin repo into ~/.dtcloud-code/plugins/");
            eprintln!("  /plugin list                 — List installed plugins");
            eprintln!("  /plugin remove <name>        — Remove an installed plugin");
            eprintln!();
            SlashCommandResult::Continue
        }
        "/clear" => {
            eprintln!("(conversation cleared — TODO: implement session reset)");
            SlashCommandResult::Continue
        }
        s if s.starts_with("/image") => {
            handle_image_command(s);
            SlashCommandResult::Continue
        }
        s if s.starts_with("/plugin") => {
            handle_plugin_command(s);
            SlashCommandResult::Continue
        }
        s if s.starts_with("/bg") => {
            handle_bg_command(s, bg_manager, agent, bg_tx).await;
            SlashCommandResult::Continue
        }
        "/undo" => {
            let agent_lock = agent.lock().await;
            let result = agent_lock.undo_manager.as_ref()
                .and_then(|m| m.undo());
            match result {
                Some(msg) => eprintln!("\x1b[36m{}\x1b[0m", msg),
                None => eprintln!("\x1b[33mNothing to undo.\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        "/redo" => {
            let agent_lock = agent.lock().await;
            let result = agent_lock.undo_manager.as_ref()
                .and_then(|m| m.redo());
            match result {
                Some(msg) => eprintln!("\x1b[36m{}\x1b[0m", msg),
                None => eprintln!("\x1b[33mNothing to redo.\x1b[0m"),
            }
            SlashCommandResult::Continue
        }
        "/changes" => {
            let agent_lock = agent.lock().await;
            let changes = agent_lock.undo_manager.as_ref()
                .map(|m| m.recent_changes(10))
                .unwrap_or_default();
            if changes.is_empty() {
                eprintln!("\x1b[33mNo file changes in this session.\x1b[0m");
            } else {
                eprintln!("\x1b[1mRecent file changes:\x1b[0m");
                for (i, c) in changes.iter().enumerate() {
                    eprintln!("  {}. \x1b[36m{}\x1b[0m (\x1b[33m{}\x1b[0m)", i + 1, c.file, c.tool);
                }
            }
            SlashCommandResult::Continue
        }
        _ => {
            eprintln!("\x1b[33mUnknown command: {}\x1b[0m  Type /help for available commands.", input);
            SlashCommandResult::Continue
        }
    }
}

/// Handle `/bg <prompt>` | `/bg list` | `/bg drop <N>`.
async fn handle_bg_command(
    input: &str,
    bg_manager: &mut dtcloud_code_core::bg_session::BgManager,
    agent: &std::sync::Arc<tokio::sync::Mutex<dtcloud_code_core::agent::Agent>>,
    bg_tx: &tokio::sync::mpsc::UnboundedSender<(usize, dtcloud_code_core::bg_session::BgStatus)>,
) {
    let rest = input.trim().strip_prefix("/bg").unwrap_or("").trim();
    if rest.is_empty() {
        eprintln!("\x1b[33mUsage:\x1b[0m /bg <prompt> | /bg list | /bg drop <N>");
        return;
    }
    if rest == "list" {
        let sessions = bg_manager.list();
        if sessions.is_empty() {
            eprintln!("No background sessions.");
        } else {
            eprintln!("\n\x1b[1mBackground sessions ({}):\x1b[0m", sessions.len());
            for s in sessions {
                let status = match &s.status {
                    dtcloud_code_core::bg_session::BgStatus::Running => "\x1b[33mrunning\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Done => "\x1b[32mdone\x1b[0m",
                    dtcloud_code_core::bg_session::BgStatus::Error(_) => "\x1b[31merror\x1b[0m",
                };
                eprintln!("  #{} [{}] {}", s.id, status, s.prompt);
            }
            eprintln!();
        }
        return;
    }
    if let Some(drop_arg) = rest.strip_prefix("drop ") {
        match drop_arg.trim().parse::<usize>() {
            Ok(id) => {
                if bg_manager.drop(id) {
                    eprintln!("\x1b[32m✓ Dropped bg #{}\x1b[0m", id);
                } else {
                    eprintln!("\x1b[33mNo bg session #{}\x1b[0m", id);
                }
            }
            Err(_) => eprintln!("\x1b[33mUsage:\x1b[0m /bg drop <N>"),
        }
        return;
    }
    // Otherwise: spawn a background session with the rest as the prompt.
    if bg_manager.is_full() {
        eprintln!("\x1b[31mBackground slots full (max 16). Drop one first.\x1b[0m");
        return;
    }
    let id = bg_manager.spawn(rest.to_string(), agent.clone(), bg_tx.clone());
    eprintln!("\x1b[1;36m[bg #{} spawned]\x1b[0m {}", id, rest);
}

/// Handle `/plugin install|list|remove <arg>`.
fn handle_plugin_command(input: &str) {
    // Split off the leading "/plugin", then tokenize the rest.
    let rest = input.trim().strip_prefix("/plugin").unwrap_or("").trim();
    let mut parts = rest.split_whitespace();
    let sub = parts.next().unwrap_or("");

    match sub {
        "" => {
            eprintln!("\x1b[33mUsage:\x1b[0m /plugin install <git-url> | /plugin list | /plugin remove <name>");
        }
        "install" => {
            let url = match parts.next() {
                Some(u) => u,
                None => {
                    eprintln!("\x1b[33mUsage:\x1b[0m /plugin install <git-url>");
                    return;
                }
            };
            match dtcloud_code_core::plugin_install::install(url) {
                Ok(_) => {
                    eprintln!("Skills/commands are surfaced to ~/.dtcloud-code/ and load on next session.");
                    if let Some(_toml) = std::fs::read_to_string(
                        std::env::var("HOME").unwrap_or_default() + "/.dtcloud-code/plugins"
                    ).ok().and_then(|_| None::<String>) {
                        // (MCP merge handled by caller if needed; surface note only.)
                    }
                    eprintln!("\x1b[90mNote: restart `dtcloud-code chat` for new MCP servers to register.\x1b[0m");
                }
                Err(e) => {
                    eprintln!("\x1b[31mInstall failed:\x1b[0m {}", e);
                }
            }
        }
        "list" => {
            match dtcloud_code_core::plugin_install::list_installed() {
                Ok(plugins) if plugins.is_empty() => {
                    eprintln!("No plugins installed. Try: /plugin install <git-url>");
                }
                Ok(plugins) => {
                    eprintln!("\n\x1b[1mInstalled plugins ({}):\x1b[0m", plugins.len());
                    for (name, path) in &plugins {
                        let skill_marker = if path.join("SKILL.md").exists()
                            || path.join(".dtcloud-code").join("skills").is_dir()
                            || path.join("skills").is_dir()
                        {
                            "skills"
                        } else {
                            ""
                        };
                        let cmd_marker = if path.join(".dtcloud-code").join("commands").is_dir()
                            || path.join("commands").is_dir()
                        {
                            "cmds"
                        } else {
                            ""
                        };
                        let mcp_marker = if path.join("plugin.toml").exists() { "mcp" } else { "" };
                        let markers = [skill_marker, cmd_marker, mcp_marker]
                            .iter()
                            .filter(|s| !s.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join(",");
                        let markers = if markers.is_empty() { "-".to_string() } else { markers };
                        eprintln!("  \x1b[36m{}\x1b[0m [{}] {}", name, markers, path.display());
                    }
                    eprintln!();
                }
                Err(e) => {
                    eprintln!("\x1b[31mList failed:\x1b[0m {}", e);
                }
            }
        }
        "remove" => {
            let name = match parts.next() {
                Some(n) => n,
                None => {
                    eprintln!("\x1b[33mUsage:\x1b[0m /plugin remove <name>");
                    return;
                }
            };
            match dtcloud_code_core::plugin_install::remove(name) {
                Ok(true) => {}
                Ok(false) => {
                    eprintln!("\x1b[33mNo plugin named '{}' is installed.\x1b[0m", name);
                }
                Err(e) => {
                    eprintln!("\x1b[31mRemove failed:\x1b[0m {}", e);
                }
            }
        }
        other => {
            eprintln!("\x1b[33mUnknown /plugin subcommand:\x1b[0m {}  (install|list|remove)", other);
        }
    }
}

/// Handle `/image <path>` — read an image and print metadata + base64 summary.
fn handle_image_command(input: &str) {
    let rest = input.trim().strip_prefix("/image").unwrap_or("").trim();
    if rest.is_empty() {
        eprintln!("\x1b[33mUsage:\x1b[0m /image <path-to-image>");
        return;
    }
    // Use the read_image tool's execute directly.
    let tool = dtcloud_code_tool_builtin::read_image::ReadImage;
    let args = serde_json::json!({ "path": rest, "metadata_only": false });
    // We can't await here (not async), so run in a blocking context.
    let rt = tokio::runtime::Handle::current();
    match rt.block_on(dtcloud_code_core::tool::Tool::execute(&tool, args)) {
        Ok(output) => {
            // Print a truncated version — the base64 payload can be huge.
            let lines: Vec<&str> = output.lines().collect();
            let meta_lines = lines.iter().take_while(|l| !l.starts_with("base64:")).count();
            for line in &lines[..meta_lines] {
                eprintln!("  {}", line);
            }
            if meta_lines < lines.len() {
                // Show base64 length only, not the full payload.
                if let Some(bl) = lines.iter().find(|l| l.starts_with("base64_length:")) {
                    eprintln!("  {}", bl);
                }
                eprintln!("  \x1b[90m(base64 payload omitted for display — tool has full data)\x1b[0m");
            }
        }
        Err(e) => {
            eprintln!("\x1b[31mError:\x1b[0m {}", e);
        }
    }
}

/// Open an external editor ($EDITOR / vi) for composing a long message.
/// Writes `initial` text into a temp file, spawns $EDITOR, waits for it to
/// close, then reads the file contents back.
fn edit_with_external_editor(initial: &str) -> std::io::Result<String> {
    let editor = std::env::var("EDITOR")
        .or_else(|_| std::env::var("VISUAL"))
        .unwrap_or_else(|_| "vi".to_string());

    let tmp = std::env::temp_dir().join("dtcloud-code-edit-msg.txt");
    if !initial.is_empty() {
        std::fs::write(&tmp, initial)?;
    } else {
        // Write a helpful comment as guidance.
        std::fs::write(&tmp, "# Write your message here. Save and exit to send.\n")?;
    }

    let status = std::process::Command::new(&editor)
        .arg(&tmp)
        .status()?;

    if !status.success() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            format!("Editor '{}' exited with error", editor),
        ));
    }

    let content = std::fs::read_to_string(&tmp)?;
    let cleaned: String = content
        .lines()
        .filter(|l| !l.starts_with('#'))  // strip comment lines
        .collect::<Vec<&str>>()
        .join("\n")
        .trim()
        .to_string();

    let _ = std::fs::remove_file(&tmp);
    Ok(cleaned)
}
