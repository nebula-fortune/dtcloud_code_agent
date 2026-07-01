//! todowrite: agent-managed task list, persisted to ~/.dtcloud-code/todos/.
//!
//! Supports add / list / complete / remove operations.
//! Each session gets its own task file, scoped by session_id.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::{Deserialize, Serialize};

pub struct TodoWrite;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: u64,
    pub description: String,
    pub done: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskList {
    next_id: u64,
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Args {
    action: String,
    #[serde(default)]
    task: String,
    #[serde(default)]
    id: u64,
}

impl TaskList {
    fn load(session_id: &str) -> Self {
        let path = todos_dir().join(format!("{}.json", session_id));
        if let Ok(data) = std::fs::read_to_string(&path) {
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            TaskList::default()
        }
    }

    fn save(&self, session_id: &str) {
        let dir = todos_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{}.json", session_id));
        if let Ok(data) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, data);
        }
    }
}

impl Default for TaskList {
    fn default() -> Self {
        Self {
            next_id: 1,
            tasks: Vec::new(),
        }
    }
}

fn todos_dir() -> std::path::PathBuf {
    let base = std::env::var("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    base.join(".dtcloud-code").join("todos")
}

/// Return a session ID from the environment (set by AgentConfig when session
/// persistence is active), or "default" as fallback.
fn current_session_id() -> String {
    // The agent sets this env var from AgentConfig.session_id at startup.
    std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_else(|_| "default".to_string())
}

#[async_trait]
impl Tool for TodoWrite {
    fn name(&self) -> &str {
        "todowrite"
    }

    fn description(&self) -> &str {
        "Manage a persistent task list. Actions: 'add' (with 'task' text), 'list', 'complete' (with 'id'), 'remove' (with 'id'). Persisted per session."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["add", "list", "complete", "remove"],
                    "description": "Operation to perform"
                },
                "task": {
                    "type": "string",
                    "description": "Task description (required for 'add')"
                },
                "id": {
                    "type": "integer",
                    "description": "Task ID (required for 'complete' and 'remove')"
                }
            },
            "required": ["action"]
        })
    }

    fn read_only(&self) -> bool {
        false
    }

    async fn execute(&self, args: serde_json::Value) -> Result<String> {
        let args: Args = serde_json::from_value(args).map_err(|e| {
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {}", e))
        })?;

        let session = current_session_id();
        let mut task_list = TaskList::load(&session);

        match args.action.as_str() {
            "add" => {
                let desc = args.task.trim().to_string();
                if desc.is_empty() {
                    return Err(dtcloud_code_core::error::CoreError::ToolError(
                        "todowrite: 'task' field is required for 'add' action".to_string(),
                    ));
                }
                let id = task_list.next_id;
                task_list.next_id += 1;
                task_list.tasks.push(Task {
                    id,
                    description: desc.clone(),
                    done: false,
                });
                task_list.save(&session);
                Ok(format!("✅ Task #{} added: {}", id, desc))
            }

            "list" => {
                if task_list.tasks.is_empty() {
                    return Ok("📋 No tasks.".to_string());
                }
                let mut lines = Vec::new();
                for t in &task_list.tasks {
                    let status = if t.done { "✅" } else { "⬜" };
                    lines.push(format!("{} #{} — {}", status, t.id, t.description));
                }
                Ok(lines.join("\n"))
            }

            "complete" => {
                let desc;
                if let Some(t) = task_list.tasks.iter_mut().find(|t| t.id == args.id) {
                    t.done = true;
                    desc = t.description.clone();
                } else {
                    return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "todowrite: no task with id #{}",
                        args.id
                    )));
                }
                task_list.save(&session);
                Ok(format!("✅ Task #{} completed: {}", args.id, desc))
            }

            "remove" => {
                let len_before = task_list.tasks.len();
                task_list.tasks.retain(|t| t.id != args.id);
                if task_list.tasks.len() < len_before {
                    task_list.save(&session);
                    Ok(format!("🗑️ Removed task #{}", args.id))
                } else {
                    Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "todowrite: no task with id #{}",
                        args.id
                    )))
                }
            }

            other => Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "todowrite: unknown action '{}'. Use: add, list, complete, remove",
                other
            ))),
        }
    }
}
