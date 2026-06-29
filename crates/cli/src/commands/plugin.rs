//! `reasonix plugin install|list|remove` — manage plugins without booting the agent.

use crate::PluginAction;

/// Run a plugin subcommand.
pub fn run(action: PluginAction) -> anyhow::Result<()> {
    match action {
        PluginAction::Install { url } => {
            reasonix_core::plugin_install::install(&url)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            Ok(())
        }
        PluginAction::List => {
            let plugins = reasonix_core::plugin_install::list_installed()
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            if plugins.is_empty() {
                println!("No plugins installed.");
                println!("Try: reasonix plugin install <git-url>");
                return Ok(());
            }
            println!("Installed plugins ({}):", plugins.len());
            for (name, path) in &plugins {
                let mut markers: Vec<&str> = Vec::new();
                if path.join("SKILL.md").exists()
                    || path.join(".reasonix").join("skills").is_dir()
                    || path.join("skills").is_dir()
                {
                    markers.push("skills");
                }
                if path.join(".reasonix").join("commands").is_dir()
                    || path.join("commands").is_dir()
                {
                    markers.push("cmds");
                }
                if path.join("plugin.toml").exists() {
                    markers.push("mcp");
                }
                let m = if markers.is_empty() { "-".to_string() } else { markers.join(",") };
                println!("  {} [{}] {}", name, m, path.display());
            }
            Ok(())
        }
        PluginAction::Remove { name } => {
            match reasonix_core::plugin_install::remove(&name) {
                Ok(true) => Ok(()),
                Ok(false) => {
                    println!("No plugin named '{}' is installed.", name);
                    Ok(())
                }
                Err(e) => Err(anyhow::anyhow!("{}", e)),
            }
        }
    }
}
