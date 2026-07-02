//! `DTCloud Code Agent` CLI: the main entry point.

mod commands;
mod tui;

use clap::Parser;

#[derive(Parser)]
#[command(name = "dtcloud-code")]
#[command(about = "A DeepSeek-native AI coding agent for your terminal")]
#[command(version)]
struct Cli {
    /// Prompt to run directly (positional, like AtomCode).
    /// If provided without a subcommand, runs in one-shot mode.
    prompt: Option<String>,

    /// Model override (provider name or provider/model).
    #[arg(long, short, global = true)]
    model: Option<String>,

    /// Max tool-call steps (0 = unlimited).
    #[arg(long, global = true)]
    max_steps: Option<u32>,

    /// YOLO mode: skip permission prompts.
    #[arg(long, global = true)]
    yolo: bool,

    /// Sandbox access preset: read-only | workspace-write | danger-full-access.
    /// Default workspace-write. --yolo is shorthand for danger-full-access.
    #[arg(long, global = true, value_parser = clap::builder::ValueParser::new(parse_sandbox))]
    sandbox: Option<dtcloud_code_permission::SandboxMode>,

    /// Approval policy: untrusted | on-request | never.
    /// Default untrusted. --yolo implies never.
    #[arg(long, global = true, value_parser = clap::builder::ValueParser::new(parse_approval))]
    ask_for_approval: Option<dtcloud_code_permission::ApprovalPolicy>,

    /// Enable planner+executor two-model coordination.
    #[arg(long, global = true)]
    planner: bool,

    /// Start interactive chat (terminal UI). Now the default with no prompt;
    /// this flag is accepted for backward compatibility.
    #[arg(long, short, global = true)]
    chat: bool,

    /// Use simple line-based UI instead of TUI.
    #[arg(long, global = true)]
    simple: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(clap::Subcommand)]
enum Commands {
    /// Interactive setup wizard.
    Setup,
    /// Run a one-shot prompt. (Default when a positional prompt is given.)
    Run {
        /// The prompt to send.
        prompt: Option<String>,
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Enable planner+executor two-model coordination.
        #[arg(long)]
        planner: bool,
    },
    /// Interactive multi-turn chat (terminal UI).
    Chat {
        /// Model override (provider name or provider/model).
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps per turn (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
        /// Use simple line-based UI instead of TUI.
        #[arg(long)]
        simple: bool,
    },
    /// Start a local web frontend.
    Serve {
        /// Bind address (default: 127.0.0.1:8787).
        #[arg(long, short, default_value = "127.0.0.1:8787")]
        addr: String,
        /// Model override.
        #[arg(long, short)]
        model: Option<String>,
        /// Max tool-call steps (0 = unlimited).
        #[arg(long)]
        max_steps: Option<u32>,
        /// YOLO mode: skip permission prompts.
        #[arg(long)]
        yolo: bool,
    },
    /// Manage plugins (install/list/remove).
    Plugin {
        #[command(subcommand)]
        action: commands::plugin::PluginAction,
    },
    /// OAuth login (Authorization Code flow). Currently wires `AtomGit`.
    Login {
        /// OAuth issuer to log in to (atomgit).
        #[arg(long, default_value = "atomgit")]
        issuer: String,
        /// Override the registered client id (otherwise read from env/CLI).
        #[arg(long)]
        client_id: Option<String>,
        /// Override the registered client secret (otherwise read from env/CLI).
        #[arg(long)]
        client_secret: Option<String>,
        /// Local callback port (default: random ephemeral port).
        #[arg(long)]
        port: Option<u16>,
    },
    /// Logout: drop a stored OAuth token.
    Logout {
        /// Issuer to log out from (default: atomgit).
        #[arg(long, default_value = "atomgit")]
        issuer: String,
    },
    /// Analyze project and generate .dtcloud-code.md with conventions.
    Init,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Init tracing.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();

    // Resolve the effective sandbox mode + approval policy. `--yolo` is a
    // shorthand for `--sandbox danger-full-access --ask-for-approval never`
    // (kept for backward compatibility, mirrors Codex's
    // `--dangerously-bypass-approvals-and-sandbox`).
    let sandbox_mode = cli
        .sandbox
        .unwrap_or_else(|| {
            if cli.yolo {
                dtcloud_code_permission::SandboxMode::DangerFullAccess
            } else {
                dtcloud_code_permission::SandboxMode::default()
            }
        });
    let approval_policy = cli
        .ask_for_approval
        .unwrap_or_else(|| {
            if cli.yolo {
                dtcloud_code_permission::ApprovalPolicy::Never
            } else {
                dtcloud_code_permission::ApprovalPolicy::default()
            }
        });

    // If a positional prompt is given without a subcommand, treat as run.
    // This enables the AtomCode-like `dtcloudcode "explain this"` workflow.
    match cli.command {
        None => {
            if let Some(prompt) = cli.prompt {
                commands::run(
                    &prompt,
                    cli.model.as_deref(),
                    cli.max_steps,
                    cli.yolo,
                    cli.planner,
                    sandbox_mode,
                    approval_policy,
                )
                .await?;
            } else {
                // No prompt and no subcommand: default to interactive chat
                // (equivalent to `--chat`). `--chat` flag is accepted but now
                // redundant; explicit setup is via the `setup` subcommand.
                if cli.simple {
                    commands::chat::chat(cli.model.as_deref(), cli.max_steps, cli.yolo).await?;
                } else {
                    commands::chat::chat_tui(cli.model.as_deref(), cli.max_steps, cli.yolo).await?;
                }
            }
        }
        Some(Commands::Run {
            prompt,
            model,
            max_steps,
            yolo,
            planner,
        }) => {
            let prompt = prompt.or_else(|| {
                // If Run subcommand has no prompt, use the top-level positional.
                if !cli.prompt.as_deref().unwrap_or("").is_empty() {
                    cli.prompt
                } else {
                    None
                }
            });
            match prompt {
                Some(p) => {
                    commands::run(
                        &p,
                        model.as_deref().or(cli.model.as_deref()),
                        max_steps.or(cli.max_steps),
                        yolo || cli.yolo,
                        planner || cli.planner,
                        sandbox_mode,
                        approval_policy,
                    )
                    .await?
                }
                None => {
                    eprintln!("⚠  No prompt provided. Usage: dtcloudcode run \"<prompt>\"");
                    std::process::exit(1);
                }
            }
        }
        Some(Commands::Chat {
            model,
            max_steps,
            yolo,
            simple,
        }) => {
            let model = model.or_else(|| cli.model.clone());
            let max_steps = max_steps.or(cli.max_steps);
            let yolo = yolo || cli.yolo;
            if simple || cli.simple {
                commands::chat::chat(model.as_deref(), max_steps, yolo).await?;
            } else {
                commands::chat::chat_tui(model.as_deref(), max_steps, yolo).await?;
            }
        }
        Some(Commands::Serve {
            addr,
            model,
            max_steps,
            yolo,
        }) => {
            commands::serve::serve(
                &addr,
                model.as_deref().or(cli.model.as_deref()),
                max_steps.or(cli.max_steps),
                yolo || cli.yolo,
            )
            .await?
        }
        Some(Commands::Plugin { action }) => commands::plugin::run(action)?,
        Some(Commands::Login {
            issuer,
            client_id,
            client_secret,
            port,
        }) => commands::login::login(&issuer, client_id, client_secret, port).await?,
        Some(Commands::Logout { issuer }) => commands::login::logout(&issuer)?,
        Some(Commands::Init) => commands::init::init()?,
        Some(Commands::Setup) => commands::setup().await?,
    }

    Ok(())
}

/// clap value parser for `--sandbox` (delegates to `SandboxMode::from_str`).
fn parse_sandbox(s: &str) -> Result<dtcloud_code_permission::SandboxMode, String> {
    use std::str::FromStr;
    dtcloud_code_permission::SandboxMode::from_str(s)
}

/// clap value parser for `--ask-for-approval` (delegates to `ApprovalPolicy::from_str`).
fn parse_approval(s: &str) -> Result<dtcloud_code_permission::ApprovalPolicy, String> {
    use std::str::FromStr;
    dtcloud_code_permission::ApprovalPolicy::from_str(s)
}
