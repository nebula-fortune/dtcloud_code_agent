//! `DtcloudCode` CLI: the main entry point.

mod commands;
mod tui;

use clap::Parser;

#[derive(Parser)]
#[command(name = "dtcloud-code")]
#[command(about = "A DeepSeek-native AI coding agent for your terminal")]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(clap::Subcommand)]
enum Commands {
    /// Interactive setup wizard.
    Setup,
    /// Run a one-shot prompt.
    Run {
        /// The prompt to send.
        prompt: String,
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
        action: PluginAction,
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

#[derive(clap::Subcommand)]
pub enum PluginAction {
    /// Clone a plugin repo into ~/.dtcloud-code/plugins/ and surface its skills/commands.
    Install {
        /// Git URL or local path to clone.
        url: String,
    },
    /// List installed plugins.
    List,
    /// Remove an installed plugin.
    Remove {
        /// Plugin name.
        name: String,
    },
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

    match cli.command {
        None | Some(Commands::Setup) => commands::setup().await?,
        Some(Commands::Run {
            prompt,
            model,
            max_steps,
            yolo,
            planner,
        }) => commands::run(&prompt, model.as_deref(), max_steps, yolo, planner).await?,
        Some(Commands::Chat {
            model,
            max_steps,
            yolo,
            simple,
        }) => {
            if simple {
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
        }) => commands::serve::serve(&addr, model.as_deref(), max_steps, yolo).await?,
        Some(Commands::Plugin { action }) => commands::plugin::run(action)?,
        Some(Commands::Login {
            issuer,
            client_id,
            client_secret,
            port,
        }) => commands::login::login(&issuer, client_id, client_secret, port).await?,
        Some(Commands::Logout { issuer }) => commands::login::logout(&issuer)?,
        Some(Commands::Init) => commands::init::init()?,
    }

    Ok(())
}
