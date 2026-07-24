use dtcloud_code_core::tool::Tool;
use std::sync::Arc;

pub fn configured_tools(config: &dtcloud_code_config::Config) -> Vec<Arc<dyn Tool>> {
    config
        .plugins
        .iter()
        .flat_map(|plugin| {
            plugin.trusted_read_only_tools.iter().map(|tool_name| {
                Arc::new(dtcloud_code_plugin::tool_adapter::DeferredMcpTool::new(
                    &plugin.name,
                    tool_name,
                )) as Arc<dyn Tool>
            })
        })
        .collect()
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
}
