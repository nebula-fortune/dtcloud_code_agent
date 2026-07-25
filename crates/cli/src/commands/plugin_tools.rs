use dtcloud_code_core::tool::Tool;
use std::collections::HashSet;
use std::io::Write;
use std::sync::Arc;
use tracing::warn;

pub fn configured_tools(config: &dtcloud_code_config::Config) -> Vec<Arc<dyn Tool>> {
    let mut stderr = std::io::stderr();
    configured_tools_with_writer(config, &mut stderr)
}

fn configured_tools_with_writer<W: Write>(
    config: &dtcloud_code_config::Config,
    stderr: &mut W,
) -> Vec<Arc<dyn Tool>> {
    // Dedupe by fully-qualified tool name (`mcp__<server>__<tool>`) so that a
    // collision (two plugins advertising the same tool, or one plugin
    // repeating the same tool twice) doesn't silently lose the first
    // registration inside `Registry::register` (which is a plain `HashMap::insert`).
    // Without this guard, the second `register` call would overwrite the first
    // without any warning — the user would have no idea their configured tool
    // was shadowed. We keep the FIRST occurrence (stable for callers that
    // rely on tool ordering) and emit a `tracing::warn!` so the collision
    // surfaces in operator logs.
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Arc<dyn Tool>> = Vec::new();
    for plugin in &config.plugins {
        for tool_name in &plugin.trusted_read_only_tools {
            let full_name = format!("mcp__{}__{}", plugin.name.replace(' ', "_"), tool_name);
            if !seen.insert(full_name.clone()) {
                warn!(
                    name = %full_name,
                    plugin = %plugin.name,
                    "plugin tool configured multiple times; keeping first"
                );
                let _ = writeln!(
                    stderr,
                    "⚠ plugin tool '{full_name}' configured multiple times; keeping first"
                );
                continue;
            }
            out.push(
                Arc::new(dtcloud_code_plugin::tool_adapter::DeferredMcpTool::new(
                    &plugin.name,
                    tool_name,
                )) as Arc<dyn Tool>,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtcloud_code_config::PluginEntry;
    use std::collections::HashMap;

    fn plugin(name: &str, tool_name: &str) -> PluginEntry {
        PluginEntry {
            name: name.to_string(),
            r#type: "stdio".to_string(),
            command: "unused".to_string(),
            args: Vec::new(),
            env: HashMap::new(),
            url: String::new(),
            headers: HashMap::new(),
            call_timeout_seconds: None,
            trusted_read_only_tools: vec![tool_name.to_string()],
        }
    }

    #[test]
    fn two_plugin_configurations_register_two_tools_without_connecting() {
        let config = dtcloud_code_config::Config {
            plugins: vec![plugin("alpha", "search"), plugin("beta", "lookup")],
            ..Default::default()
        };

        let tools = configured_tools(&config);

        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name(), "mcp__alpha__search");
        assert_eq!(tools[1].name(), "mcp__beta__lookup");
    }

    /// Two plugins advertising the same tool name (collisions across plugins)
    /// must not silently overwrite the first registration. The first plugin
    /// wins, the second is dropped, and a `warn!` is emitted so the operator
    /// sees the collision in logs.
    ///
    /// Note: the namespaced name `mcp__<server>__<tool>` makes different
    /// server names immune to collision — the realistic collision is the same
    /// plugin name showing up twice in the user's config (e.g. an
    /// `[plugins.alpha]` block appearing twice), so that's the shape the
    /// test exercises.
    #[test]
    fn plugin_tools_dedup_warns_on_collision() {
        let config = dtcloud_code_config::Config {
            plugins: vec![plugin("alpha", "shared"), plugin("alpha", "shared")],
            ..Default::default()
        };
        let mut stderr = Vec::new();
        let tools = configured_tools_with_writer(&config, &mut stderr);
        let stderr = String::from_utf8(stderr).unwrap();

        assert_eq!(tools.len(), 1, "duplicate tool names must be deduped");
        assert_eq!(tools[0].name(), "mcp__alpha__shared", "first plugin wins");
        assert!(stderr.contains(
            "⚠ plugin tool 'mcp__alpha__shared' configured multiple times; keeping first"
        ));
    }

    /// A single plugin that lists the same tool twice in its
    /// `trusted_read_only_tools` is also a collision and must be deduped.
    /// This is the more common case in practice (a copy-paste in the user's
    /// config), so we cover it explicitly.
    #[test]
    fn plugin_tools_dedup_warns_on_duplicate_within_one_plugin() {
        let mut p = plugin("alpha", "shared");
        p.trusted_read_only_tools = vec!["shared".to_string(), "shared".to_string()];
        let config = dtcloud_code_config::Config {
            plugins: vec![p],
            ..Default::default()
        };

        let tools = configured_tools(&config);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name(), "mcp__alpha__shared");
    }
}
