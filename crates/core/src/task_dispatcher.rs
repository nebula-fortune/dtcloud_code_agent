//! Task Dispatcher + Watcher: inotify-based cross-process task coordination.
//!
//! - `TaskDispatcher`: singleton that watches `~/.dtcode-task-queue/tasks/` for
//!   new task files and forks `dtcode task-run --task-id <uuid>` on each.
//! - `TaskWatcher`: watches `~/.dtcode-task-queue/inbox/<parent-task-id>/` for
//!   completion/error/blocked event files and yields them through an async channel.

use crate::task_registry;
use notify::{Event as NotifyEvent, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::sync::mpsc;
use tracing::{error, info, warn};

const TASKS_DIR: &str = "tasks";
const INBOX_DIR: &str = "inbox";

/// 任务队列根目录。生产路径 `~/.dtcode-task-queue`；HOME/USERPROFILE 不可
/// 解析时**返回错误**而不是回落共享 `/tmp`——队列文件含父会话上下文与
/// 任务指令，共享临时目录是跨用户信息泄露面（15.2a 加固：去掉 /tmp 兜底）。
fn base_dir() -> std::io::Result<PathBuf> {
    // cfg(test) 与 not(test) 互斥编译，二者恰好一个是块尾表达式。
    #[cfg(test)]
    {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        Ok(ROOT
            .get_or_init(|| {
                tempfile::TempDir::new()
                    .expect("create test task queue root")
                    .keep()
            })
            .clone())
    }
    #[cfg(not(test))]
    {
        // 用 util::home_dir（$HOME 优先，Windows 回退 %USERPROFILE%）——
        // std::env::home_dir() 已废弃且各平台行为有坑。
        crate::util::home_dir()
            .map(|h| h.join(".dtcode-task-queue"))
            .ok_or_else(|| std::io::Error::other("HOME/USERPROFILE not set; task queue disabled"))
    }
}

/// Get the path to the tasks directory.
pub fn get_tasks_dir() -> std::io::Result<PathBuf> {
    base_dir().map(|b| b.join(TASKS_DIR))
}

/// 取消标记路径：`task-run cancel <id>` 写入该文件，运行中的 task-run
/// 轮询到即自行取消（D-01 §3 取消通道的文件形态）。
pub fn cancel_marker_path(task_id: &str) -> std::io::Result<PathBuf> {
    get_tasks_dir().map(|d| d.join(format!("{task_id}.cancel")))
}

/// 确保目录存在；Unix 上收紧到 0700（任务 payload 含父会话上下文）。
fn ensure_dir(path: &Path) {
    if std::fs::create_dir_all(path).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
        }
    }
}

fn get_self_exe() -> String {
    std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "dtcode".to_string())
}

fn is_new_file_event(event: &NotifyEvent) -> bool {
    matches!(event.kind, notify::EventKind::Create(_))
}

/// task_id 合法性校验：生成侧（`subagent.rs`）一律 `Uuid::new_v4()`，
/// 消费侧必须强校验——tasks/ 目录由 inotify 监听，**任何本机进程**落一个
/// `*.json` 文件即触发 fork `dtcode task-run --task-id <文件名>`。不校验时：
/// 以 `-` 开头的文件名会被解释为选项（argv 注入），`..` 类名称会拼出
/// 越界路径。只放行 UUID 形态（8-4-4-4-12 hex）。
fn is_valid_task_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// inbox 目录名片消毒：`parent_id` 来自任务 JSON 的 `parent_id` 字段，
/// 同样不可信。只保留 `[A-Za-z0-9_-]`，其余字符（含 `/`、`..`、`\`）
/// 一律替换为 `_`，杜绝目录穿越。空串回退 `_root`。
fn sanitize_inbox_name(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "_root".to_string()
    } else {
        cleaned
    }
}

/// inbox 事件文件的候选事件：Create 或 Modify。只认 Create 会漏掉
/// Windows 的 rename（`write_event_atomic` 的 temp+rename 在
/// ReadDirectoryChangesW 上报 Modify(Rename) 而非 Create）；
/// path 级 `.json` 过滤与去重由调用方负责。
fn is_inbox_candidate_event(event: &NotifyEvent) -> bool {
    matches!(
        event.kind,
        notify::EventKind::Create(_) | notify::EventKind::Modify(_)
    )
}

fn read_event_file(path: &Path) -> Option<String> {
    let content = std::fs::read_to_string(path).ok()?;
    // 空/半截内容（写方未完成时的竞态读取）：跳过，等写方原子 rename 后
    // 的下一个事件。返回 None 让 watcher 不发送空事件。
    if content.trim().is_empty() {
        None
    } else {
        Some(content)
    }
}

/// 事件 task_id 过滤：解析失败的内容丢弃（不转发垃圾）；
/// `expected_task_id` 为 None 时不过滤（仅测试用）。
fn passes_filter(content: &str, expected_task_id: Option<&str>) -> bool {
    let Some(expected) = expected_task_id else {
        return true;
    };
    crate::task_payload::parse_event(content)
        .is_some_and(|event| crate::task_payload::event_matches(expected, None, &event))
}

/// 事件/任务文件原子写：写 temp（0600）后 rename，保证 Create 事件触发时
/// 内容已完整可见，且同机其他用户不可读（15.2a：0700 目录 + 0600 文件）。
pub fn write_event_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(content.as_bytes())?;
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, path)
}

/// TaskDispatcher: singleton inotify watcher on tasks/ directory,
/// forks `dtcode task-run --task-id <uuid>` on new task files.
pub struct TaskDispatcher {
    base_dir: PathBuf,
}

impl TaskDispatcher {
    fn new_inner() -> Result<Self, Box<dyn std::error::Error>> {
        let base_dir = base_dir()?;
        ensure_dir(&base_dir.join(TASKS_DIR));
        Ok(Self { base_dir })
    }

    /// Start the dispatcher — spawns a blocking thread that watches for new task files.
    /// Must be called once per process. Safe to call multiple times (idempotent).
    pub fn start(self) {
        let tasks_path = self.base_dir.join(TASKS_DIR);
        std::thread::spawn(move || {
            let (tx, rx) = std::sync::mpsc::sync_channel::<NotifyEvent>(64);
            let tx_clone = tx.clone();

            let mut watcher = match notify::recommended_watcher(move |res| {
                if let Ok(e) = res {
                    let _ = tx_clone.send(e);
                }
            }) {
                Ok(w) => w,
                Err(e) => {
                    error!("Failed to create watcher: {e}");
                    return;
                }
            };

            if let Err(e) = watcher.watch(&tasks_path, RecursiveMode::NonRecursive) {
                error!("Failed to watch tasks dir {:?}: {e}", tasks_path);
                return;
            }

            while let Ok(event) = rx.recv() {
                if !is_new_file_event(&event) {
                    continue;
                }
                for path in event.paths {
                    handle_task_file(&path);
                }
            }
        });
    }
}

fn report_spawn_error(task_id: &str, parent_task_id: &str, reason: &str) {
    let Ok(base) = base_dir() else {
        warn!("Task queue unavailable (no HOME); cannot report spawn error for {task_id}");
        return;
    };
    let inbox_dir = base
        .join(INBOX_DIR)
        .join(sanitize_inbox_name(parent_task_id));
    ensure_dir(&inbox_dir);
    // v2 事件信封（nonce 未知时为 null——spawn 失败发生在 nonce 消费之前）。
    let event = crate::task_payload::error_event(task_id, parent_task_id, None, reason);
    let event_path = inbox_dir.join(format!("error-{task_id}.json"));
    // 原子写（temp + rename）：watcher 在 Create 事件即读文件，非原子
    // fs::write 会让它读到空/半截内容（Windows 上尤为明显）。
    if let Err(e) = write_event_atomic(&event_path, &event.to_string()) {
        warn!("Failed to write task error event {:?}: {e}", event_path);
    }
}

fn handle_spawn_failure(task_id: &str, parent_task_id: &str, reason: String) {
    error!("Failed to spawn task-runner for {task_id}: {reason}");
    report_spawn_error(task_id, parent_task_id, &reason);
    if let Ok(conn) = task_registry::init_registry() {
        if let Err(e) = task_registry::update_status(&conn, task_id, "error") {
            warn!("Failed to mark task error: {e}");
        }
    }
}

fn handle_task_file(path: &Path) {
    let filename = match path.file_name().and_then(|s| s.to_str()) {
        Some(s) => s,
        None => return,
    };
    if !filename.ends_with(".json") {
        return;
    }
    let task_id = filename.trim_end_matches(".json").to_string();
    // 安全闸：tasks/ 由 inotify 监听，任何本机进程落文件即触发 fork。
    // 非 UUID 形态的文件名一律拒绝（argv 注入 / 路径穿越面）。
    if !is_valid_task_id(&task_id) {
        warn!("Rejected task file with non-UUID task_id: {filename:?}");
        return;
    }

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

    let status = task
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("pending");
    if status != "pending" {
        return;
    }
    let parent_task_id = task
        .get("parent_id")
        .and_then(|value| value.as_str())
        .unwrap_or("root")
        .to_string();
    // parent_id 来自任务 JSON 内容，不可信：消毒后再用于 inbox 路径。
    let parent_task_id = sanitize_inbox_name(&parent_task_id);

    // Atomically claim the task: a single `UPDATE ... WHERE status='pending'`
    // guarantees only one worker (across processes / duplicate inotify events)
    // can flip `pending` → `running`. Replaces the old check-then-update race
    // where two processes both read `pending` and double-fork `task-run`.
    let claimed = match task_registry::init_registry() {
        Ok(conn) => match task_registry::claim_task(&conn, &task_id) {
            Ok(claimed) => claimed,
            Err(e) => {
                warn!("Failed to claim task {task_id}: {e}");
                return;
            }
        },
        Err(e) => {
            warn!("Failed to open registry: {e}");
            return;
        }
    };

    if !claimed {
        // Already claimed/running/terminal by another worker — do not spawn.
        return;
    }

    // Fork task-runner process
    spawn_runner_detached(&task_id, &parent_task_id);
}

/// 直接 fork `dtcode task-run` runner（15.2b：跨进程后台路径与 dispatcher
/// watcher 共用）。调用方必须已通过 registry claim 拿到执行权——claim 互斥
/// 是「本函数 + watcher」两个 fork 源不双跑的唯一保证。失败时写父 inbox
/// error 事件并置 registry error，返回 false。
pub fn spawn_runner_detached(task_id: &str, parent_task_id: &str) -> bool {
    let exe = get_self_exe();
    info!("Forking task-runner for task {task_id}: {exe} task-run --task-id {task_id}");
    let mut cmd = Command::new(&exe);
    cmd.arg("task-run").arg("--task-id").arg(task_id);
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::sleep(std::time::Duration::from_millis(50));
            match child.try_wait() {
                Ok(Some(status)) if !status.success() => {
                    handle_spawn_failure(
                        task_id,
                        parent_task_id,
                        format!("task-runner exited immediately with status {status}"),
                    );
                    false
                }
                Ok(Some(_)) => true,
                Ok(None) => {
                    // Runner is detached and long-lived; reap it on a helper
                    // thread so it never becomes a zombie when it exits.
                    std::thread::spawn(move || {
                        let _ = child.wait();
                    });
                    true
                }
                Err(e) => {
                    handle_spawn_failure(task_id, parent_task_id, e.to_string());
                    false
                }
            }
        }
        Err(e) => {
            handle_spawn_failure(task_id, parent_task_id, e.to_string());
            false
        }
    }
}

// Lazy singleton: first call to ensure_dispatcher_started() creates and starts the dispatcher.
static DISPATCHER_INIT: std::sync::LazyLock<std::sync::Mutex<Option<()>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Ensure the TaskDispatcher singleton is started.
/// Safe to call multiple times — only the first call starts the watcher.
pub fn ensure_dispatcher_started() {
    let mut guard = DISPATCHER_INIT.lock().unwrap_or_else(|e| e.into_inner());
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

/// TaskWatcher: inotify watcher on inbox/`parent-task-id`/ directory,
/// yields done/error/blocked/cancelled events through an async channel.
///
/// `expected_task_id`：同一 inbox 目录可能并发多个子任务（同一父会话
/// 扇出），按事件 payload 的 `task_id` 过滤，只放行本任务的事件——
/// 不过滤时任务 A 会把任务 B 的 done 当成自己的结果（串台）。
pub struct TaskWatcher {
    event_rx: mpsc::UnboundedReceiver<String>,
}

impl TaskWatcher {
    pub fn new(
        parent_task_id: &str,
        expected_task_id: Option<&str>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let base = base_dir()?;
        // parent_task_id 消毒后再拼路径：调用方传入的值可能源自不可信
        // 任务 JSON 的 parent_id 字段，杜绝目录穿越。
        let inbox_path = base
            .join(INBOX_DIR)
            .join(sanitize_inbox_name(parent_task_id));
        ensure_dir(&inbox_path);
        // 过滤参数转 owned：要 move 进 spawn_blocking 闭包（'static）。
        let expected_task_id = expected_task_id.map(str::to_string);

        let (tx, rx) = mpsc::unbounded_channel();
        let (notify_tx, notify_rx) = std::sync::mpsc::sync_channel::<NotifyEvent>(64);
        let notify_tx_clone = notify_tx.clone();

        let mut watcher = notify::recommended_watcher(move |res| {
            if let Ok(e) = res {
                let _ = notify_tx_clone.send(e);
            }
        })
        .map_err(|e| format!("Failed to create watcher: {e}"))?;

        watcher
            .watch(&inbox_path, RecursiveMode::NonRecursive)
            .map_err(|e| format!("Failed to watch inbox dir: {e}"))?;

        // The watcher MUST move into the blocking task: dropping it here
        // unregisters the inotify watch, so `poll_event` would never receive
        // an event and cross-process subagents would wait out the timeout.
        tokio::task::spawn_blocking(move || {
            let _watcher = watcher; // keep alive for the lifetime of this loop
                                    // recv_timeout + is_closed：`TaskWatcher`（即 event_rx）被 drop 后
                                    // 本线程必须在有限时间内退出——tokio runtime drop 会等待 blocking
                                    // 线程池，死循环会挂死测试进程，且每个用完的 watcher 都泄漏一个
                                    // 永久阻塞的线程。
            let mut seen: std::collections::HashSet<std::path::PathBuf> =
                std::collections::HashSet::new();

            // 初始扫描（在 watch 注册之后）：修复「发布→注册」竞态——
            // task 文件落盘后 runner 可能先于 watcher 注册写完事件，
            // 只靠 inotify 会永久漏掉这条终态事件。
            if let Ok(entries) = std::fs::read_dir(&inbox_path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) == Some("json")
                        && seen.insert(path.clone())
                    {
                        if let Some(content) = read_event_file(&path) {
                            if passes_filter(&content, expected_task_id.as_deref()) {
                                let _ = tx.send(content);
                            }
                        }
                    }
                }
            }

            loop {
                match notify_rx.recv_timeout(std::time::Duration::from_millis(500)) {
                    Ok(event) => {
                        if !is_inbox_candidate_event(&event) {
                            continue;
                        }
                        for path in event.paths {
                            // 只认 .json 终态文件：原子写的 .json.tmp 中间态
                            // 不是事件；写入未完成时读侧的空内容跳过兜底。
                            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                                continue;
                            }
                            // 去重：同一文件 Create+Modify 会各来一次事件，
                            // inbox 事件是写一次语义，只送首个成功读取。
                            if !seen.insert(path.clone()) {
                                continue;
                            }
                            if let Some(content) = read_event_file(&path) {
                                if passes_filter(&content, expected_task_id.as_deref()) {
                                    let _ = tx.send(content);
                                }
                            }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        if tx.is_closed() {
                            break;
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_uuid_task_ids_accepted() {
        assert!(is_valid_task_id("550e8400-e29b-41d4-a716-446655440000"));
        // subagent.rs 生成侧用 Uuid::new_v4().to_string()（带连字符小写 hex）。
        let generated = uuid::Uuid::new_v4().to_string();
        assert!(is_valid_task_id(&generated));
    }

    #[test]
    fn hostile_task_ids_rejected() {
        // argv 注入面：以 - 开头的文件名会被解释为选项。
        assert!(!is_valid_task_id("--foo"));
        assert!(!is_valid_task_id("-help"));
        // 路径穿越面。
        assert!(!is_valid_task_id(".."));
        assert!(!is_valid_task_id("../../etc/passwd"));
        // 普通非 UUID 名称。
        assert!(!is_valid_task_id("evil"));
        assert!(!is_valid_task_id(""));
    }

    #[test]
    fn sanitize_inbox_name_blocks_traversal() {
        assert_eq!(sanitize_inbox_name("../../etc"), "______etc");
        assert_eq!(sanitize_inbox_name("a/b\\c"), "a_b_c");
        assert_eq!(sanitize_inbox_name(""), "_root");
        // 合法字符原样保留（UUID 形态不受影响）。
        let id = "550e8400-e29b-41d4-a716-446655440000";
        assert_eq!(sanitize_inbox_name(id), id);
    }

    /// Regression: the inotify watcher must stay alive after `TaskWatcher::new`
    /// returns — dropping it unregisters the watch and `poll_event` would
    /// never receive an event (cross-process subagents hung until timeout).
    #[tokio::test]
    async fn watcher_receives_event_after_new_returns() {
        let parent_id = format!(
            "test-watcher-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let mut watcher = TaskWatcher::new(&parent_id, None).expect("create watcher");

        // Let the watch register, then drop an event file into the inbox.
        // Windows ReadDirectoryChangesW 注册在测试进程高并行负载下可能远
        // 慢于 200ms（写早了 Create 事件就丢），放宽到 1s。
        tokio::time::sleep(std::time::Duration::from_millis(1000)).await;
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        let event_path = inbox.join("done-abc.json");
        // 原子写（与生产写入方一致）：Create 事件触发时内容必已完整，
        // 避免 watcher 读到空/半截文件后丢事件。
        write_event_atomic(&event_path, r#"{"type":"done","task_id":"abc"}"#).unwrap();

        let event = watcher
            .poll_event(std::time::Duration::from_secs(5))
            .await
            .expect("watcher must receive the file-create event");
        assert!(event.contains("\"done\""), "unexpected event: {event}");

        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.2a：同一 inbox 里其他任务的事件必须被 task_id 过滤掉——
    /// 并发扇出时任务 A 不能把任务 B 的 done 当成自己的结果。
    #[tokio::test]
    async fn watcher_filters_events_by_task_id() {
        let parent_id = format!(
            "test-filter-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        std::fs::create_dir_all(&inbox).unwrap();
        // 其他任务的 done 事件先落盘（在 watcher 注册之前）。
        write_event_atomic(
            &inbox.join("done-11111111-1111-4111-8111-111111111111.json"),
            r#"{"type":"done","task_id":"11111111-1111-4111-8111-111111111111"}"#,
        )
        .unwrap();

        let mut watcher =
            TaskWatcher::new(&parent_id, Some("22222222-2222-4222-8222-222222222222"))
                .expect("create watcher");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;

        // 本任务的 done 事件后到。
        write_event_atomic(
            &inbox.join("done-22222222-2222-4222-8222-222222222222.json"),
            r#"{"type":"done","task_id":"22222222-2222-4222-8222-222222222222"}"#,
        )
        .unwrap();

        let event = watcher
            .poll_event(std::time::Duration::from_secs(5))
            .await
            .expect("own task event must arrive");
        assert!(event.contains("22222222"), "got wrong task event: {event}");

        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.2a：注册 watch 前已存在的终态事件必须被初始扫描捞回来——
    /// runner 先于 watcher 写完事件是真实时序，漏掉就是 30 分钟假等。
    #[tokio::test]
    async fn watcher_initial_scan_picks_up_preexisting_event() {
        let parent_id = format!(
            "test-scan-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        std::fs::create_dir_all(&inbox).unwrap();
        // 事件在 watcher 创建之前就存在。
        write_event_atomic(
            &inbox.join("done-abc.json"),
            r#"{"type":"done","task_id":"abc"}"#,
        )
        .unwrap();

        let mut watcher = TaskWatcher::new(&parent_id, None).expect("create watcher");
        let event = watcher
            .poll_event(std::time::Duration::from_secs(5))
            .await
            .expect("pre-existing event must be picked up by initial scan");
        assert!(event.contains("\"done\""), "unexpected event: {event}");

        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.4 回归：同一父会话 3 个并发子任务，各自的 watcher 只收到自己的
    /// done 事件（task_id 过滤在并发扇出下的完整闭环——15.3b 三端可见的
    /// 数据正确性前提）。
    #[tokio::test]
    async fn three_concurrent_tasks_events_do_not_cross_talk() {
        let parent_id = format!(
            "test-3conc-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        std::fs::create_dir_all(&inbox).unwrap();
        let ids = [
            "11111111-1111-4111-8111-111111111111",
            "22222222-2222-4222-8222-222222222222",
            "33333333-3333-4333-8333-333333333333",
        ];
        // 三个 watcher 先注册（同真实 spawn 顺序：watcher 先于事件）。
        let mut watchers = Vec::new();
        for id in ids {
            watchers.push(TaskWatcher::new(&parent_id, Some(id)).expect("watcher"));
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        // 乱序写三个终态事件。
        for (idx, id) in ids.iter().enumerate().rev() {
            write_event_atomic(
                &inbox.join(format!("done-{id}.json")),
                &format!(r#"{{"type":"done","task_id":"{id}","seq":{idx}}}"#),
            )
            .unwrap();
        }
        for (idx, mut watcher) in watchers.into_iter().enumerate() {
            let expected = ids[idx];
            let event = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                watcher.poll_event(std::time::Duration::from_secs(5)),
            )
            .await
            .expect("own event within 5s")
            .expect("event present");
            assert!(
                event.contains(expected),
                "watcher {idx} must only see its own task: {event}"
            );
        }
        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.4 回归：快速任务——事件先于 watcher 注册落盘 + 注册后两条
    /// 相继到达，初始扫描 + inotify 合起来必须三条全收到（不丢事件）。
    #[tokio::test]
    async fn fast_task_events_are_not_lost_across_registration() {
        let parent_id = format!(
            "test-fast-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        std::fs::create_dir_all(&inbox).unwrap();
        // 注册前先落一条（快速任务：runner 先于 watcher 完成）。
        write_event_atomic(
            &inbox.join("done-11111111-1111-4111-8111-111111111111.json"),
            r#"{"type":"done","task_id":"11111111-1111-4111-8111-111111111111"}"#,
        )
        .unwrap();
        let mut watcher = TaskWatcher::new(&parent_id, None).expect("watcher");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        write_event_atomic(
            &inbox.join("done-22222222-2222-4222-8222-222222222222.json"),
            r#"{"type":"done","task_id":"22222222-2222-4222-8222-222222222222"}"#,
        )
        .unwrap();
        write_event_atomic(
            &inbox.join("cancelled-33333333-3333-4333-8333-333333333333.json"),
            r#"{"type":"cancelled","task_id":"33333333-3333-4333-8333-333333333333"}"#,
        )
        .unwrap();
        let mut seen = Vec::new();
        for _ in 0..3 {
            let event = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                watcher.poll_event(std::time::Duration::from_secs(5)),
            )
            .await
            .expect("event within 5s")
            .expect("event present");
            seen.push(event);
        }
        assert!(
            seen.iter().any(|e| e.contains("11111111")),
            "初始扫描捞回注册前事件: {seen:?}"
        );
        assert!(
            seen.iter().any(|e| e.contains("22222222")),
            "inotify 收注册后事件: {seen:?}"
        );
        assert!(
            seen.iter().any(|e| e.contains("cancelled")),
            "cancelled 事件不丢: {seen:?}"
        );
        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.4 回归：取消标记（.cancel 非 .json）与终态事件并存——watcher
    /// 只认 .json，标记不产生假事件、不阻塞真实终态。
    #[tokio::test]
    async fn cancel_marker_does_not_pollute_inbox_events() {
        let parent_id = format!(
            "test-mark-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let inbox = base_dir()
            .expect("base dir")
            .join(INBOX_DIR)
            .join(&parent_id);
        std::fs::create_dir_all(&inbox).unwrap();
        let mut watcher = TaskWatcher::new(&parent_id, None).expect("watcher");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        // 取消标记先写（15.2a 语义：取消竞态中 runner 仍会写终态）。
        write_event_atomic(&inbox.join("abc.cancel"), "cancelled").unwrap();
        write_event_atomic(
            &inbox.join("done-abc.json"),
            r#"{"type":"done","task_id":"abc"}"#,
        )
        .unwrap();
        let event = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            watcher.poll_event(std::time::Duration::from_secs(5)),
        )
        .await
        .expect("done within 5s")
        .expect("done present");
        assert!(event.contains("\"done\""), "got: {event}");
        // 没有第二条事件（标记未混入）。
        let extra = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            watcher.poll_event(std::time::Duration::from_millis(500)),
        )
        .await;
        if let Ok(Some(payload)) = extra {
            panic!("cancel marker must not yield an event; got: {payload}");
        }
        let _ = std::fs::remove_dir_all(&inbox);
    }

    /// 15.2a：事件/任务文件 0600、目录 0700（Unix）。
    #[cfg(unix)]
    #[test]
    fn atomic_write_sets_owner_only_mode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("evt.json");
        write_event_atomic(&path, "{}").unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "event file must be 0600");
    }
}
