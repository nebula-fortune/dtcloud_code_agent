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
    async fn load(session_id: &str) -> Self {
        let path = todos_dir().join(format!("{session_id}.json"));
        match tokio::fs::read_to_string(&path).await {
            Ok(data) => serde_json::from_str(&data).unwrap_or_default(),
            Err(_) => TaskList::default(),
        }
    }

    async fn save(&self, session_id: &str) {
        let dir = todos_dir();
        if tokio::fs::create_dir_all(&dir).await.is_err() {
            return;
        }
        let path = dir.join(format!("{session_id}.json"));
        if let Ok(data) = serde_json::to_string_pretty(self) {
            let _ = crate::fs_atomic::atomic_write(&path, data.as_bytes()).await;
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
            // Find all existing DIRECT children of this parent and compute
            // the next. `is_direct_child_of` (stricter than
            // `is_subtask_of`) ensures that grandchildren like "1.1.1"
            // and unrelated tasks like "10" / "11" that happen to share
            // a numeric prefix don't pollute the count.
            let max_child: u64 = self
                .tasks
                .iter()
                .filter_map(|t| {
                    if is_direct_child_of(parent, &t.id) {
                        // Direct child number is the part right after `parent.`.
                        let rest = &t.id[parent.len() + 1..];
                        rest.split('.').next()?.parse().ok()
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

/// Return a session ID: prefer the `SESSION_ID` task_local (set by `Agent::run`,
/// concurrent-safe), fall back to the `DTCLOUD_CODE_SESSION_ID` env var (set by
/// AgentConfig at startup), or "default".
fn current_session_id() -> String {
    dtcloud_code_core::SESSION_ID.try_get().unwrap_or_else(|_| {
        std::env::var("DTCLOUD_CODE_SESSION_ID").unwrap_or_else(|_| "default".to_string())
    })
}

/// Return true iff `child` is a (direct or transitive) subtask of `parent`.
///
/// Both ids are dot-separated integer sequences. A task is its own
/// subtask only if the strings are exactly equal; for the parent->child
/// relation we additionally require:
///
///   1. `child` is strictly longer than `parent`,
///   2. `child` begins with `parent`,
///   3. the next character in `child` is `.` (so "1" and "11" are NOT
///      parents of "1.1" via this code — the prefix "1" would otherwise
///      match "11" through naive starts_with, and "1.1" would look like
///      a child of "1" only by accident),
///   4. every byte of `child` after `parent.` is a digit or `.`
///      (defensive; we generate ids so this always holds).
///
/// This is the predicate used by `remove` to know which descendants of
/// the deleted task to also drop.
fn is_subtask_of(parent: &str, child: &str) -> bool {
    if child.len() <= parent.len() {
        return false;
    }
    if !child.starts_with(parent) {
        return false;
    }
    // The character right after `parent` in `child` must be '.' to ensure
    // we don't treat "1" as a parent of "10" or "11".
    if child.as_bytes()[parent.len()] != b'.' {
        return false;
    }
    // The remainder must be only digits and dots (the canonical id shape).
    child[parent.len() + 1..]
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.')
}

/// Return true iff `child` is a *direct* (one-level) child of `parent`.
///
/// Stricter than `is_subtask_of`: requires that `child` has exactly one
/// more dot-segment than `parent`. Used by `next_child_id` to compute
/// the next available direct-child number; using the looser
/// `is_subtask_of` here would let grandchildren like "1.1.1" inflate
/// the count and produce a child id that collides with a grandchild.
fn is_direct_child_of(parent: &str, child: &str) -> bool {
    is_subtask_of(parent, child) && child[parent.len() + 1..].split('.').count() == 1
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
        let mut task_list = TaskList::load(&session).await;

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
                task_list.save(&session).await;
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
                task_list.save(&session).await;
                Ok(format!("✅ Task T{} completed: {}", args.id, desc))
            }

            "remove" => {
                let len_before = task_list.tasks.len();
                // Remove the task and all its (direct or transitive)
                // subtasks. We use `is_subtask_of` to avoid the bug where
                // `t.id.starts_with("1.")` matches "1", "10", "11", "100"
                // — every task whose digits start with "1" would be
                // swept away, not just the actual descendants.
                task_list
                    .tasks
                    .retain(|t| t.id != args.id && !is_subtask_of(&args.id, &t.id));
                if task_list.tasks.len() < len_before {
                    task_list.save(&session).await;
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

#[cfg(test)]
mod tests {
    use super::*;

    // ---- is_subtask_of ----
    //
    // This is the predicate that decides what `remove "1"` actually
    // sweeps away. The bug it fixes: `t.id.starts_with("1.")` would
    // also match "10", "11", "100" — i.e. every task whose digits
    // happen to start with "1". The tests below pin down the correct,
    // strict definition: a subtask must have parent as a *whole-prefix*
    // delimited by a dot, with only digits and dots in the remainder.

    #[test]
    fn subtask_of_direct_child() {
        assert!(is_subtask_of("1", "1.1"));
        assert!(is_subtask_of("1", "1.2"));
        assert!(is_subtask_of("1", "1.99"));
    }

    #[test]
    fn subtask_of_grandchild() {
        assert!(is_subtask_of("1", "1.1.1"));
        assert!(is_subtask_of("1.1", "1.1.2"));
        assert!(is_subtask_of("1.1.1", "1.1.1.99"));
    }

    #[test]
    fn subtask_of_rejects_unrelated_prefix() {
        // The bug: "10" / "11" / "100" all start with "1", but they
        // are not subtasks of "1" — they are top-level tasks whose
        // numeric id happens to begin with the same digit.
        assert!(!is_subtask_of("1", "10"));
        assert!(!is_subtask_of("1", "11"));
        assert!(!is_subtask_of("1", "100"));
        assert!(!is_subtask_of("1", "1x"));
    }

    #[test]
    fn subtask_of_rejects_self() {
        assert!(!is_subtask_of("1", "1"));
        assert!(!is_subtask_of("1.1", "1.1"));
    }

    #[test]
    fn subtask_of_rejects_siblings_and_ancestors() {
        // "1.1" is not a subtask of "1.10".
        assert!(!is_subtask_of("1.10", "1.1"));
        // "1.1.1" is not a subtask of "1.1.10".
        assert!(!is_subtask_of("1.1.10", "1.1.1"));
    }

    // ---- next_child_id ----
    //
    // The companion bug: `t.id.starts_with("1.")` would also pick up
    // "10" and "11" when computing the next child under "1", so
    // `add` would generate "1.12" instead of "1.2" if there were
    // ever top-level tasks "10" / "11" in the list. The unit test
    // below asserts the fixed ordering.

    fn tl_with(ids: &[&str]) -> TaskList {
        let mut tl = TaskList::default();
        for (i, id) in ids.iter().enumerate() {
            tl.tasks.push(Task {
                id: (*id).to_string(),
                description: format!("d{i}"),
                done: false,
                parent_id: None,
            });
        }
        // next_top_id only matters for top-level ids; set it high enough
        // to never trigger.
        tl.next_top_id = 1000;
        tl
    }

    #[test]
    fn next_child_id_ignores_unrelated_numeric_prefix() {
        // The top-level "10" must NOT be counted as a child of "1".
        let tl = tl_with(&["10", "11"]);
        assert_eq!(tl.next_child_id("1"), "1.1");
    }

    #[test]
    fn next_child_id_picks_max_direct_child() {
        let tl = tl_with(&["1.1", "1.2", "1.3"]);
        assert_eq!(tl.next_child_id("1"), "1.4");
    }

    #[test]
    fn next_child_id_ignores_grandchildren() {
        // "1.1.1" is a grandchild of "1", not a direct child, so the
        // next direct child under "1" should be "1.1".
        let tl = tl_with(&["1.1.1"]);
        assert_eq!(tl.next_child_id("1"), "1.1");
    }

    #[test]
    fn next_child_id_increments_correctly_under_subtask() {
        let tl = tl_with(&["1.1.1", "1.1.2"]);
        assert_eq!(tl.next_child_id("1.1"), "1.1.3");
    }

    // ---- render ----
    //
    // Sanity-check the display path: top-level comes first, subtasks
    // are indented, done status uses the expected emoji.

    #[test]
    fn render_orders_by_id_and_indents() {
        let mut tl = TaskList::default();
        tl.tasks.push(Task {
            id: "1".into(),
            description: "first".into(),
            done: true,
            parent_id: None,
        });
        tl.tasks.push(Task {
            id: "1.1".into(),
            description: "sub".into(),
            done: false,
            parent_id: Some("1".into()),
        });
        let lines = tl.render();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("T1"), "got: {}", lines[0]);
        assert!(lines[0].contains("✅"), "done should render as ✅");
        assert!(lines[1].contains("  ⬜ T1.1"), "subtask should be indented");
    }
}
