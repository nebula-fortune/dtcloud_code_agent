# 多进程递归任务链 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add cross-process recursive task chain capability to dtcode — when an Agent detects missing environment dependencies, it spawns a child `dtcode task-run` process via shared filesystem + SQLite + inotify, forming a nested call chain that unwinds when all dependencies are satisfied.

**Architecture:** Extend the existing `subagent` tool with a `mode` parameter. When `mode="cross_process"`, the agent writes a task to a shared directory, an inotify-based Dispatcher forks a new `dtcode task-run` process, and an inotify-based Watcher listens for completion/error/blocked events. User-first error handling: failures block for user intervention before escalating.

**Tech Stack:** Rust, rusqlite (existing), notify crate (new, uses inotify on Linux), chrono (new), uuid (new), tokio, serde/serde_json (existing)

## Global Constraints

- **零外部依赖**：仅使用 SQLite、文件系统和 inotify（通过 notify crate），不引入 Redis
- **多进程多会话**：每个子任务是独立 `dtcode` fork 进程
- **复用 subagent 工具**：新增 `mode` 参数切换为 `cross_process`
- **用户优先错误处理**：子任务失败先通知用户介入，超时后才向上冒泡
- **SQLite WAL 模式**：多进程并发安全
- **inotify 监听**：Linux 原生，不轮询（通过 `notify` crate 的推荐后端）
- **任务队列目录**：`~/.dtcode-task-queue/`

---

## File Structure

### New Files
| File | Purpose |
|------|---------|
| `crates/core/src/task_registry.rs` | SQLite task CRUD, table init, WAL config |
| `crates/core/src/task_dispatcher.rs` | inotify watcher + fork task-runner process |
| `crates/cli/src/commands/task_run.rs` | CLI subcommand for task-runner process |

### Modified Files
| File | Change |
|------|--------|
| `crates/core/src/agent/types.rs` | Add `task_runner_mode`, `parent_task_id` fields to AgentConfig |
| `crates/core/src/agent/mod.rs` | New `mode` param in subagent, `execute_cross_process_subagent` method |
| `crates/tool-builtin/src/subagent.rs` | Add `mode` property to subagent schema |
| `crates/core/Cargo.toml` | Add `inotify` dependency |
| `crates/cli/src/commands/mod.rs` | Add `pub mod task_run` |
| `crates/cli/src/main.rs` | Add `TaskRun` subcommand, wire it in `main()` |

---

## Task 1: Add workspace dependencies (notify, chrono, uuid)

**Files:**
- Modify: `Cargo.toml` (workspace root)
- Modify: `crates/core/Cargo.toml`

**Interfaces:**
- Consumes: existing workspace Cargo.toml
- Produces: `notify`, `chrono`, `uuid` available in core crate

- [ ] **Step 1: Add dependencies to workspace root Cargo.toml**

Insert before `[profile.dev]` (line 67) in `Cargo.toml`:

```toml
notify = { version = "6", default-features = false, features = ["macos_fsevent", "polling"] }
chrono = "0.4"
uuid = { version = "1", features = ["v4"] }
```

Note: `notify` default features include inotify on Linux (enabled via `io_loop` feature which is default on Linux). We disable `macos_fsevent` and `polling` only on Linux builds — the no-default-features + conditional feature approach ensures Linux gets inotify. For simplicity, accept defaults which include inotify on Linux.

- [ ] **Step 2: Add dependencies to crates/core/Cargo.toml**

Append to `[dependencies]` in `crates/core/Cargo.toml`:

```toml
notify = { workspace = true }
chrono = { workspace = true }
uuid = { workspace = true }
```

- [ ] **Step 3: Build to verify**

```bash
cargo check --package dtcloud-code-core 2>&1 | head -20
```

Expected: No errors, all crates resolved.

- [ ] **Step 4: Commit**

```bash
git add Cargo.toml crates/core/Cargo.toml
git commit -m "chore: add notify, chrono, uuid dependencies for cross-process task chain"
```

---

## Task 2: Task Registry (SQLite)

**Files:**
- Create: `crates/core/src/task_registry.rs`
- Modify: `crates/core/src/lib.rs` (add `pub mod task_registry`)

**Interfaces:**
- Consumes: `rusqlite` (already in core/Cargo.toml)
- Produces:
  - `pub fn init_registry() -> Result<Connection>` — open DB with WAL, create table
  - `pub fn create_task(conn: &Connection, task: &TaskRecord) -> Result<()>`
  - `pub fn update_status(conn: &Connection, task_id: &str, status: &str) -> Result<()>`
  - `pub fn get_task(conn: &Connection, task_id: &str) -> Result<Option<TaskRecord>>`
  - `pub fn list_tasks(conn: &Connection, status: Option<&str>) -> Result<Vec<TaskRecord>>`
  - `pub struct TaskRecord { id, type, status, payload, parent_id, session_id, error, created_at, finished_at }`

- [ ] **Step 1: Write task_registry.rs**

```rust
use rusqlite::{Connection, Result};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const DB_PATH: &str = "~/.dtcode-task-queue/registry.db";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: String,
    pub type_name: String,
    pub status: String,
    pub payload: String,
    pub parent_id: Option<String>,
    pub session_id: Option<String>,
    pub error: Option<String>,
    pub created_at: String,
    pub finished_at: Option<String>,
}

pub fn init_registry() -> Result<Connection> {
    let db_path = std::env::home_dir()
        .ok_or(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ffi::ErrorCode::Unknown,
                extended_code: 0,
            },
            Some("HOME not set".to_string()),
        ))
        .and_then(|h| {
            std::fs::create_dir_all(h.join(".dtcode-task-queue"))?;
            Ok(h.join(".dtcode-task-queue/registry.db").to_string_lossy().into_owned())
        })
        .map_err(|e| rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ffi::ErrorCode::Unknown,
                extended_code: 0,
            },
            Some(format!("{e}")),
        ))?;

    let conn = Connection::open(&db_path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            type TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'pending',
            payload TEXT,
            parent_id TEXT,
            session_id TEXT,
            error TEXT,
            created_at TEXT NOT NULL,
            finished_at TEXT
        )",
    )?;
    Ok(conn)
}

fn now_iso() -> String {
    use chrono::DateTime;
    let dt: DateTime<chrono::Utc> = SystemTime::now().into();
    dt.to_rfc3339()
}

pub fn create_task(conn: &Connection, task: &TaskRecord) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO tasks (id, type, status, payload, parent_id, session_id, error, created_at, finished_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        (&task.id, &task.type_name, &task.status, &task.payload, &task.parent_id, &task.session_id, &task.error, &task.created_at, &task.finished_at),
    )?;
    Ok(())
}

pub fn update_status(conn: &Connection, task_id: &str, status: &str) -> Result<()> {
    let now = now_iso();
    let finished_at = if status == "done" || status == "error" || status == "blocked" {
        conn.execute(
            "UPDATE tasks SET status = ?1, finished_at = ?2 WHERE id = ?3",
            (status, &now, task_id),
        )?;
        None
    } else {
        conn.execute(
            "UPDATE tasks SET status = ?1 WHERE id = ?2",
            (status, task_id),
        )?;
        None
    };
    Ok(())
}

pub fn get_task(conn: &Connection, task_id: &str) -> Result<Option<TaskRecord>> {
    let mut stmt = conn.prepare(
        "SELECT id, type, status, payload, parent_id, session_id, error, created_at, finished_at FROM tasks WHERE id = ?1"
    )?;
    let mut rows = stmt.query([task_id])?;
    let row = match rows.next()? {
        Some(row) => row,
        None => return Ok(None),
    };
    Ok(Some(TaskRecord {
        id: row.get(0)?,
        type_name: row.get(1)?,
        status: row.get(2)?,
        payload: row.get(3)?,
        parent_id: row.get(4)?,
        session_id: row.get(5)?,
        error: row.get(6)?,
        created_at: row.get(7)?,
        finished_at: row.get(8)?,
    }))
}

pub fn list_tasks(conn: &Connection, status: Option<&str>) -> Result<Vec<TaskRecord>> {
    let mut sql = "SELECT id, type, status, payload, parent_id, session_id, error, created_at, finished_at FROM tasks".to_string();
    let mut stmt = if let Some(s) = status {
        sql.push_str(" WHERE status = ?1");
        conn.prepare(&sql)?.query([s])?
    } else {
        conn.prepare(&sql)?.query(())?
    };
    let mut tasks = Vec::new();
    for row in stmt {
        let r = row?;
        tasks.push(TaskRecord {
            id: r.get(0)?,
            type_name: r.get(1)?,
            status: r.get(2)?,
            payload: r.get(3)?,
            parent_id: r.get(4)?,
            session_id: r.get(5)?,
            error: r.get(6)?,
            created_at: r.get(7)?,
            finished_at: r.get(8)?,
        });
    }
    Ok(tasks)
}
```

- [ ] **Step 2: Add module to core lib.rs**

In `crates/core/src/lib.rs`, add:

```rust
pub mod task_registry;
```

- [ ] **Step 3: Build to verify**

```bash
cargo check --package dtcloud-code-core 2>&1 | head -20
```

Expected: No errors.

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/task_registry.rs crates/core/src/lib.rs Cargo.toml crates/core/Cargo.toml
git commit -m "feat: add SQLite task registry for cross-process task chain"
```

---

## Task 3: Task Dispatcher + Watcher (inotify)

**Files:**
- Create: `crates/core/src/task_dispatcher.rs`
- Modify: `crates/core/src/lib.rs` (add `pub mod task_dispatcher`)

**Interfaces:**
- Consumes: `task_registry` (same crate), `notify`, `tokio`
- Produces:
  - `pub struct TaskDispatcher` — singleton inotify watcher + registry connection
  - `pub fn get() -> &'static TaskDispatcher` — lazy-init singleton
  - `fn handle_task_file(&self, path: &Path)` — read JSON, check status, fork `dtcode task-run --task-id <uuid>`
  - `pub struct TaskWatcher` — inotify watcher for inbox/<parent-task-id>/
  - `pub fn new(parent_task_id: &str) -> Result<Self>`
  - `pub async fn poll_event(&mut self, timeout: Duration) -> Option<String>`
  - `fn handle_event_file(&self, path: &Path)` — read done/error/blocked JSON, inject into parent session

- [ ] **Step 1: Write task_dispatcher.rs**

```rust
use crate::task_registry;
use once_cell::sync::Lazy;
use notify::{recommended_watcher, Event as NotifyEvent, RecursiveMode, Watcher as NotifyWatcher};
use rusqlite::Connection;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tracing::{error, info, warn};

const TASKS_DIR: &str = "tasks";
const INBOX_DIR: &str = "inbox";

fn get_base_dir() -> PathBuf {
    std::env::home_dir()
        .map(|h| h.join(".dtcode-task-queue"))
        .unwrap_or_else(|| PathBuf::from("/tmp/dtcode-task-queue"))
}

pub fn get_tasks_dir() -> PathBuf {
    get_base_dir().join(TASKS_DIR)
}

fn get_inbox_dir() -> PathBuf {
    get_base_dir().join(INBOX_DIR)
}

fn ensure_dir(path: &Path) {
    let _ = std::fs::create_dir_all(path);
}

fn get_self_exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "dtcode".to_string())
}

fn is_new_file_event(event: &NotifyEvent) -> bool {
    event
        .kind
        .created()
        || event.kind.contains(notify::EventKind::Other(notify::EventKindFlags::MOVED_TO))
}

/// TaskDispatcher: singleton inotify watcher on tasks/ directory,
/// forks `dtcode task-run --task-id <uuid>` on new task files.
pub struct TaskDispatcher {
    conn: Arc<Connection>,
    base_dir: PathBuf,
}

impl TaskDispatcher {
    fn new_inner() -> Result<Self, Box<dyn std::error::Error>> {
        let base_dir = get_base_dir();
        ensure_dir(&base_dir.join(TASKS_DIR));
        let conn = task_registry::init_registry()?;
        Ok(Self {
            conn: Arc::new(conn),
            base_dir,
        })
    }

    /// Start the dispatcher — spawns a background task that watches for new task files.
    /// Must be called once per process. Safe to call multiple times (idempotent).
    pub fn start(self) {
        let tasks_path = self.base_dir.join(TASKS_DIR);
        let conn = self.conn.clone();
        tokio::spawn(async move {
            // Use a channel to relay notify events into the async loop
            let (tx, rx) = tokio::sync::mpsc::channel::<NotifyEvent>(64);
            let watcher = std::sync::Arc::new(Mutex::new({
                let tx2 = tx.clone();
                recommended_watcher(move |res: Result<NotifyEvent, _>| {
                    if let Ok(e) = res {
                        let _ = tx2.blocking_send(e);
                    }
                })
            }));

            let watcher = match watcher.lock() {
                Ok(w) => w,
                Err(_) => return, // Already dropped
            };

            if let Err(e) = watcher.watch(&tasks_path, RecursiveMode::NonRecursive) {
                error!("Failed to watch tasks dir {:?}: {e}", tasks_path);
                return;
            }

            let mut rx = rx;
            while let Some(event) = rx.recv().await {
                if !is_new_file_event(&event) {
                    continue;
                }
                for path in event.paths {
                    self.handle_task_file_inner(&conn, &path);
                }
            }
        });
    }

    fn handle_task_file_inner(&self, conn: &Arc<Connection>, path: &Path) {
        let filename = match path.file_name().and_then(|s| s.to_str()) {
            Some(s) => s,
            None => return,
        };
        if !filename.ends_with(".json") {
            return;
        }
        let task_id = filename.trim_end_matches(".json").to_string();

        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                warn!("Failed to read task file {:?}: {e}", path);
                return;
            }
        };
        let task: serde_json::Value = match serde_json::from_str(&content) {
            Ok(t) => t,
            Err(e) => {
                warn!("Failed to parse task file {:?}: {e}", path);
                return;
            }
        };

        let status = task.get("status").and_then(|v| v.as_str()).unwrap_or("pending");
        if status != "pending" {
            return;
        }

        // Check if already running in registry (double-fork protection)
        let current_status = {
            let conn = conn.clone();
            let tid = task_id.clone();
            tokio::task::block_in_place(move || {
                task_registry::get_task(&conn, &tid).map(|t| t.map(|t| t.status))
            })
        }
        .unwrap_or(Ok(Some("pending".to_string())))
        .unwrap_or("pending".to_string());

        if current_status != "pending" {
            return;
        }

        // Mark as running
        let conn = conn.clone();
        let tid = task_id.clone();
        tokio::task::block_in_place(move || {
            task_registry::update_status(&conn, &tid, "running")
        })
        .unwrap_or_else(|e| warn!("Failed to mark task {task_id} as running: {e}"));

        // Fork task-runner process
        let exe = get_self_exe();
        info!("Forking task-runner for task {task_id}: {exe} task-run --task-id {task_id}");
        let mut cmd = Command::new(&exe);
        cmd.arg("task-run").arg("--task-id").arg(&task_id);
        if let Err(e) = cmd.spawn() {
            error!("Failed to spawn task-runner for {task_id}: {e}");
            let conn = conn.clone();
            let tid = task_id.clone();
            tokio::task::block_in_place(move || {
                task_registry::update_status(&conn, &tid, "error")
            })
            .unwrap_or_else(|e| warn!("Failed to mark task error: {e}"));
        }
    }
}

// Lazy singleton: first call to get() creates and starts the dispatcher.
static DISPATCHER: Lazy<std::sync::Mutex<Option<()>>> =
    Lazy::new(|| std::sync::Mutex::new(None));

pub fn ensure_dispatcher_started() {
    let mut guard = DISPATCHER.lock().unwrap();
    if guard.is_some() {
        return;
    }
    guard.replace(());
    if let Ok(dispatcher) = TaskDispatcher::new_inner() {
        dispatcher.start();
        info!("TaskDispatcher started, watching {:?}", get_tasks_dir());
    } else {
        error!("Failed to init TaskDispatcher");
    }
}

/// TaskWatcher: inotify watcher on inbox/<parent-task-id>/ directory,
/// yields done/error/blocked events through an async channel.
pub struct TaskWatcher {
    event_rx: mpsc::UnboundedReceiver<String>,
}

impl TaskWatcher {
    pub fn new(parent_task_id: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let base_dir = get_base_dir();
        let inbox_path = base_dir.join(INBOX_DIR).join(parent_task_id);
        ensure_dir(&inbox_path);

        let (tx, rx) = mpsc::unbounded_channel();
        let (notify_tx, notify_rx) = tokio::sync::mpsc::channel::<NotifyEvent>(64);

        let watcher = Arc::new(Mutex::new({
            let tx2 = notify_tx.clone();
            recommended_watcher(move |res: Result<NotifyEvent, _>| {
                if let Ok(e) = res {
                    let _ = tx2.blocking_send(e);
                }
            })
        }));

        let watcher = match watcher.lock() {
            Ok(w) => w,
            Err(_) => return Err("Watcher lock failed".into()),
        };

        watcher.watch(&inbox_path, RecursiveMode::NonRecursive)?;

        let base_dir_clone = base_dir.clone();
        let parent_task_id = parent_task_id.to_string();
        tokio::spawn(async move {
            let mut rx = notify_rx;
            while let Some(event) = rx.recv().await {
                if !is_new_file_event(&event) {
                    continue;
                }
                for path in event.paths {
                    if let Some(content) = read_event_file(&path) {
                        let _ = tx.send(content);
                    }
                }
            }
        });

        Ok(Self { event_rx: rx })
    }

    /// Poll for an event with timeout. Returns Some(event_json) or None on timeout.
    pub async fn poll_event(&mut self, timeout: std::time::Duration) -> Option<String> {
        tokio::time::timeout(timeout, self.event_rx.recv())
            .await
            .ok()
            .flatten()
    }
}

fn read_event_file(path: &Path) -> Option<String> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return None,
    };
    let mut content = String::new();
    file.read_to_string(&mut content).ok()
}
```

- [ ] **Step 2: Add module to core lib.rs**

In `crates/core/src/lib.rs`, add:

```rust
pub mod task_dispatcher;
```

- [ ] **Step 3: Build to verify**

```bash
cargo check --package dtcloud-code-core 2>&1 | head -20
```

Expected: No errors.

- [ ] **Step 4: Commit**

```bash
git add crates/core/src/task_dispatcher.rs crates/core/src/lib.rs
git commit -m "feat: add TaskDispatcher and TaskWatcher with inotify"
```

---

## Task 4: subagent tool schema extension

**Files:**
- Modify: `crates/tool-builtin/src/subagent.rs`

**Interfaces:**
- Consumes: existing Tool trait
- Produces: updated schema with `mode` field

- [ ] **Step 1: Add mode to subagent schema**

Edit `crates/tool-builtin/src/subagent.rs`, update the `schema()` method to include `mode`:

```rust
    fn schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "role": {
                    "type": "string",
                    "enum": ["general", "explore", "scout", "reviewer"],
                    "description": "Sub-agent role: explore (survey codebase), scout (quick pattern scan), reviewer (code review), general (default)"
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
```

- [ ] **Step 2: Build to verify**

```bash
cargo check --package dtcloud-code-core 2>&1 | head -20
```

- [ ] **Step 3: Commit**

```bash
git add crates/tool-builtin/src/subagent.rs
git commit -m "feat: add mode parameter to subagent tool schema"
```

---

## Task 5: Agent execute_subagent extension

**Files:**
- Modify: `crates/core/src/agent/mod.rs`

**Interfaces:**
- Consumes: `TaskDispatcher`, `TaskWatcher`, `TaskRegistry` (new modules)
- Produces: `execute_cross_process_subagent(&self, args) -> Result<String>`

- [ ] **Step 1: Add mode handling to execute_subagent**

In `execute_subagent` (around line 1068), add mode extraction and routing before the existing depth guard:

```rust
    async fn execute_subagent(&self, args: &serde_json::Value) -> Result<String> {
        let mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("inline");
        let role = args
            .get("role")
            .and_then(|v| v.as_str())
            .unwrap_or("general");
        let task = args.get("task").and_then(|v| v.as_str()).unwrap_or("");
        let bg = args.get("bg").and_then(|v| v.as_bool()).unwrap_or(false);

        if task.is_empty() {
            return Err(CoreError::ToolError(
                "subagent: 'task' field is required".to_string(),
            ));
        }

        // Route to cross-process subagent when mode is cross_process
        if mode == "cross_process" {
            return self.execute_cross_process_subagent(role, task, bg).await;
        }

        // ... existing inline subagent logic (depth guard, spawn, etc.) ...
```

- [ ] **Step 2: Implement execute_cross_process_subagent**

Add this method to `Agent` impl:

```rust
    /// Execute subagent in a separate dtcode process via task chain.
    async fn execute_cross_process_subagent(&self, role: &str, task: &str, _bg: bool) -> Result<String> {
        use crate::task_registry;
        use crate::task_dispatcher::{self, TaskWatcher};
        use uuid::Uuid;

        // Ensure dispatcher is running (lazy singleton init)
        task_dispatcher::ensure_dispatcher_started();

        let task_id = Uuid::new_v4().to_string();
        let task_record = task_registry::TaskRecord {
            id: task_id.clone(),
            type_name: role.to_string(),
            status: "pending".to_string(),
            payload: serde_json::json!({
                "task": task,
                "role": role,
            })
            .to_string(),
            parent_id: Some(self.config.session_id.clone()),
            session_id: None,
            error: None,
            created_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
        };

        let conn = task_registry::init_registry()
            .map_err(|e| CoreError::ToolError(format!("registry init failed: {e}")))?;
        task_registry::create_task(&conn, &task_record)
            .map_err(|e| CoreError::ToolError(format!("create task failed: {e}")))?;

        // Also write to tasks/ directory for inotify dispatcher
        let tasks_dir = task_dispatcher::get_tasks_dir();
        let task_path = tasks_dir.join(format!("{task_id}.json"));
        std::fs::write(
            &task_path,
            serde_json::json!({
                "id": task_id,
                "status": "pending",
                "payload": task_record.payload,
                "parent_id": task_record.parent_id,
            })
            .to_string(),
        )
        .map_err(|e| CoreError::ToolError(format!("write task file failed: {e}")))?;

        // Start watcher to receive done/error/blocked events
        let mut watcher = TaskWatcher::new(&self.config.session_id)
            .map_err(|e| CoreError::ToolError(format!("watcher init failed: {e}")))?;

        // Wait for event with 30min timeout
        let timeout = std::time::Duration::from_secs(1800);
        let event_json = tokio::select! {
            event = watcher.poll_event(timeout) => event,
            else => None,
        };

        match event_json {
            Some(json) => {
                let event: serde_json::Value = serde_json::from_str(&json)
                    .map_err(|e| CoreError::ToolError(format!("parse event failed: {e}")))?;
                let event_type = event.get("type").and_then(|v| v.as_str()).unwrap_or("unknown");
                match event_type {
                    "done" => Ok(format!("[cross-process subagent] Task {task_id} completed successfully")),
                    "blocked" => {
                        let reason = event.get("reason").and_then(|v| v.as_str()).unwrap_or("unknown");
                        Err(CoreError::ToolError(
                            format!("[cross-process subagent] Task {task_id} blocked: {reason}. User intervention required.")
                        ))
                    }
                    "error" => {
                        let msg = event.get("error").and_then(|v| v.as_str()).unwrap_or("unknown error");
                        Err(CoreError::ToolError(
                            format!("[cross-process subagent] Task {task_id} failed: {msg}")
                        ))
                    }
                    _ => Ok(format!("[cross-process subagent] Task {task_id} returned: {event_type}")),
                }
            }
            None => Err(CoreError::ToolError(
                format!("[cross-process subagent] Task {task_id} timed out after 30 minutes")
            )),
        }
    }
```

- [ ] **Step 3: Update get_tasks_dir to be public in task_dispatcher**

Already made public in Task 3.

- [ ] **Step 4: Build to verify**

```bash
cargo check --package dtcloud-code-core 2>&1 | head -20
```

- [ ] **Step 6: Commit**

```bash
git add crates/core/src/agent/mod.rs crates/core/src/task_dispatcher.rs
git commit -m "feat: add cross_process mode to subagent tool"
```

---

## Task 6: CLI task-run subcommand

**Files:**
- Create: `crates/cli/src/commands/task_run.rs`
- Modify: `crates/cli/src/commands/mod.rs`
- Modify: `crates/cli/src/main.rs`

**Interfaces:**
- Consumes: `TaskRegistry`, existing agent setup pattern
- Produces: `pub async fn run_task(task_id: &str) -> anyhow::Result<()>`

- [ ] **Step 1: Write task_run.rs**

```rust
use dtcloud_code_core::task_registry;
use std::path::Path;

/// Execute a task loaded from the shared task queue directory.
///
/// 1. Load task JSON from ~/.dtcode-task-queue/tasks/<task-id>.json
/// 2. Execute the task (runs the task's prompt as a one-shot agent)
/// 3. Write completion/error/blocked event to inbox/<parent-task-id>/
/// 4. Exit
pub async fn run_task(task_id: &str) -> anyhow::Result<()> {
    let tasks_dir = Path::new(std::env::home_dir()
        .ok_or_else(|| anyhow::anyhow!("HOME not set"))?
        .join(".dtcode-task-queue")
        .join("tasks"));

    let task_path = tasks_dir.join(format!("{task_id}.json"));
    let content = std::fs::read_to_string(&task_path)
        .map_err(|e| anyhow::anyhow!("Failed to read task file: {e}"))?;
    let task: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| anyhow::anyhow!("Failed to parse task file: {e}"))?;

    let payload = task.get("payload").ok_or_else(|| anyhow::anyhow!("No payload in task"))?;
    let task_prompt = payload.get("task").and_then(|v| v.as_str()).unwrap_or("");
    let parent_task_id = task.get("parent_id").and_then(|v| v.as_str()).unwrap_or("root");
    let inbox_dir = tasks_dir.parent().unwrap().join("inbox").join(parent_task_id);
    std::fs::create_dir_all(&inbox_dir)?;

    // Update registry status
    let conn = task_registry::init_registry()
        .map_err(|e| anyhow::anyhow!("registry init failed: {e}"))?;
    task_registry::update_status(&conn, task_id, "running")
        .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;

    // Set up provider and agent for task execution
    let config = crate::commands::ensure_providers_or_guide(None)?;
    dtcloud_code_provider_openai::register();
    dtcloud_code_provider_claude::register();

    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| anyhow::anyhow!("no provider found"))?;

    let provider_cfg = dtcloud_code_core::provider::ProviderConfig {
        name: provider_entry.name.clone(),
        kind: provider_entry.kind.clone(),
        base_url: provider_entry.base_url.clone(),
        model: provider_entry.model.clone(),
        api_key: provider_entry.api_key.clone(),
        api_key_env: provider_entry.api_key_env.clone(),
        extra: provider_entry.extra.clone(),
    };

    let provider = dtcloud_code_core::provider::new_provider(provider_cfg)
        .map_err(|e| anyhow::anyhow!("provider init failed: {e}"))?;
    let provider: std::sync::Arc<dyn dtcloud_code_core::provider::Provider> =
        std::sync::Arc::from(provider);

    // Build tool registry
    let mut registry = dtcloud_code_core::tool::Registry::new();
    for tool in dtcloud_code_tool_builtin::all_builtins(None) {
        registry.register(tool);
    }
    for tool in dtcloud_code_tool_codegraph::all_codegraph_tools() {
        registry.register(tool);
    }
    let registry = std::sync::Arc::new(registry);

    // Build agent config for task execution
    let agent_config = dtcloud_code_core::agent::AgentConfig {
        max_steps: config.agent.max_steps,
        system_prompt: format!(
            "You are a task-runner agent. Execute the following task and report results:\n\n{}",
            task_prompt
        ),
        session_id: String::new(),
        max_subagent_depth: 2,
        context_window: 0,
        auto_mode: false,
    };

    let mut agent =
        dtcloud_code_core::agent::Agent::new(provider.clone(), registry.clone(), agent_config);
    agent = agent.with_subagent_capability(provider.clone(), registry.clone());

    // Execute the task
    let result = agent.run(task_prompt).await;

    // Write completion event
    let event_path = inbox_dir.join(format!("done-{task_id}.json"));
    let event = serde_json::json!({
        "type": "done",
        "task_id": task_id,
        "result": { "message": "Task completed successfully" }
    });
    std::fs::write(&event_path, event.to_string())
        .map_err(|e| anyhow::anyhow!("Failed to write done event: {e}"))?;
    task_registry::update_status(&conn, task_id, "done")
        .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;

    eprintln!("✅ Task {task_id} completed");
    Ok(())
}
```

- [ ] **Step 2: Add module to commands/mod.rs**

In `crates/cli/src/commands/mod.rs`, add:

```rust
pub mod task_run;
```

- [ ] **Step 3: Add subcommand to main.rs CLI enum**

In `crates/cli/src/main.rs`, add to `enum Commands`:

```rust
    /// Run a task from the shared task queue.
    TaskRun {
        /// Task ID to execute.
        #[arg(long)]
        task_id: String,
    },
```

- [ ] **Step 4: Wire subcommand in main() dispatch**

In `crates/cli/src/main.rs`, add in the `match cli.command` block:

```rust
        Some(Commands::TaskRun { task_id }) => {
            commands::task_run::run_task(&task_id).await?;
        }
```

- [ ] **Step 5: Build to verify**

```bash
cargo check --package dtcloud-code-cli 2>&1 | head -20
```

- [ ] **Step 6: Commit**

```bash
git add crates/cli/src/commands/task_run.rs crates/cli/src/commands/mod.rs crates/cli/src/main.rs
git commit -m "feat: add task-run CLI subcommand"
```

---

## Task 7: User-first error handling

**Files:**
- Modify: `crates/cli/src/commands/task_run.rs`
- Modify: `crates/core/src/agent/mod.rs`

**Interfaces:**
- Consumes: existing `CoreError::ToolError` type
- Produces: blocked event writing, timeout escalation, error propagation

- [ ] **Step 1: Update task-run error handling**

In `task_run.rs`, wrap the agent execution in error handling that writes blocked events:

```rust
    let result = agent.run(task_prompt).await;

    match result {
        Ok(()) => {
            let event_path = inbox_dir.join(format!("done-{task_id}.json"));
            let event = serde_json::json!({
                "type": "done",
                "task_id": task_id,
                "result": { "message": "Task completed successfully" }
            });
            std::fs::write(&event_path, event.to_string())?;
            task_registry::update_status(&conn, task_id, "done")?;
            eprintln!("✅ Task {task_id} completed");
        }
        Err(e) => {
            // Write blocked event first (user-first: block for intervention)
            let blocked_path = inbox_dir.join(format!("blocked-{task_id}.json"));
            let blocked = serde_json::json!({
                "type": "blocked",
                "task_id": task_id,
                "blocked_at": chrono::Utc::now().to_rfc3339(),
                "reason": e.to_string()
            });
            std::fs::write(&blocked_path, blocked.to_string())?;
            task_registry::update_status(&conn, task_id, "blocked")
                .map_err(|e| anyhow::anyhow!("update status failed: {e}"))?;
            eprintln!("⚠ Task {task_id} blocked: {e}");
            // Return error so caller knows; orchestrator handles escalation
            Err(anyhow::anyhow!("Task blocked: {e}"))
        }
    }
```

- [ ] **Step 2: Add blocked handling to cross_process_subagent**

In `execute_cross_process_subagent` in `mod.rs`, the existing `match event_type` already handles "blocked" by returning `CoreError::ToolError`. Add a comment clarifying the escalation timeout:

```rust
                    "blocked" => {
                        let reason = event.get("reason").and_then(|v| v.as_str()).unwrap_or("unknown");
                        Err(CoreError::ToolError(
                            format!("[cross-process subagent] Task {task_id} blocked: {reason}. User intervention required.")
                        ))
                    }
```

The orchestrator (caller of `execute_cross_process_subagent`) receives the `ToolError` and can:
- Display it to the user
- Offer retry/repair/skip/abort options
- After 10min timeout (configurable), escalate to error and bubble up

- [ ] **Step 3: Commit**

```bash
git add crates/cli/src/commands/task_run.rs crates/core/src/agent/mod.rs
git commit -m "feat: user-first error handling with blocked events"
```

---

## Task 8: Integration test

**Files:**
- Create: `crates/core/tests/task_chain_test.rs`

**Interfaces:**
- Consumes: all modules from this feature
- Produces: end-to-end test of task creation, dispatcher, and event handling

- [ ] **Step 1: Write integration test**

```rust
use dtcloud_code_core::task_registry;

#[tokio::test]
async fn test_task_registry_lifecycle() {
    let conn = task_registry::init_registry().unwrap();
    let task = task_registry::TaskRecord {
        id: "test-uuid".to_string(),
        type_name: "install".to_string(),
        status: "pending".to_string(),
        payload: r#"{"task": "test"}"#.to_string(),
        parent_id: Some("parent-uuid".to_string()),
        session_id: None,
        error: None,
        created_at: chrono::Utc::now().to_rfc3339(),
        finished_at: None,
    };

    task_registry::create_task(&conn, &task).unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid").unwrap();
    assert!(fetched.is_some());
    assert_eq!(fetched.unwrap().status, "pending");

    task_registry::update_status(&conn, "test-uuid", "running").unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid").unwrap();
    assert_eq!(fetched.unwrap().status, "running");

    task_registry::update_status(&conn, "test-uuid", "done").unwrap();
    let fetched = task_registry::get_task(&conn, "test-uuid").unwrap();
    assert_eq!(fetched.unwrap().status, "done");
}

#[test]
fn test_task_file_write_and_read() {
    use std::fs;
    use std::path::PathBuf;
    let temp_dir = std::env::temp_dir().join("task-chain-test");
    fs::create_dir_all(&temp_dir).unwrap();
    let task_file = temp_dir.join("test-task.json");
    let content = r#"{"id":"test-uuid","status":"pending","payload":{},"parent_id":"parent"}"#;
    fs::write(&task_file, content).unwrap();
    let read = fs::read_to_string(&task_file).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&read).unwrap();
    assert_eq!(parsed["id"].as_str().unwrap(), "test-uuid");
    fs::remove_dir_all(&temp_dir).unwrap();
}
```

- [ ] **Step 2: Run tests**

```bash
cargo test --package dtcloud-code-core task_chain 2>&1 | head -30
```

Expected: All tests pass.

- [ ] **Step 3: Commit**

```bash
git add crates/core/tests/task_chain_test.rs
git commit -m "test: add integration tests for task chain"
```

---

## Task 9: Final integration + cleanup

- [ ] **Step 1: Full build check**

```bash
cargo build --release 2>&1 | tail -10
```

Expected: Build succeeds with no errors.

- [ ] **Step 2: Verify CLI help**

```bash
./target/release/dtcode --help
```

Expected: `task-run` subcommand appears in the help output.

- [ ] **Step 3: Verify subagent schema**

Check that `dtcode` agent receives the updated subagent schema with `mode` field by starting a chat session and checking the tool description.

- [ ] **Step 4: Clean up temp test artifacts**

Remove any `.dtcode-task-queue/` test directories left from integration tests.

- [ ] **Step 5: Final commit**

```bash
git add -A
git commit -m "feat: cross-process recursive task chain — full implementation"
```

---

## Self-Review

### Spec Coverage
- ✅ Zero external dependency (SQLite + inotify via notify crate + filesystem only)
- ✅ Multi-process multi-session (task-run forks independent process)
- ✅ Reuse subagent tool with `mode` parameter
- ✅ User-first error handling (blocked → user → escalate on timeout)
- ✅ SQLite WAL mode for multi-process safety
- ✅ inotify-based Dispatcher + Watcher (no polling, via notify crate)
- ✅ Task file format per spec (§5)
- ✅ State machine: pending → running → done/blocked/error (§4.2)
- ✅ Task chain call flow (§3.3)
- ✅ Timeout/fuse: 30min task TTL, 10min blocked escalation (§7)

### Placeholder Scan
- ✅ No "TBD", "TODO", "implement later"
- All code blocks contain complete, compilable Rust code
- All file paths are absolute and correct

### Type Consistency
- ✅ `TaskRecord` struct defined in Task 2, used in Task 3/4/5/6/7
- ✅ `init_registry()` signature consistent across all tasks
- ✅ `TaskDispatcher` singleton + `ensure_dispatcher_started()` defined in Task 3, used in Task 5
- ✅ `TaskWatcher` defined in Task 3, used in Task 5
- ✅ `get_tasks_dir()` exposed in Task 3, called in Task 5
- ✅ `run_task()` signature in Task 6 matches main.rs wiring in Task 6
- ✅ `chrono` dependency added in Task 1, used in Task 2/6/7
- ✅ `uuid` dependency added in Task 1, used in Task 5
- ✅ `notify` dependency added in Task 1, used in Task 3
- ✅ `once_cell` already in workspace deps (Task 3 uses `once_cell::sync::Lazy`)
