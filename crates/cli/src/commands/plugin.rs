//! `dtcloud-code plugin install|list|remove` — manage plugins without booting the agent.

use crate::PluginAction;

/// Run a plugin subcommand.
pub fn run(action: PluginAction) -> anyhow::Result<()> {
    match action {
        PluginAction::Install { url } => {
            dtcloud_code_core::plugin_install::install(&url)
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            Ok(())
        }
        PluginAction::List => {
            let plugins = dtcloud_code_core::plugin_install::list_installed()
                .map_err(|e| anyhow::anyhow!("{}", e))?;
            if plugins.is_empty() {
                println!("No plugins installed.");
                println!("Try: dtcloud-code plugin install <git-url>");
                return Ok(());
            }
            println!("Installed plugins ({}):", plugins.len());
            for (name, path) in &plugins {
                let mut markers: Vec<&str> = Vec::new();
                if path.join("SKILL.md").exists()
                    || path.join(".dtcloud-code").join("skills").is_dir()
                    || path.join("skills").is_dir()
                {
                    markers.push("skills");
                }
                if path.join(".dtcloud-code").join("commands").is_dir()
                    || path.join("commands").is_dir()
                {
                    markers.push("cmds");
                }
                if path.join("plugin.toml").exists() {
                    markers.push("mcp");
                }
                let m = if markers.is_empty() {
                    "-".to_string()
                } else {
                    markers.join(",")
                };
                println!("  {} [{}] {}", name, m, path.display());
            }
            Ok(())
        }
        PluginAction::Remove { name } => match dtcloud_code_core::plugin_install::remove(&name) {
            Ok(true) => Ok(()),
            Ok(false) => {
                println!("No plugin named '{}' is installed.", name);
                Ok(())
            }
            Err(e) => Err(anyhow::anyhow!("{}", e)),
        },
    }
}
