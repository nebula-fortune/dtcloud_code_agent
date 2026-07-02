//! todowrite: agent-managed task list, persisted to ~/.dtcloud-code/todos/.
//!
//! Supports add / list / complete / remove / subtask operations.
//! Task IDs use tree notation: T1, T1.1, T1.2, T1.1.1, etc.
//! Each session gets its own task file, scoped by `session_id`.

use async_trait::async_trait;
use dtcloud_code_core::error::Result;
use dtcloud_code_core::tool::Tool;
use serde::{Deserialize, Serialize};

pub struct TodoWrite;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    /// Tree-structured ID: "1", "1.1", "1.2.1", etc.
    pub id: String,
    pub description: String,
    pub done: bool,
    /// Parent task ID (None for top-level tasks).
    #[serde(default)]
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TaskList {
    /// Monotonic counter for generating the next top-level ID.
    next_top_id: u64,
    tasks: Vec<Task>,
}

#[derive(Deserialize)]
struct Args {
    action: String,
    #[serde(default)]
    task: String,
    #[serde(default)]
    id: String,
    /// Parent task ID for creating subtasks (e.g. "1" makes "1.1").
    #[serde(default)]
    parent: String,
}

impl TaskList {
    fn load(session_id: &str) -> Self {
        let path = todos_dir().join(format!("{session_id}.json"));
        if let Ok(data) = std::fs::read_to_string(&path) {
            serde_json::from_str(&data).unwrap_or_default()
        } else {
            TaskList::default()
        }
    }

    fn save(&self, session_id: &str) {
        let dir = todos_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("{session_id}.json"));
        if let Ok(data) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, data);
        }
    }

    /// Generate the next child ID under a given parent.
    /// "" or "0" means top-level: finds max top-level ID and increments.
    fn next_child_id(&self, parent: &str) -> String {
        if parent.is_empty() || parent == "0" {
            // Top-level: just use the monotonic counter.
            let id = self.next_top_id;
            id.to_string()
        } else {
            // Find all existing children of this parent and compute the next.
            let prefix = format!("{}.", parent);
            let max_child: u64 = self
                .tasks
                .iter()
                .filter_map(|t| {
                    if t.id.starts_with(&prefix) {
                        t.id[prefix.len()..].split('.').next()?.parse().ok()
                    } else {
                        None
                    }
                })
                .max()
                .unwrap_or(0);
            format!("{}.{}", parent, max_child + 1)
        }
    }

    /// Get the display depth of a task (1 for top-level, 2 for T1.1, etc.)
    fn depth(id: &str) -> usize {
        id.chars().filter(|c| *c == '.').count() + 1
    }

    /// Render a task with tree indentation.
    fn render(&self) -> Vec<String> {
        let mut lines = Vec::new();

        // Sort by ID for stable tree ordering
        let mut sorted = self.tasks.clone();
        sorted.sort_by(|a, b| {
            let a_parts: Vec<u64> = a.id.split('.').filter_map(|p| p.parse().ok()).collect();
            let b_parts: Vec<u64> = b.id.split('.').filter_map(|p| p.parse().ok()).collect();
            a_parts.cmp(&b_parts)
        });

        for t in &sorted {
            let status = if t.done { "✅" } else { "⬜" };
            let indent = "  ".repeat(Self::depth(&t.id).saturating_sub(1));
            lines.push(format!(
                "{}{} T{} — {}",
                indent, status, t.id, t.description
            ));
        }
        lines
    }
}

impl Default for TaskList {
    fn default() -> Self {
        Self {
            next_top_id: 1,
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

/// Return a session ID from the environment (set by `AgentConfig` when session
/// persistence is active), or "default" as fallback.
fn current_session_id() -> String {
    // The agent sets this env var from AgentConfig.session_id at startup.
    std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_else(|_| "default".to_string())
}

#[async_trait]
impl Tool for TodoWrite {
    fn name(&self) -> &'static str {
        "todowrite"
    }

    fn description(&self) -> &'static str {
        "Manage a persistent task list with tree-structured IDs (T1, T1.1, T1.1.1). \
         Actions: 'add' (with 'task' text, optional 'parent' for subtask), 'list', \
         'complete' (with 'id'), 'remove' (with 'id'). Persisted per session."
    }

    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["add", "list", "complete", "remove", "subtask"],
                    "description": "Operation to perform"
                },
                "task": {
                    "type": "string",
                    "description": "Task description (required for 'add')"
                },
                "id": {
                    "type": "string",
                    "description": "Task ID like '1', '1.1', '1.2.1' (required for 'complete' and 'remove')"
                },
                "parent": {
                    "type": "string",
                    "description": "Parent task ID for adding a subtask (e.g. '1' makes '1.1')"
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
            dtcloud_code_core::error::CoreError::ToolError(format!("invalid args: {e}"))
        })?;

        let session = current_session_id();
        let mut task_list = TaskList::load(&session);

        match args.action.as_str() {
            "add" | "subtask" => {
                let desc = args.task.trim().to_string();
                if desc.is_empty() {
                    return Err(dtcloud_code_core::error::CoreError::ToolError(
                        "todowrite: 'task' field is required for 'add' action".to_string(),
                    ));
                }
                let parent = if args.action == "subtask" || !args.parent.is_empty() {
                    args.parent.clone()
                } else {
                    String::new()
                };
                let id = task_list.next_child_id(&parent);

                // Track if we used top-level ID (increment counter).
                if parent.is_empty() || parent == "0" {
                    task_list.next_top_id += 1;
                }

                let parent_id = if parent.is_empty() || parent == "0" {
                    None
                } else {
                    Some(parent.clone())
                };

                task_list.tasks.push(Task {
                    id: id.clone(),
                    description: desc.clone(),
                    done: false,
                    parent_id,
                });
                task_list.save(&session);
                Ok(format!("✅ Task T{} added: {}", id, desc))
            }

            "list" => {
                if task_list.tasks.is_empty() {
                    return Ok("📋 No tasks.".to_string());
                }
                Ok(task_list.render().join("\n"))
            }

            "complete" => {
                let desc;
                if let Some(t) = task_list.tasks.iter_mut().find(|t| t.id == args.id) {
                    t.done = true;
                    desc = t.description.clone();
                } else {
                    return Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "todowrite: no task with id T{}",
                        args.id
                    )));
                }
                task_list.save(&session);
                Ok(format!("✅ Task T{} completed: {}", args.id, desc))
            }

            "remove" => {
                let len_before = task_list.tasks.len();
                // Remove the task and all its subtasks.
                let prefix = format!("{}.", args.id);
                task_list
                    .tasks
                    .retain(|t| t.id != args.id && !t.id.starts_with(&prefix));
                if task_list.tasks.len() < len_before {
                    task_list.save(&session);
                    let removed = len_before - task_list.tasks.len();
                    if removed > 1 {
                        Ok(format!(
                            "🗑️ Removed T{} and {} subtask(s)",
                            args.id,
                            removed - 1
                        ))
                    } else {
                        Ok(format!("🗑️ Removed task T{}", args.id))
                    }
                } else {
                    Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                        "todowrite: no task with id T{}",
                        args.id
                    )))
                }
            }

            other => Err(dtcloud_code_core::error::CoreError::ToolError(format!(
                "todowrite: unknown action '{other}'. Use: add, list, complete, remove"
            ))),
        }
    }
}
