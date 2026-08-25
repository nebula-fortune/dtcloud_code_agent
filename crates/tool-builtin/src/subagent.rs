//! subagent: spawn a specialized child agent to accomplish tasks.
//!
//! Execution is handled by `Agent::execute_subagent` — this file only provides
//! the tool descriptor (name, description, schema) so the model knows about it.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;

/// Placeholder — the actual subagent logic runs in `Agent::execute_subagent`.
/// This tool exists only to register the schema in the tool registry.
pub struct Subagent;

#[async_trait]
impl Tool for Subagent {
    fn name(&self) -> &'static str {
        "subagent"
    }

    fn description(&self) -> &'static str {
        "Spawn a specialized sub-agent to accomplish a task. Args: 'role' (general|explore|scout|reviewer|tester|architect), 'task' (the prompt), 'mode' (inline|cross_process), and optional 'bg' (true to run in background). The sub-agent shares recent conversation context and returns results. Background sub-agents return a tracking ID."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "role": {
                    "type": "string",
                    "enum": ["general", "explore", "scout", "reviewer", "tester", "architect"],
                    "description": "Sub-agent role: explore (survey codebase), scout (quick pattern scan), reviewer (code review), tester (write tests), architect (architecture review), general (default)"
                },
                "task": {
                    "type": "string",
                    "description": "The prompt/task for the sub-agent"
                },
                "bg": {
                    "type": "boolean",
                    "description": "Run in background (returns tracking ID instead of waiting)"
                },
                "mode": {
                    "type": "string",
                    "enum": ["inline", "cross_process"],
                    "default": "inline",
                    "description": "Execution mode: 'inline' (same process, default), 'cross_process' (fork independent dtcode process for environment tasks)"
                }
            },
            "required": ["task"]
        })
    }

    fn read_only(&self) -> bool {
        true
    }

    /// This method should never be called — `Agent::execute_tool` intercepts
    /// the "subagent" name. Fallback: return a helpful message.
    async fn execute(&self, _args: serde_json::Value) -> Result<String> {
        Ok("[subagent] This tool is handled internally by the agent.".to_string())
    }
}
