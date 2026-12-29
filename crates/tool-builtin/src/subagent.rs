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
        "Spawn a specialized sub-agent to accomplish a task. Args: 'role' (builtin: general|explore|scout|reviewer|tester|architect, or a custom agent declared in .dtcloud-code/agents/*.md), 'task' (the prompt), 'mode' (inline|cross_process), and optional 'bg'. inline runs in this process and shares recent conversation context; cross_process forks an independent dtcode process (survives context limits, cancellable) and returns the child's final reply with token usage. bg:true runs the child in the background and returns a tracking id immediately: with mode=inline the child lives in this process (concurrency-capped, result lands in the background registry); with mode=cross_process it runs in an independent task-run process and survives this one exiting."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "role": {
                    "type": "string",
                    "description": "Sub-agent role. Builtins: explore (survey codebase), scout (quick pattern scan), reviewer (code review), tester (write tests), architect (architecture review), general (default). Custom agents declared in .dtcloud-code/agents/*.md are also valid; unknown names fall back to general and the result lists the available custom agents."
                },
                "task": {
                    "type": "string",
                    "description": "The prompt/task for the sub-agent"
                },
                "bg": {
                    "type": "boolean",
                    "description": "Run in background: return a tracking id immediately instead of waiting for the result (inline = in-process registry; cross_process = exit-survivable task-run process)"
                },
                "mode": {
                    "type": "string",
                    "enum": ["inline", "cross_process"],
                    "default": "inline",
                    "description": "Execution mode: 'inline' (same process, default), 'cross_process' (independent dtcode process; returns the sub-agent's final reply and usage; cancellable)"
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
