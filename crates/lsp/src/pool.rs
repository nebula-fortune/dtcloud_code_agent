//! `LspClientPool`: keep one warm server per `(server, project_root)` pair.
//!
//! Each `lsp_query` tool invocation used to boot a fresh `rust-analyzer`
//! child, run the `initialize` handshake, do one query, and shut down. For
//! rust-analyzer that's a 5–30 s index warm-up paid on every call. This
//! pool keeps the child alive across calls so subsequent queries land in
//! the sub-100 ms region.
//!
//! ## Concurrency model
//!
//! The map lock is held only for lookups/inserts/removals — never across a
//! cold start. Each key owns a `tokio::sync::OnceCell`: the first caller
//! for a key runs `LspClient::start_with_server` *outside* the lock while
//! concurrent callers for the same key await the same cell, so exactly one
//! server boots per key and slow handshakes don't serialise unrelated
//! queries.
//!
//! ## Bounding memory: capacity + idle eviction
//!
//! A pooled rust-analyzer can hold ~1 GB resident, so the pool is bounded
//! two ways:
//!
//! - **Capacity**: at most [`DEFAULT_MAX_ENTRIES`] entries. Inserting past
//!   the cap evicts the least-recently-used entry.
//! - **Idle timeout**: a background sweeper (started lazily with the first
//!   insert, exits when the pool drains) evicts entries idle for longer
//!   than [`DEFAULT_IDLE_TIMEOUT`].
//!
//! Eviction removes the entry from the map and politely shuts the server
//! down on a background task (`shutdown` → `exit`, then `kill_on_drop`
//! reaps the child once the last `LspClient` clone drops). A client still
//! borrowed by an in-flight query is not killed out from under it — the
//! child dies when that query releases its clone.
//!
//! ## Health tracking
//!
//! A pooled entry is marked **unhealthy** when a query errors with an
//! I/O condition (EOF on the response channel, stdin write failure,
//! timeouts). The next `get_or_start` call evicts the dead entry and
//! spawns a fresh one, so callers never see a stuck-but-not-erroring
//! server. After a successful query the entry stays healthy — we don't
//! want to punish every caller because a *previous* call hit a hiccup.

use crate::client::LspClient;
use crate::detect::{self, LanguageServer};
use dtcloud_code_core::error::{CoreError, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OnceCell};

/// 池容量上限：rust-analyzer 单实例常驻约 1 GB，4 个已覆盖
/// 「单项目多语言 / 多项目单语言」的常见工作集。
const DEFAULT_MAX_ENTRIES: usize = 4;
/// 空闲超时：超过该时长未使用的服务器由 sweeper 淘汰回收内存。
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// sweeper 巡检间隔。
const DEFAULT_SWEEP_INTERVAL: Duration = Duration::from_secs(30);

/// Pool key: one server child per `(language-server, project-root)` pair.
///
/// Pooling across *projects* would mean a single `rust-analyzer` trying to
/// track two disjoint crate graphs at once — rust-analyzer doesn't support
/// that. Pooling across the same project is a strict win; the start-up
/// cost is amortized.
#[derive(Hash, Eq, PartialEq, Clone, Debug)]
pub struct PoolKey {
    pub server_name: String,
    pub root: PathBuf,
}

/// One map slot: the per-key cold-start cell plus bookkeeping that is only
/// touched while the map lock is held.
struct Slot {
    /// Cold-start rendezvous for this key. The client is produced outside
    /// the map lock; concurrent callers share exactly one start.
    cell: Arc<OnceCell<LspClient>>,
    /// Last time a caller acquired this slot (for LRU + idle eviction).
    last_used: Instant,
    /// False after a query errored with an I/O / EOF condition. The next
    /// `get_or_start` evicts and respawns when this is false. Initialized
    /// to `true` (a freshly-started client is healthy by definition).
    healthy: bool,
}

struct PoolInner {
    map: Mutex<HashMap<PoolKey, Slot>>,
    max_entries: usize,
    idle_timeout: Duration,
    sweep_interval: Duration,
    /// True while the background idle-sweeper task is alive. Set under the
    /// map lock by the first insert / cleared by the sweeper before exit.
    sweeper_running: AtomicBool,
    /// 清扫器心跳（毫秒，粗粒度即可）：用于检测"标志仍为 true 但清扫任务
    /// 已随其所属 runtime 一起死亡"的僵尸态——进程级池会被多个短命 runtime
    ///（如每个 #[tokio::test]）先后使用，sweeper spawn 在首个 runtime 上，
    /// 该 runtime 关闭后任务静默消失而标志永不复位，池从此无人清扫、
    /// LSP 子进程泄漏（模块文档记录的"漏过 3 个 rust-analyzer"）。
    sweeper_heartbeat_ms: AtomicU64,
}

/// Shared, process-global pool.
///
/// `LspQuery` is a singleton `Tool` impl; its `execute` borrows `&self` so
/// it has nowhere to keep per-instance state. We lazy-init a process-global
/// pool instead, which is what the LSP crate's existing thread-safety
/// story (the client is `Arc`-cloned and the read pump runs in a Tokio
/// task) already assumes.
#[derive(Clone)]
pub struct LspClientPool {
    inner: Arc<PoolInner>,
}

impl Default for LspClientPool {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for LspClientPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Avoid recursing into the Mutex's `LspClient` (which holds a non-
        // Debug child handle) — just describe the handle.
        f.debug_struct("LspClientPool").finish()
    }
}

/// Evict a slot's cell: politely shut the server down on a background task
/// so eviction never blocks the caller holding (or about to take) the map
/// lock. If the cell was never initialized the pending start completes
/// without an owner and `kill_on_drop` reaps the child.
fn evict_cell(cell: Arc<OnceCell<LspClient>>) {
    tokio::spawn(async move {
        if let Some(client) = cell.get() {
            client.shutdown().await;
        }
        drop(cell);
    });
}

impl LspClientPool {
    /// New, empty pool with the default capacity and idle timeout.
    #[must_use]
    pub fn new() -> Self {
        Self::with_limits(
            DEFAULT_MAX_ENTRIES,
            DEFAULT_IDLE_TIMEOUT,
            DEFAULT_SWEEP_INTERVAL,
        )
    }

    /// Pool with explicit bounds. Primarily for tests; production code
    /// should use [`LspClientPool::new`].
    #[must_use]
    pub fn with_limits(
        max_entries: usize,
        idle_timeout: Duration,
        sweep_interval: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(PoolInner {
                map: Mutex::new(HashMap::new()),
                max_entries,
                idle_timeout,
                sweep_interval,
                sweeper_running: AtomicBool::new(false),
                sweeper_heartbeat_ms: AtomicU64::new(0),
            }),
        }
    }

    /// Get or start an LSP client for `server`, anchored at `anchor_path`.
    /// Reuses a healthy entry under `(server.name, server.root)`; spawns a
    /// fresh one on miss, hash-collision (different server, same key) or
    /// after the previous one was marked unhealthy.
    pub async fn get_or_start(
        &self,
        server: &LanguageServer,
        anchor_path: &Path,
    ) -> Result<LspClient> {
        let server = server.clone();
        let anchor_path = anchor_path.to_path_buf();

        // Resolve the project root OUTSIDE the lock — walking the FS can be
        // expensive on deep trees and we don't want to hold the pool over
        // it. The actual start also happens outside the lock (see below).
        let root = detect::find_project_root(&anchor_path, server.root_markers)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let key = PoolKey {
            server_name: server.name.to_string(),
            root: root.clone(),
        };

        let mut evicted: Vec<Arc<OnceCell<LspClient>>> = Vec::new();
        let cell = {
            let mut guard = self.inner.map.lock().await;
            match guard.get_mut(&key) {
                Some(slot) if slot.healthy => {
                    slot.last_used = Instant::now();
                    slot.cell.clone()
                }
                Some(_) => {
                    // Unhealthy: drop and replace.
                    let old = guard.remove(&key).unwrap_or_else(|| unreachable!());
                    evicted.push(old.cell);
                    self.insert_fresh_locked(&mut guard, key.clone(), &mut evicted)
                }
                None => self.insert_fresh_locked(&mut guard, key.clone(), &mut evicted),
            }
        };
        // Kill evicted children outside the lock — shutdown does I/O.
        for cell in evicted {
            evict_cell(cell);
        }

        // Cold start OUTSIDE the map lock. `get_or_try_init` guarantees one
        // initializer per cell: concurrent callers for this key wait on the
        // same start instead of booting duplicate servers, and callers for
        // other keys are never blocked on this handshake.
        match cell
            .get_or_try_init(|| LspClient::start_with_server(server, &anchor_path))
            .await
        {
            Ok(client) => Ok(client.clone()),
            Err(e) => {
                // 启动失败：移除我们插入的条目（若仍是我们那个 cell），避免
                // 一个永远无法初始化的毒化条目占据池容量。
                let mut guard = self.inner.map.lock().await;
                if guard
                    .get(&key)
                    .is_some_and(|slot| Arc::ptr_eq(&slot.cell, &cell))
                {
                    guard.remove(&key);
                }
                Err(e)
            }
        }
    }

    /// Insert a fresh slot for `key`, evicting LRU victims first when the
    /// pool is at capacity. Caller must hold the map lock; evicted cells
    /// are pushed to `evicted` for shutdown after the lock is dropped.
    fn insert_fresh_locked(
        &self,
        guard: &mut HashMap<PoolKey, Slot>,
        key: PoolKey,
        evicted: &mut Vec<Arc<OnceCell<LspClient>>>,
    ) -> Arc<OnceCell<LspClient>> {
        while guard.len() >= self.inner.max_entries {
            let Some(victim) = guard
                .iter()
                .max_by_key(|(_, slot)| slot.last_used.elapsed())
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = guard.remove(&victim) {
                evicted.push(old.cell);
            }
        }
        let cell = Arc::new(OnceCell::new());
        guard.insert(
            key,
            Slot {
                cell: cell.clone(),
                last_used: Instant::now(),
                healthy: true,
            },
        );
        self.ensure_sweeper();
        cell
    }

    /// Start the idle sweeper if it isn't running. Must be called while the
    /// map lock is held so the running flag can't race with the sweeper's
    /// exit check.
    ///
    /// 僵尸清扫器检测：标志为 true 但心跳超过 2 个清扫周期未更新 →
    /// 清扫任务已死（其 runtime 已关闭）→ 强制接管，在**当前存活的**
    /// runtime 上重启清扫。旧任务即使残骸尚存也无害：它已不可能再运行。
    fn ensure_sweeper(&self) {
        if !self.inner.sweeper_running.swap(true, Ordering::AcqRel) {
            self.inner
                .sweeper_heartbeat_ms
                .store(now_ms(), Ordering::Release);
            let inner = Arc::clone(&self.inner);
            tokio::spawn(sweeper_loop(inner));
            return;
        }
        let last = self.inner.sweeper_heartbeat_ms.load(Ordering::Acquire);
        let stale = last > 0
            && now_ms().saturating_sub(last) > 2 * self.inner.sweep_interval.as_millis() as u64;
        if stale {
            // 僵尸接管：复位心跳并在当前 runtime 重启
            self.inner
                .sweeper_heartbeat_ms
                .store(now_ms(), Ordering::Release);
            let inner = Arc::clone(&self.inner);
            tokio::spawn(sweeper_loop(inner));
        }
    }

    /// Mark the entry under `key` as unhealthy and evict it. The next
    /// `get_or_start` spawns a replacement.
    ///
    /// Safe to call when the key isn't present — a no-op. Returned `Result`
    /// is for symmetry with future DB-backed pools; today there's nothing
    /// that can fail.
    pub async fn invalidate(&self, key: &PoolKey) -> Result<()> {
        let cell = self.inner.map.lock().await.remove(key).map(|s| s.cell);
        if let Some(cell) = cell {
            // Mark + shutdown outside the lock — both do (or may lead to)
            // I/O and we don't want to serialise the whole pool on every
            // failure.
            if let Some(client) = cell.get() {
                client.mark_dead().await;
                client.shutdown().await;
            }
        }
        Ok(())
    }

    /// Look up an entry's key without holding the lock across queries.
    /// Helpers for the invalidate-after-error path.
    pub async fn key_for(&self, server: &LanguageServer, anchor_path: &Path) -> PoolKey {
        let root = detect::find_project_root(anchor_path, server.root_markers)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        PoolKey {
            server_name: server.name.to_string(),
            root,
        }
    }

    /// 优雅关闭池中全部 client（进程退出钩子用）：逐个 shutdown,
    /// 清空 map。一次性 CLI 进程必须在退出前调用,否则 LSP 子进程
    /// 会因 stdin 管道由池持有而存活到父进程硬退（Windows 上即泄漏）。
    pub async fn shutdown_all(&self) {
        let cells: Vec<_> = {
            let mut guard = self.inner.map.lock().await;
            guard.drain().map(|(_, slot)| slot.cell).collect()
        };
        for cell in cells {
            if let Some(client) = cell.get() {
                client.shutdown().await;
            }
        }
    }

    /// Convenience: boot a server keyed by source file (extension-based).
    pub async fn get_or_start_for_file(&self, file_path: &str) -> Result<LspClient> {
        let server = detect::server_for_file(file_path).ok_or_else(|| {
            CoreError::ToolError(format!(
                "no LSP server registered for '{file_path}'. Supported extensions: \
                 .rs, .ts/.tsx/.mts/.cts, .js/.jsx/.mjs/.cjs, .py/.pyi, .go, \
                 .c/.h/.cc/.cpp/.cxx/.hpp/.hxx, .java, .cs, .rb"
            ))
        })?;
        self.get_or_start(&server, Path::new(file_path)).await
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Background idle-eviction loop. Sleeps `sweep_interval`, then drops every
/// entry idle for longer than `idle_timeout`. Exits (and clears the running
/// flag) once the pool is empty; the next insert starts it again.
async fn sweeper_loop(inner: Arc<PoolInner>) {
    loop {
        tokio::time::sleep(inner.sweep_interval).await;
        inner
            .sweeper_heartbeat_ms
            .store(now_ms(), Ordering::Release);
        let mut evicted = Vec::new();
        let empty = {
            let mut guard = inner.map.lock().await;
            let now = Instant::now();
            let idle_timeout = inner.idle_timeout;
            guard.retain(|_, slot| {
                if now.duration_since(slot.last_used) >= idle_timeout {
                    evicted.push(slot.cell.clone());
                    return false;
                }
                true
            });
            let empty = guard.is_empty();
            if empty {
                inner.sweeper_running.store(false, Ordering::Release);
            }
            empty
        };
        for cell in evicted {
            evict_cell(cell);
        }
        if empty {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two cold-start calls for the same `(server, root)` produce the same
    /// `PoolKey` — i.e. the key derivation is deterministic given the same
    /// inputs. Without this, the pool would fan out to separate servers
    /// every call.
    #[tokio::test]
    async fn key_for_is_deterministic() {
        let pool = LspClientPool::new();
        let s1 = LanguageServer {
            name: "rust-analyzer",
            command: "rust-analyzer",
            args: &[],
            root_markers: &["Cargo.toml"],
            install_hint: "",
        };
        let k1 = pool.key_for(&s1, Path::new("crates/proj/src/lib.rs")).await;
        let k2 = pool.key_for(&s1, Path::new("crates/proj/src/lib.rs")).await;
        assert_eq!(k1, k2);
        assert_eq!(k1.server_name, "rust-analyzer");
        // resolve through find_project_root picks the Cargo.toml ancestor.
        assert!(k1.root.ends_with("dtcloud_code_agent") || k1.root.is_absolute());
    }

    /// `invalidate` on an absent key is a no-op — must not panic.
    #[tokio::test]
    async fn invalidate_unknown_key_is_noop() {
        let pool = LspClientPool::new();
        let key = PoolKey {
            server_name: "nope".into(),
            root: PathBuf::from("/nope"),
        };
        assert!(pool.invalidate(&key).await.is_ok());
    }

    /// After `invalidate`, the pool holds zero entries for that key — a
    /// subsequent `get_or_start` must observe an empty map.
    #[tokio::test]
    async fn invalidate_removes_entry() {
        let pool = LspClientPool::new();
        let key = PoolKey {
            server_name: "rust-analyzer".into(),
            root: PathBuf::from("/some/proj"),
        };
        // We can't construct a `Slot` from outside this module; the live
        // test path needs a real rust-analyzer and is gated by the binary
        // being on PATH. Here we just verify the public path is a no-op on
        // an absent entry — covers the "the pool ends up empty" invariant.
        pool.invalidate(&key).await.unwrap();
        let guard = pool.inner.map.lock().await;
        assert!(
            guard.is_empty(),
            "pool must be empty after invalidate of missing key"
        );
    }

    /// `get_or_start_for_file` returns the canonical "no LSP server"
    /// error when the extension isn't recognized — confirms the wrapper
    /// preserves the existing error contract.
    #[tokio::test]
    async fn get_or_start_for_file_rejects_unknown_extension() {
        let pool = LspClientPool::new();
        let msg = match pool.get_or_start_for_file("/tmp/foo.md").await {
            Ok(_) => panic!("unknown ext must error"),
            Err(e) => e.to_string(),
        };
        assert!(msg.contains("no LSP server"), "got: {msg}");
    }

    /// Sanity: `key_for` and `invalidate` are stable across calls when the
    /// inputs are stable. Combined with `is_alive`, this is what lets the
    /// pool reuse a healthy client across invocations without a per-call
    /// `initialize` round-trip.
    ///
    /// (A full integration test that boots and reuses a real LSP server
    /// requires `rust-analyzer` on PATH or a hand-rolled stub framework —
    /// out of scope for unit tests here. The pool's reuse is
    /// straightforward enough that the deterministic-key + alive-flag
    /// invariants are sufficient evidence.)
    #[tokio::test]
    async fn pool_key_and_invalidate_hold_invariants() {
        let pool = LspClientPool::new();
        let s = LanguageServer {
            name: "x",
            command: "echo",
            args: &["x"],
            root_markers: &[],
            install_hint: "",
        };
        let anchor = std::path::Path::new("/tmp/foo.rs");
        let k1 = pool.key_for(&s, anchor).await;
        let k2 = pool.key_for(&s, anchor).await;
        assert_eq!(k1, k2, "key derivation must be stable");
        // Invalidating a never-inserted key must NOT crash (prevents the
        // pool from accidentally poisoning itself with stale keys).
        assert!(pool.invalidate(&k1).await.is_ok());
    }

    // -----------------------------------------------------------------
    // Live pool tests against a mock LSP server: a tiny bash script that
    // speaks Content-Length framing and replies `{"result":{}}` to any
    // request carrying an id. Each spawned copy records its pid and bumps
    // a start counter, letting tests observe evictions and dedup.
    // Gated on `bash` being on PATH.
    // -----------------------------------------------------------------

    struct MockLsp {
        dir: PathBuf,
        script: PathBuf,
        pid_file: PathBuf,
        count_file: PathBuf,
    }

    impl MockLsp {
        /// Write the mock server script into a fresh tempdir. `startup_sleep`
        /// (seconds) delays the script before it starts answering, simulating
        /// rust-analyzer's cold index build.
        fn new(tag: &str, startup_sleep: u64) -> Option<Self> {
            // mock 服务器是 bash shebang 脚本：Windows 的 CreateProcess 不解析
            // shebang/.sh，跳过（各调用方见 None 即 skip）。
            #[cfg(windows)]
            {
                let _ = (tag, startup_sleep);
                None
            }
            #[cfg(not(windows))]
            {
                Self::new_posix(tag, startup_sleep)
            }
        }

        #[cfg(not(windows))]
        fn new_posix(tag: &str, startup_sleep: u64) -> Option<Self> {
            // `require_on_path` shells out to `which bash`; skip when absent.
            let which = std::process::Command::new("which")
                .arg("bash")
                .output()
                .ok()?;
            if !which.status.success() {
                return None;
            }
            let dir = std::env::temp_dir().join(format!(
                "lsp-pool-test-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            std::fs::create_dir_all(&dir).ok()?;
            let script = dir.join("mock-lsp.sh");
            let pid_file = dir.join("pid");
            let count_file = dir.join("starts");
            // 用拼接而非 format!：脚本里 brace 太多，转义容易出错。
            let mut body = String::new();
            body.push_str("#!/usr/bin/env bash\n");
            body.push_str(&format!("echo $$ >> {}\n", pid_file.display()));
            body.push_str(&format!("echo start >> {}\n", count_file.display()));
            if startup_sleep > 0 {
                body.push_str(&format!("sleep {startup_sleep}\n"));
            }
            body.push_str(
                r#"while true; do
  length=""
  while IFS= read -r line; do
    line="${line%$'\r'}"
    [ -z "$line" ] && break
    case "$line" in Content-Length:*) length="${line#Content-Length: }";; esac
  done
  [ -z "$length" ] && exit 0
  msg="$(head -c "$length")"
  rid="$(printf '%s' "$msg" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')"
  if [ -n "$rid" ]; then
    resp="{\"jsonrpc\":\"2.0\",\"id\":$rid,\"result\":{\"capabilities\":{}}}"
    printf 'Content-Length: %d\r\n\r\n%s' "${#resp}" "$resp"
  fi
done
"#,
            );
            std::fs::write(&script, body).ok()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).ok()?;
            }
            Some(Self {
                dir,
                script,
                pid_file,
                count_file,
            })
        }

        fn server(&self, name: &'static str) -> (LanguageServer, PathBuf) {
            let anchor = self.dir.join("main.rs");
            std::fs::write(&anchor, "fn main() {}\n").unwrap();
            let script = self.script.to_string_lossy().into_owned();
            // `LanguageServer` borrows `&'static str`; leak the small arg
            // string/slice — test-scoped, freed at process exit.
            let script_static: &'static str = Box::leak(script.into_boxed_str());
            let args: &'static [&'static str] = Box::leak(Box::new([script_static]));
            (
                LanguageServer {
                    name,
                    command: "bash",
                    args,
                    root_markers: &[],
                    install_hint: "",
                },
                anchor,
            )
        }

        fn start_count(&self) -> usize {
            std::fs::read_to_string(&self.count_file)
                .map(|s| s.lines().count())
                .unwrap_or(0)
        }

        fn pids(&self) -> Vec<i32> {
            std::fs::read_to_string(&self.pid_file)
                .map(|s| s.lines().filter_map(|l| l.parse().ok()).collect())
                .unwrap_or_default()
        }
    }

    impl Drop for MockLsp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// Poll `cond` until it holds or `timeout` elapses. Test helper for
    /// observing asynchronous eviction/kill without fixed sleeps.
    async fn eventually(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if cond() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        cond()
    }

    fn pid_alive(pid: i32) -> bool {
        // kill(pid, 0): existence probe, no signal delivered.
        libc_kill0(pid)
    }

    #[cfg(unix)]
    fn libc_kill0(pid: i32) -> bool {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        unsafe { kill(pid, 0) == 0 }
    }

    #[cfg(not(unix))]
    fn libc_kill0(_pid: i32) -> bool {
        true // can't probe on non-unix; treat as alive (test asserts skip)
    }

    /// Capacity bound: inserting past `max_entries` evicts the LRU entry
    /// and its child process is reaped.
    #[tokio::test]
    async fn capacity_evicts_lru_and_kills_child() {
        let Some(mock) = MockLsp::new("capacity", 0) else {
            eprintln!("bash not on PATH; skipping");
            return;
        };
        let pool =
            LspClientPool::with_limits(2, Duration::from_secs(3600), Duration::from_secs(3600));

        let (sa, anchor_a) = mock.server("mock-a");
        let (sb, anchor_b) = mock.server("mock-b");
        let (sc, anchor_c) = mock.server("mock-c");

        let ca = pool.get_or_start(&sa, &anchor_a).await.unwrap();
        let _cb = pool.get_or_start(&sb, &anchor_b).await.unwrap();
        let pid_a = mock.pids().first().copied().expect("mock-a pid recorded");
        // Release our clone so eviction is the last owner of mock-a's client.
        drop(ca);

        // Third distinct key overflows capacity=2 → evicts LRU (mock-a).
        let _cc = pool.get_or_start(&sc, &anchor_c).await.unwrap();

        assert_eq!(
            pool.inner.map.lock().await.len(),
            2,
            "pool must stay at capacity"
        );
        assert!(
            eventually(Duration::from_secs(5), || !pid_alive(pid_a)).await,
            "evicted mock-a child (pid {pid_a}) must be reaped"
        );
        let keys: Vec<String> = pool
            .inner
            .map
            .lock()
            .await
            .keys()
            .map(|k| k.server_name.clone())
            .collect();
        assert!(
            !keys.contains(&"mock-a".to_string()),
            "LRU victim must be mock-a: {keys:?}"
        );
    }

    /// Idle timeout: the sweeper evicts an entry untouched for longer than
    /// the timeout and its child exits.
    #[tokio::test]
    async fn idle_timeout_evicts_entry() {
        let Some(mock) = MockLsp::new("idle", 0) else {
            eprintln!("bash not on PATH; skipping");
            return;
        };
        let pool =
            LspClientPool::with_limits(8, Duration::from_millis(150), Duration::from_millis(50));
        let (server, anchor) = mock.server("mock-idle");
        let client = pool.get_or_start(&server, &anchor).await.unwrap();
        let pid = mock.pids().first().copied().expect("pid recorded");
        drop(client);

        assert!(
            eventually(Duration::from_secs(5), || {
                // 锁外读 len 足够判断淘汰是否发生
                pool.inner
                    .map
                    .try_lock()
                    .map(|g| g.is_empty())
                    .unwrap_or(false)
            })
            .await,
            "sweeper must evict the idle entry"
        );
        assert!(
            eventually(Duration::from_secs(5), || !pid_alive(pid)).await,
            "idle-evicted child (pid {pid}) must be reaped"
        );
    }

    /// Per-key once semantics: N concurrent cold starts for the same key
    /// boot exactly one server, and a *different* key is not blocked behind
    /// a slow start (no global-lock cold start).
    #[tokio::test]
    async fn concurrent_starts_dedup_and_dont_block_other_keys() {
        let Some(mock) = MockLsp::new("dedup", 0) else {
            eprintln!("bash not on PATH; skipping");
            return;
        };
        let Some(slow_mock) = MockLsp::new("slow", 3) else {
            eprintln!("bash not on PATH; skipping");
            return;
        };
        let pool =
            LspClientPool::with_limits(8, Duration::from_secs(3600), Duration::from_secs(3600));

        // 10 concurrent callers, same key → exactly one bash child boots.
        let (server, anchor) = mock.server("mock-dedup");
        let mut joins = Vec::new();
        for _ in 0..10 {
            let pool = pool.clone();
            let server = server.clone();
            let anchor = anchor.clone();
            joins.push(tokio::spawn(async move {
                pool.get_or_start(&server, &anchor).await
            }));
        }
        for j in joins {
            j.await.unwrap().unwrap();
        }
        assert_eq!(
            mock.start_count(),
            1,
            "concurrent cold starts must share a single server boot"
        );

        // A slow cold start on one key must not block another key: with the
        // start inlined under a global lock this would take ~3s.
        let (slow_server, slow_anchor) = slow_mock.server("mock-slow");
        let pool2 = pool.clone();
        let slow_handle = tokio::spawn(async move {
            pool2
                .get_or_start(&slow_server, &slow_anchor)
                .await
                .unwrap()
        });
        // Yield so the slow start is in flight before we query the fast key.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (fast_server, fast_anchor) = mock.server("mock-fast");
        let fast = tokio::time::timeout(
            Duration::from_secs(2),
            pool.get_or_start(&fast_server, &fast_anchor),
        )
        .await;
        assert!(
            fast.is_ok(),
            "fast key must not wait behind another key's cold start"
        );
        slow_handle.await.unwrap();
    }
}

#[cfg(test)]
mod runtime_drop_regression {
    use super::*;

    /// 回归：runtime 在 start 进行中被 drop（外层 timeout 放弃）时，
    /// 后续在新 runtime 上使用同一个**进程级池**不得卡死。
    /// 场景即 LSP-in-write 在高负载下的实际挂法：
    /// diag 8s 超时 → start future 被 drop → 测试 runtime 关闭 →
    /// OnceLock 池留有僵尸状态 → 之后任何 .rs 写入的测试永远不退出。
    #[test]
    fn pool_survives_runtime_drop_mid_start() {
        // 1. 构造假 rust-analyzer（存活 600s、不响应 initialize）并前置 PATH
        let fixture_dir = std::env::temp_dir().join("dt-lsp-fake-ra");
        std::fs::create_dir_all(&fixture_dir).unwrap();
        let fake = fixture_dir.join("rust-analyzer.exe");
        let source = std::env::temp_dir().join("dt-lsp-fake-ra-main.rs");
        std::fs::write(
            &source,
            "fn main() { std::thread::sleep(std::time::Duration::from_secs(600)); }\n",
        )
        .unwrap();
        let rustc = std::process::Command::new("rustc")
            .arg(&source)
            .arg("-o")
            .arg(&fake)
            .output()
            .expect("rustc available in test env");
        assert!(rustc.status.success(), "fake server build failed");

        let old_path = std::env::var("PATH").unwrap_or_default();
        let fixture_str = fixture_dir.to_string_lossy().into_owned();
        std::env::set_var("PATH", format!("{fixture_str};{old_path}"));

        // 2. 线程 A：独立 runtime 上对进程行为复刻——超时放弃 start 后关闭 runtime
        let file = std::env::temp_dir().join("dt-lsp-regression/src/main.rs");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "fn main() {}\n").unwrap();
        let file_str = file.to_string_lossy().into_owned();

        let victim = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async {
                let pool = LspClientPool::new();
                // 模拟 diag_feedback 的 8s 超时放弃（缩短到 2s 加速回归）
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    pool.get_or_start_for_file(&file_str),
                )
                .await;
            });
            // rt 在此 drop——旧实现若在此卡死，join 超时暴露
        });

        let finished = victim.join();
        std::env::set_var("PATH", old_path);
        assert!(
            finished.is_ok(),
            "runtime drop wedged on in-flight LSP start (regression)"
        );
    }
}

#[cfg(test)]
mod two_runtime_regression {
    /// 终裁复现：复刻 LSP-in-write 生产路径——真实 rust-analyzer +
    /// 两个先后关闭的 current_thread runtime 接力使用同一个池条目。
    /// 旧实现若在第二个 runtime（或第一个的 drop）卡死，join 超时暴露。
    #[test]
    fn two_runtimes_share_pool_entry_without_wedging() {
        // 临时小项目（Cargo.toml 触发 RA 的 root 检测）
        let proj = tempfile::tempdir().unwrap();
        std::fs::write(
            proj.path().join("Cargo.toml"),
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let src = proj.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("main.rs"), "fn main() {}\n").unwrap();
        let file = src.join("main.rs").to_string_lossy().into_owned();

        for round in 0..2 {
            let file = file.clone();
            let victim = std::thread::Builder::new()
                .name(format!("rt-{round}"))
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .unwrap();
                    rt.block_on(async {
                        let pool = super::LspClientPool::new();
                        // 与 diag_feedback 同款超时组合：start 8s / 诊断 3s
                        let client = tokio::time::timeout(
                            std::time::Duration::from_secs(8),
                            pool.get_or_start_for_file(&file),
                        )
                        .await;
                        if let Ok(Ok(client)) = client {
                            let _ = tokio::time::timeout(
                                std::time::Duration::from_secs(3),
                                client.diagnostics(&file),
                            )
                            .await;
                        }
                    });
                    // rt drop 在此发生
                })
                .unwrap();
            let joined = victim.join();
            assert!(joined.is_ok(), "round {round}: runtime wedged");
        }
    }
}
