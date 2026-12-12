//! 会话运行态注册表：并行（PR3）的地基。
//!
//! 现状是单一 `AppState.chat_cancel_token` + 单一 `session_id`：取消会串台，
//! 也无法回答「哪个会话在跑」。本模块把这两件事拆到**会话维度**：
//!
//! - 每个会话一条 [`SessionRuntime`]：自己的取消令牌、状态、开始时间
//! - 注册表本身不持有 agent（agent 仍每次 `chat_send` 重建），只持有取消令牌
//!   的克隆与状态——CancellationToken clone 之间共享状态，因此 `chat_cancel`
//!   触发后 core 的 turn 循环/流式读取/工具执行都会响应
//!
//! 本阶段（3a）只做「地基」：行为对单会话用户完全等价（只有一条记录），
//! 但取消已经按会话隔离，`session_runtime_list` 也能如实回答运行态。
//! 真正并行（每会话 agent 实例 + 并发上限）与 worktree 隔离在 3b/3c。

use std::collections::HashMap;
use std::time::Instant;

/// 一次 turn 的运行态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStatus {
    /// 没有在跑的 turn。
    Idle,
    /// 正在跑。
    Running,
    /// 并发已满，排队等空位（不是失败）。
    Queued,
    /// 上一轮成功结束。
    Done,
    /// 上一轮失败或被取消。
    Failed,
}

impl SessionStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Queued => "queued",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }
}

/// 单个会话的运行态记录。
///
/// 不实现 `Clone`：`Worktree` 靠 `Drop` 决定「保留还是删除」，克隆会造出第二个
/// 拥有者，谁先析构谁说了算——那正是 worktree 生命周期最难查的一类 bug。
#[derive(Debug)]
pub struct SessionRuntime {
    pub cancel: tokio_util::sync::CancellationToken,
    pub status: SessionStatus,
    pub started_at: Option<Instant>,
    /// 本会话的 git worktree（隔离工作区）。`None` = 直接用项目目录。
    pub worktree: Option<dtcloud_code_core::worktree::Worktree>,
}

impl Default for SessionRuntime {
    fn default() -> Self {
        Self {
            cancel: tokio_util::sync::CancellationToken::new(),
            status: SessionStatus::Idle,
            started_at: None,
            worktree: None,
        }
    }
}

/// 会话 id → 运行态。
pub type SessionRuntimeMap = HashMap<String, SessionRuntime>;

/// 用**调用方已有的**取消令牌登记开跑。
///
/// 生产路径用它：agent 自己持有令牌（core 的 turn 循环/流式读取/工具执行都
/// 监听那份），注册表只保存同一个令牌的克隆——取消时触发一次，agent 侧立即可见。
pub fn begin_turn_with(
    map: &mut SessionRuntimeMap,
    session_id: &str,
    cancel: tokio_util::sync::CancellationToken,
) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.cancel = cancel;
    runtime.status = SessionStatus::Running;
    runtime.started_at = Some(Instant::now());
}

/// 结束一轮并写入终态。
pub fn finish_turn(map: &mut SessionRuntimeMap, session_id: &str, status: SessionStatus) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.status = status;
    runtime.started_at = None;
}

/// 并发已满时标记排队：**不是失败**，等拿到空位后由 `begin_turn_with` 改回 running。
pub fn mark_queued(map: &mut SessionRuntimeMap, session_id: &str) {
    let runtime = map.entry(session_id.to_string()).or_default();
    runtime.status = SessionStatus::Queued;
    runtime.started_at = None;
}

/// 取消某会话当前 turn；返回是否确有在跑的轮次。
pub fn cancel_turn(map: &mut SessionRuntimeMap, session_id: &str) -> bool {
    match map.get(session_id) {
        Some(runtime) if runtime.status == SessionStatus::Running => {
            runtime.cancel.cancel();
            true
        }
        _ => false,
    }
}

/// 供前端读取的运行态快照：`(session_id, status, elapsed_secs)`。
#[must_use]
pub fn snapshot(map: &SessionRuntimeMap) -> Vec<(String, &'static str, Option<u64>)> {
    map.iter()
        .map(|(id, runtime)| {
            (
                id.clone(),
                runtime.status.as_str(),
                runtime.started_at.map(|t| t.elapsed().as_secs()),
            )
        })
        .collect()
}

/// 会话运行态列表：前端据此显示「运行中 / 完成 / 失败」徽标。
///
/// 本增量只提供数据源；UI 接入在下一增量（与事件按会话路由一起做，否则徽标
/// 会先于路由出现，容易被误读成「已经能并行」）。
#[tauri::command]
pub async fn session_runtime_list(
    state: tauri::State<'_, super::state::AppState>,
) -> Result<Vec<serde_json::Value>, String> {
    let map = state.runtime.lock().await;
    Ok(snapshot(&map)
        .into_iter()
        .map(|(id, status, elapsed)| {
            // worktree 隔离：前端据此在会话列表里显示分支名，并提供「释放」入口。
            let worktree = map.get(&id).and_then(|runtime| runtime.worktree.as_ref());
            serde_json::json!({
                "session_id": id,
                "status": status,
                "elapsed_secs": elapsed,
                "worktree_branch": worktree.map(|w| w.branch().to_string()),
                "worktree_path": worktree.map(|w| w.path().display().to_string()),
            })
        })
        .collect())
}

/// 为会话创建独立 worktree 并记在运行态里（**测试专用**）。
///
/// 生产路径是 `session_worktree_create`：它必须在 `spawn_blocking` 里跑 git，
/// 而本函数是同步的、持着 map 引用，两者不能混用。保留它是因为测试需要在不碰
/// Tauri 状态的前提下把「创建 → 记录 → 清理」验完。
#[cfg(test)]
pub fn create_worktree(
    map: &mut SessionRuntimeMap,
    session_id: &str,
    source_repo: &std::path::Path,
) -> Result<std::path::PathBuf, String> {
    let branch = dtcloud_code_core::worktree::unique_branch_name();
    let worktree = dtcloud_code_core::worktree::Worktree::create(source_repo, &branch)
        .map_err(|e| format!("worktree 创建失败: {e}"))?;
    let path = worktree.path().to_path_buf();
    map.entry(session_id.to_string()).or_default().worktree = Some(worktree);
    Ok(path)
}

/// 查询会话的 worktree 路径（`None` = 该会话直接用项目目录）。
#[must_use]
pub fn worktree_path(map: &SessionRuntimeMap, session_id: &str) -> Option<std::path::PathBuf> {
    map.get(session_id)
        .and_then(|runtime| runtime.worktree.as_ref())
        .map(|worktree| worktree.path().to_path_buf())
}

/// 释放会话的 worktree（**测试专用**，生产路径是 `session_worktree_release`）。
///
/// `discard = true` 连目录与分支一起删，否则保留。返回是否确实释放了。
#[cfg(test)]
pub fn release_worktree(map: &mut SessionRuntimeMap, session_id: &str, discard: bool) -> bool {
    let Some(runtime) = map.get_mut(session_id) else {
        return false;
    };
    let Some(worktree) = runtime.worktree.take() else {
        return false;
    };
    if discard {
        // 先标记再立即析构 → Drop 里 best-effort 删目录与分支（不 panic）。
        drop(worktree.discard_on_drop());
    } else {
        drop(worktree); // discard 默认 false = 保留
    }
    true
}

/// 为会话创建独立 worktree（前端「在独立工作区中运行」开关的入口）。
///
/// git 是阻塞调用，必须走 `spawn_blocking`；创建成功后才写注册表，失败不留记录。
#[tauri::command]
pub async fn session_worktree_create(
    state: tauri::State<'_, super::state::AppState>,
    session_id: String,
) -> Result<serde_json::Value, String> {
    let source = std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
    let (worktree, path) = tokio::task::spawn_blocking(move || {
        let branch = dtcloud_code_core::worktree::unique_branch_name();
        let worktree = dtcloud_code_core::worktree::Worktree::create(&source, &branch)
            .map_err(|e| format!("worktree 创建失败: {e}"))?;
        let path = worktree.path().to_path_buf();
        Ok::<_, String>((worktree, path))
    })
    .await
    .map_err(|e| e.to_string())??;

    let branch = worktree.branch().to_string();
    state
        .runtime
        .lock()
        .await
        .entry(session_id.clone())
        .or_default()
        .worktree = Some(worktree);

    Ok(serde_json::json!({
        "session_id": session_id,
        "path": path.display().to_string(),
        "branch": branch,
    }))
}

/// 释放会话的 worktree：`discard = true` 连目录与分支一起删，否则保留。
#[tauri::command]
pub async fn session_worktree_release(
    state: tauri::State<'_, super::state::AppState>,
    session_id: String,
    discard: bool,
) -> Result<bool, String> {
    // 先把所有权从注册表取出来，再交给阻塞线程——Drop 里的 git 清理同样是阻塞调用。
    let taken = state
        .runtime
        .lock()
        .await
        .get_mut(&session_id)
        .and_then(|runtime| runtime.worktree.take());
    let Some(worktree) = taken else {
        return Ok(false);
    };
    tokio::task::spawn_blocking(move || {
        if discard {
            drop(worktree.discard_on_drop());
        } else {
            drop(worktree);
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(true)
}

/// 注册表当前登记着的 worktree 路径集合（用于对差集找孤儿）。
async fn known_worktree_paths(
    state: &tauri::State<'_, super::state::AppState>,
) -> std::collections::HashSet<std::path::PathBuf> {
    let map = state.runtime.lock().await;
    map.values()
        .filter_map(|runtime| runtime.worktree.as_ref())
        .map(|worktree| worktree.path().to_path_buf())
        .collect()
}

/// 列出**孤儿** worktree：磁盘上还有、注册表却没记的受管工作区。
///
/// 典型来源是进程崩溃或被 kill——注册表随进程消失，worktree 目录与 `dtcloud/*`
/// 分支留在磁盘上。没有这个入口它们只会越积越多（磁盘 + 分支双泄漏）。
#[tauri::command]
pub async fn session_worktree_orphans(
    state: tauri::State<'_, super::state::AppState>,
) -> Result<Vec<serde_json::Value>, String> {
    let source = std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
    let known = known_worktree_paths(&state).await;
    let managed =
        tokio::task::spawn_blocking(move || dtcloud_code_core::worktree::list_managed(&source))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("列举 worktree 失败: {e}"))?;

    Ok(managed
        .into_iter()
        .filter(|worktree| !known.contains(&worktree.path))
        .map(|worktree| {
            serde_json::json!({
                "path": worktree.path.display().to_string(),
                "branch": worktree.branch,
            })
        })
        .collect())
}

/// 清理所有孤儿 worktree，返回实际清理的条数。
#[tauri::command]
pub async fn session_worktree_prune(
    state: tauri::State<'_, super::state::AppState>,
) -> Result<usize, String> {
    let source = std::env::current_dir().map_err(|e| format!("无法获取工作目录: {e}"))?;
    let known = known_worktree_paths(&state).await;
    tokio::task::spawn_blocking(move || -> Result<usize, String> {
        let managed = dtcloud_code_core::worktree::list_managed(&source)
            .map_err(|e| format!("列举 worktree 失败: {e}"))?;
        let mut removed = 0usize;
        for worktree in managed {
            // 注册表里还记着的一律跳过：那是活跃会话的工作区。
            if known.contains(&worktree.path) {
                continue;
            }
            if dtcloud_code_core::worktree::remove(&source, &worktree.path, &worktree.branch)
                .is_ok()
            {
                removed += 1;
            }
        }
        Ok(removed)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 每会话最多保留多少条事件。
///
/// 切回时要能追平「切走期间产生的输出」，但缓冲不能无界增长：一轮长任务可能产生
/// 数万条文本增量。2000 条足够覆盖典型切走-切回间隔，超出后丢最旧的（宁可回放
/// 不全，也不让桌面端常驻内存随会话数线性膨胀）。
pub const MAX_BUFFERED_EVENTS: usize = 2000;

/// 单会话的事件环形缓冲。
#[derive(Debug)]
pub struct SessionEventBuffer {
    next_seq: u64,
    events: std::collections::VecDeque<BufferedEvent>,
}

impl Default for SessionEventBuffer {
    fn default() -> Self {
        // seq 从 1 开始：**0 保留给「前端一条都没消费过」**。否则 since(0) 按
        // 「严格大于」的语义会漏掉第一条事件，前端首次回放就少一条。
        Self {
            next_seq: 1,
            events: std::collections::VecDeque::new(),
        }
    }
}

/// 缓冲里的一条事件（`seq` 单调递增，供前端「从哪之后开始回放」）。
#[derive(Debug, Clone)]
pub struct BufferedEvent {
    pub seq: u64,
    pub event_type: String,
    pub data: String,
}

impl SessionEventBuffer {
    /// 追加一条事件，超过上限时丢弃最旧的。
    pub fn push(&mut self, event_type: &str, data: String) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.events.push_back(BufferedEvent {
            seq,
            event_type: event_type.to_string(),
            data,
        });
        while self.events.len() > MAX_BUFFERED_EVENTS {
            self.events.pop_front();
        }
    }

    /// 取出 `after_seq` 之后的事件（不含该 seq）。
    #[must_use]
    pub fn since(&self, after_seq: u64) -> Vec<BufferedEvent> {
        self.events
            .iter()
            .filter(|event| event.seq > after_seq)
            .cloned()
            .collect()
    }

    /// 下一条事件将使用的 seq（前端存下它作为下次回放起点）。
    #[must_use]
    pub fn head_seq(&self) -> u64 {
        self.next_seq
    }
}

/// 会话 id → 事件缓冲。
pub type EventBufferMap = std::collections::HashMap<String, SessionEventBuffer>;

/// 取回某会话在 `after_seq` 之后产生的事件（切回时补渲染缺口）。
///
/// 前端保存上次消费到的 `head_seq`，切回时带上来即可只取缺口，避免重放整轮。
#[tauri::command]
pub async fn session_events_since(
    state: tauri::State<'_, super::state::AppState>,
    session_id: String,
    after_seq: u64,
) -> Result<serde_json::Value, String> {
    let map = state.events.lock().await;
    let (head_seq, events) = match map.get(&session_id) {
        Some(buffer) => (buffer.head_seq(), buffer.since(after_seq)),
        // 没有缓冲（已清理或从未跑过）：head 保持传入值，调用方不会误以为有缺口。
        None => (after_seq, Vec::new()),
    };
    Ok(serde_json::json!({
        "head_seq": head_seq,
        "events": events
            .into_iter()
            .map(|event| serde_json::json!({
                "seq": event.seq,
                "event_type": event.event_type,
                "data": event.data,
            }))
            .collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个新令牌并按**生产同款**路径登记（`begin_turn_with`），
    /// 让测试覆盖真实调用形状而不是另造入口。
    fn start(map: &mut SessionRuntimeMap, id: &str) -> tokio_util::sync::CancellationToken {
        let token = tokio_util::sync::CancellationToken::new();
        begin_turn_with(map, id, token.clone());
        token
    }

    /// 造一个最小 git 仓库：worktree 只在仓库里可用。
    fn temp_repo(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("wt-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .expect("spawn git");
            assert!(
                out.status.success(),
                "git {args:?} 失败: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "test"]);
        std::fs::write(dir.join("README.md"), "x").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);
        dir
    }

    #[test]
    fn create_worktree_records_path_and_dir_exists() {
        let repo = temp_repo("create");
        let mut map = SessionRuntimeMap::new();

        let path = create_worktree(&mut map, "s1", &repo).expect("create worktree");
        assert!(path.exists(), "worktree 目录应已创建: {path:?}");
        assert_ne!(path, repo, "worktree 不能就是项目目录本身");
        assert_eq!(worktree_path(&map, "s1").as_deref(), Some(path.as_path()));
        assert!(
            worktree_path(&map, "other").is_none(),
            "没建过的会话必须是 None"
        );

        // 清理：连同 worktree 一起收掉，避免污染 /tmp。
        assert!(release_worktree(&mut map, "s1", true));
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn release_worktree_keep_leaves_files_on_disk() {
        let repo = temp_repo("keep");
        let mut map = SessionRuntimeMap::new();
        let path = create_worktree(&mut map, "s", &repo).expect("create worktree");

        assert!(release_worktree(&mut map, "s", false));
        assert!(path.exists(), "keep 模式下 worktree 目录必须保留");
        assert!(worktree_path(&map, "s").is_none(), "记录应已释放");

        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn release_worktree_discard_removes_directory() {
        let repo = temp_repo("discard");
        let mut map = SessionRuntimeMap::new();
        let path = create_worktree(&mut map, "s", &repo).expect("create worktree");

        assert!(release_worktree(&mut map, "s", true));
        assert!(!path.exists(), "discard 模式下目录必须被删除");

        let _ = std::fs::remove_dir_all(&repo);
    }

    #[test]
    fn release_worktree_reports_false_when_absent() {
        let mut map = SessionRuntimeMap::new();
        assert!(!release_worktree(&mut map, "missing", false));
        // 有记录但没有 worktree（直接跑在项目目录里）也返回 false。
        start(&mut map, "s");
        assert!(!release_worktree(&mut map, "s", true));
    }

    #[test]
    fn begin_turn_marks_running_and_returns_fresh_token() {
        let mut map = SessionRuntimeMap::new();
        let first = start(&mut map, "s1");
        assert_eq!(map["s1"].status, SessionStatus::Running);
        assert!(!first.is_cancelled());

        // 同一会话再开一轮 → 换新令牌：取消**旧**令牌不得影响当前登记的那份。
        // （CancellationToken 不实现 PartialEq，所以用「取消旧的不生效」来验证
        // 确实换了新令牌，这比比较地址更能说明真实语义。）
        let second = start(&mut map, "s1");
        first.cancel();
        assert!(
            !map["s1"].cancel.is_cancelled(),
            "旧令牌的取消不得影响新一轮"
        );
        assert!(!second.is_cancelled());
    }

    #[test]
    fn cancel_targets_only_the_requested_session() {
        let mut map = SessionRuntimeMap::new();
        let a = start(&mut map, "a");
        let b = start(&mut map, "b");

        assert!(cancel_turn(&mut map, "a"));
        assert!(a.is_cancelled(), "a 的令牌必须被触发");
        assert!(!b.is_cancelled(), "取消 a 不得波及 b");
    }

    #[test]
    fn cancel_of_idle_session_reports_false() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "s");
        finish_turn(&mut map, "s", SessionStatus::Done);
        assert!(!cancel_turn(&mut map, "s"), "没有在跑的轮次");
        assert!(!cancel_turn(&mut map, "missing"));
    }

    #[test]
    fn finish_turn_records_terminal_status_and_clears_start() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "s");
        assert!(map["s"].started_at.is_some());
        finish_turn(&mut map, "s", SessionStatus::Failed);
        assert_eq!(map["s"].status, SessionStatus::Failed);
        assert!(map["s"].started_at.is_none());
    }

    #[test]
    fn event_buffer_since_returns_only_the_gap() {
        let mut buffer = SessionEventBuffer::default();
        buffer.push("text", "a".into());
        buffer.push("text", "b".into());
        buffer.push("done", String::new());
        // seq 从 1 起：1,2,3 → head 为 4。
        assert_eq!(buffer.head_seq(), 4);

        // 从头取：三条都在（0 = 一条都没消费过）。
        assert_eq!(buffer.since(0).len(), 3);
        // 只取缺口：跳过前两条。
        let gap = buffer.since(2);
        assert_eq!(gap.len(), 1);
        assert_eq!(gap[0].event_type, "done");
        // 已追平：再问没有新东西。
        assert!(buffer.since(3).is_empty());
    }

    #[test]
    fn event_buffer_drops_oldest_beyond_capacity() {
        let mut buffer = SessionEventBuffer::default();
        for index in 0..(MAX_BUFFERED_EVENTS + 10) {
            buffer.push("text", index.to_string());
        }
        // 有界：不会无限增长。
        assert_eq!(buffer.since(0).len(), MAX_BUFFERED_EVENTS);
        // seq 单调递增；保留的是最新的那一段（seq 从 1 起，故首条为总数-容量+1）。
        let all = buffer.since(0);
        assert_eq!(
            all.first().map(|event| event.seq),
            Some(((MAX_BUFFERED_EVENTS + 10) - MAX_BUFFERED_EVENTS + 1) as u64)
        );
        assert_eq!(buffer.head_seq(), (MAX_BUFFERED_EVENTS + 10 + 1) as u64);
    }

    #[test]
    fn mark_queued_is_not_terminal() {
        // 并发满时排队的会话不是失败：拿到空位后必须能改回 running。
        let mut map = SessionRuntimeMap::new();
        mark_queued(&mut map, "s");
        assert_eq!(map["s"].status, SessionStatus::Queued);
        assert!(map["s"].started_at.is_none(), "排队中没有开始时间");

        let _ = start(&mut map, "s");
        assert_eq!(map["s"].status, SessionStatus::Running);
        assert!(map["s"].started_at.is_some());
    }

    #[test]
    fn snapshot_exposes_status_for_frontend() {
        let mut map = SessionRuntimeMap::new();
        start(&mut map, "running");
        start(&mut map, "done");
        finish_turn(&mut map, "done", SessionStatus::Done);

        let rows = snapshot(&map);
        let status_of = |id: &str| {
            rows.iter()
                .find(|(row_id, _, _)| row_id == id)
                .map(|(_, status, _)| *status)
                .unwrap()
        };
        assert_eq!(status_of("running"), "running");
        assert_eq!(status_of("done"), "done");
    }
}
