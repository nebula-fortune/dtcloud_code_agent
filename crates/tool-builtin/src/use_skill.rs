//! use_skill tool: invoke a named skill with arguments.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::Deserialize;

pub struct UseSkill;

#[derive(Deserialize)]
struct Args {
    name: String,
    #[serde(default)]
    arguments: String,
}

#[async_trait]
impl Tool for UseSkill {
    fn name(&self) -> &str {
        "use_skill"
    }
    fn description(&self) -> &str {
        "Invoke a named skill (reusable prompt template) with arguments. Skills are loaded from ~/.dtcloud-code/skills/ and .dtcloud-code/skills/."
    }
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Skill name" },
                "arguments": { "type": "string", "description": "Arguments to pass to the skill template" }
            },
            "required": ["name"]
        })
    }
    fn read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        let mut registry = dtcloud_code_core::skills::SkillRegistry::new();
        registry.load_all();

        match registry.resolve(&args.name, &args.arguments) {
            Some(prompt) => Ok(prompt),
            None => {
                let available: Vec<String> = registry
                    .list()
                    .iter()
                    .map(|s| format!("  {} — {}", s.name, s.description))
                    .collect();
                if available.is_empty() {
                    Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "skill '{}' not found. No skills loaded.",
                        args.name
                    )))
                } else {
                    Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "skill '{}' not found. Available:\n{}",
                        args.name,
                        available.join("\n")
                    )))
                }
            }
        }
    }
}
