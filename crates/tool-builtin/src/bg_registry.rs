//! 后台任务登记表：把 `run_in_background` 起过的进程记下来，退出时**只报告不终止**。
//!
//! ## 为什么只报告
//!
//! `run_in_background` 的契约是把**真实 OS pid** 交给调用方（模型/用户），
//! 让它可以 `kill <pid>`。agent 退出时静默杀掉这些进程会砸掉一类正当用法：
//! 模型按用户要求起一个 dev server，用户想在 agent 结束后自己开浏览器验证。
//!
//! 但完全不记录也不行——进程会静默存活，用户在长会话里很难回忆自己起过什么。
//! 折中：登记 pid + 命令预览，退出时把**仍存活**的列出来，由人决定是否 kill。
//! 「静默泄漏」因此变成「可见的事实」。
//!
//! 需要「agent 自己收拾」时，等有了 service 概念（从进程 → 命名服务、可列举
//! 可停止）再一起做，单独回收半途而废。

use std::sync::{Mutex, OnceLock};

/// 一个登记在案的后台任务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundJob {
    /// 内核 pid（即工具返回给调用方的那一个）。
    pub pid: u32,
    /// 命令预览（已压成单行、截断），便于人认出这是哪条命令。
    pub command: String,
    /// 日志路径；`$HOME` 缺失时为空。
    pub log: Option<String>,
}

static JOBS: OnceLock<Mutex<Vec<BackgroundJob>>> = OnceLock::new();

/// 进程内只上报一次：repl / TUI / main 收尾各有一处调用，靠这个守卫去重。
static REPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn registry() -> &'static Mutex<Vec<BackgroundJob>> {
    JOBS.get_or_init(|| Mutex::new(Vec::new()))
}

/// 登记一个后台任务。重复 pid 不重复记。
pub fn register(job: BackgroundJob) {
    if let Ok(mut jobs) = registry().lock() {
        if !jobs.iter().any(|existing| existing.pid == job.pid) {
            jobs.push(job);
        }
    }
}

/// 已登记的任务（含已退出者；调用方自行过滤）。
#[must_use]
pub fn snapshot() -> Vec<BackgroundJob> {
    registry()
        .lock()
        .map(|jobs| jobs.clone())
        .unwrap_or_default()
}

/// pid 是否仍存活。
///
/// unix 用 `kill(pid, 0)`：信号 0 只做「存在且有权发信号」检查，不投递任何
/// 信号。非 unix 平台没有等价且廉价的原语，保守地按「仍可能在跑」处理——
/// 宁可多提示一条，也不要漏报一个真在跑的进程。
#[cfg(unix)]
#[must_use]
pub fn pid_alive(pid: u32) -> bool {
    // SAFETY: 信号 0 是 POSIX 规定的存在性探测，无副作用。
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[cfg(not(unix))]
#[must_use]
pub fn pid_alive(_pid: u32) -> bool {
    true
}

/// 退出时报告仍存活的后台任务；返回上报条数（0 表示无需提示）。
///
/// 只输出到 stderr，不改变任何进程状态。
pub fn report_surviving() -> usize {
    use std::sync::atomic::Ordering;
    // 多处退出点（repl / TUI / main）都调这个函数，进程内只让第一次真的打印。
    if REPORTED.swap(true, Ordering::SeqCst) {
        return 0;
    }
    let alive: Vec<BackgroundJob> = snapshot()
        .into_iter()
        .filter(|job| pid_alive(job.pid))
        .collect();
    if alive.is_empty() {
        return 0;
    }
    eprintln!("提示：本次会话起的后台任务仍在运行（agent 退出不会终止它们）：");
    for job in &alive {
        let log = job.log.as_deref().unwrap_or("<无日志>");
        eprintln!("  pid {} — {}  (log: {})", job.pid, job.command, log);
    }
    eprintln!("如需停止：kill <pid>（上面的 pid 即可）");
    alive.len()
}

/// 就绪时清空登记表：仅测试使用，避免用例之间互相污染。
#[cfg(test)]
pub(crate) fn clear_for_test() {
    if let Ok(mut jobs) = registry().lock() {
        jobs.clear();
    }
    REPORTED.store(false, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 登记表是**进程级全局状态**：任何触碰它的断言都必须落在同一个用例里，
    /// 拆开就会被并行执行互相清空 / 计数。
    #[test]
    fn registry_lifecycle_and_reporting() {
        clear_for_test();
        assert_eq!(snapshot().len(), 0);

        // 同一 pid 只登记一次；命令与日志原样保留。
        let job = BackgroundJob {
            pid: 4242,
            command: "sleep 60".to_string(),
            log: Some("/tmp/x.log".to_string()),
        };
        register(job.clone());
        register(job.clone());
        assert_eq!(snapshot().len(), 1, "同一 pid 只登记一次");
        assert_eq!(snapshot()[0].command, "sleep 60");
        assert_eq!(snapshot()[0].log.as_deref(), Some("/tmp/x.log"));

        // 无日志的任务同样能登记。
        register(BackgroundJob {
            pid: 4243,
            command: "npm run dev".to_string(),
            log: None,
        });
        assert_eq!(snapshot().len(), 2);
        assert_eq!(snapshot()[1].log, None);

        // 本进程自身一定存活：计入上报。
        let me = std::process::id();
        register(BackgroundJob {
            pid: me,
            command: "self".to_string(),
            log: None,
        });

        // 起一个立刻退出的进程：退出后既不算存活，也不该计入上报。
        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("spawn true");
        let dead = child.id();
        let _ = child.wait();
        register(BackgroundJob {
            pid: dead,
            command: "true".to_string(),
            log: None,
        });

        let alive = report_surviving();
        assert!(alive >= 1, "存活的自身进程必须被上报, got {alive}");
        assert!(!snapshot().is_empty(), "上报不改变登记表内容（只读报告）");

        clear_for_test();
        assert_eq!(snapshot().len(), 0, "清理后为空");
    }

    #[cfg(unix)]
    #[test]
    fn pid_alive_matches_process_state() {
        // 只测活性探测，不碰全局登记表 → 可与其它用例并行。
        let me = std::process::id();
        assert!(pid_alive(me), "本进程必然存活");

        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("spawn true");
        let pid = child.id();
        let _ = child.wait();
        assert!(!pid_alive(pid), "已退出的 pid 不应被判存活");
    }
}
