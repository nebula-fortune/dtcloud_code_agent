//! Automation 调度器（Batch 7.2 M2，RFC batch7_rfc_daemon_automations.md
//! §D4/§D5）：daemon 内的独立时间调度循环。
//!
//! 结构：
//! - cron 解析用 `cron` crate（新依赖进根 `[workspace.dependencies]`，成员
//!   `workspace = true`）。`cron` crate 的原生格式是 6/7 字段（秒级），这里
//!   接受常规 5 字段表达式并归一化为秒级（前补 `0`），用户按分钟级 cron 的
//!   习惯写法即可。时区语义：next_fire 统一在 UTC 上评估后存 RFC3339——
//!   固定时区注入（测试）只是对结果的换算断言，年内不存在 DST 跳变；带
//!   命名时区的 DST 语义（chrono-tz）留给后续需要时再引入。
//! - 调度循环：`tokio::select!` + `sleep_until(next_fire)`；所有等待点经
//!   [`CancellationToken`] 可取消（异步可取消红线）。store 读写一律
//!   `spawn_blocking`（异步路径不做 SQLite I/O）。
//! - 错过的触发（§D5）：启动扫描 `next_run_at <= now` 的项，按 missed_policy
//!   处理——run_once（默认，合并记 missed:n）/ skip / catchup（上限 5/条）；
//!   同批把 `status=running` 的孤儿 run 标 `interrupted`。
//! - 执行层通过 [`AutomationExecutor`] 注入：daemon 侧实现走与 chat 相同的
//!   SessionManager + permission gate 路径（见 cli 侧 executor）。调度器只管
//!   何时触发与簿记，不关心 agent 细节。

use crate::automation_store::{now_iso, Automation, AutomationRun, AutomationStore, MissedPolicy};
use chrono::{DateTime, Utc};
use cron::Schedule;
use futures::FutureExt;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// catchup 每条 automation 单次补跑上限（RFC §D5：防风暴）。
pub const CATCHUP_MAX: u64 = 5;

/// due 计算落在过去时，唤醒点钳到「现在 + 这个间隔」。正常运行下 due 项在
/// 启动扫描/唤醒分支里立即处理，不应长期滞留；钳制只兜住「被 in-flight run
/// 挡住暂时无法触发」的窗口，避免 sleep(0) 热循环。
const WAKE_CLAMP: std::time::Duration = std::time::Duration::from_secs(1);

/// 被 pause 挡住时重查间隔（daemon stop 排空是瞬态，秒级轮询足够）。
const PAUSE_POLL: std::time::Duration = std::time::Duration::from_secs(1);

// ── cron 解析与 next_fire ────────────────────────────────────────

/// 解析 cron 表达式。接受 5 字段（分 时 日 月 周，按惯例前补秒 `0`）与
/// `cron` crate 原生的 6/7 字段（秒 [分] ... [年]）。解析失败返回带原文的
/// 诊断信息（创建/更新 API 直接透传给调用方）。
pub fn parse_cron(expr: &str) -> Result<Schedule, String> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return Err("cron expression is empty".to_string());
    }
    let normalized = if trimmed.split_whitespace().count() == 5 {
        format!("0 {trimmed}")
    } else {
        trimmed.to_string()
    };
    Schedule::from_str(&normalized).map_err(|e| format!("invalid cron expression '{expr}': {e}"))
}

/// `after` 之后的下一次触发时刻（UTC）。评估始终在 UTC 上进行：库内时间戳
/// 统一 RFC3339 UTC，DST 由固定时区语义消除（见模块注释）。
#[must_use]
pub fn next_fire_after(schedule: &Schedule, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
    schedule.after(&after).next()
}

/// `from`（不含）到 `to`（含）之间的触发次数。
#[must_use]
pub fn count_occurrences(schedule: &Schedule, from: DateTime<Utc>, to: DateTime<Utc>) -> u64 {
    schedule.after(&from).take_while(|dt| *dt <= to).count() as u64
}

/// `from`（不含）到 `to`（含）之间的触发时刻列表（升序）。catchup 补跑用。
#[must_use]
pub fn occurrences_between(
    schedule: &Schedule,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Vec<DateTime<Utc>> {
    schedule.after(&from).take_while(|dt| *dt <= to).collect()
}

/// 由 cron 表达式直接算 next_run_at（创建/更新 automation 时写库用）。
pub fn compute_next_run_at(expr: &str, after: DateTime<Utc>) -> Result<Option<String>, String> {
    let schedule = parse_cron(expr)?;
    Ok(next_fire_after(&schedule, after).map(|dt| dt.to_rfc3339()))
}

// ── 错过的触发：启动决策（纯函数，可测）────────────────────────

/// 启动扫描对一条 due automation 的处置决定。
#[derive(Debug, Clone, PartialEq)]
pub struct StartupDecision {
    /// 要执行的触发序列 `(fired_at, missed_count)`。run_once 合并 → 单项
    /// `(now, n)`；catchup 逐次 → 每个原定触发时刻一项、missed 记 1。
    pub fires: Vec<(DateTime<Utc>, u64)>,
    /// skip 策略合并掉的触发数（0 = 非 skip 或没有错过的触发）。
    pub skipped_missed: u64,
    /// catchup 超出上限被丢弃的触发数。
    pub dropped_catchup: u64,
    /// 写回 `last_fired_at`；None 表示保持原值（skip / 无触发）。
    pub last_fired_at: Option<String>,
    /// 新的 `next_run_at`（必为未来时刻；推进到 now 之后）。
    pub next_run_at: Option<String>,
}

/// 解析库内时间戳；坏数据按「未知」处理（返回 None），由调用方兜底。
fn parse_ts(raw: Option<&str>) -> Option<DateTime<Utc>> {
    raw.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.with_timezone(&Utc))
}

/// 对一条 `next_run_at <= now` 的 automation 做启动处置（RFC §D5）。
///
/// 合并基数 = `last_fired_at`（缺省 `created_at`，再缺省 now）到 now 之间的
/// 日历触发次数。停机跨过的时刻既不危险也无必要全部补齐——run_once 默认、
/// catchup 显式且封顶，skip 只推进。
pub fn decide_startup(a: &Automation, now: DateTime<Utc>) -> Result<StartupDecision, String> {
    let schedule = parse_cron(&a.cron)?;
    let base = parse_ts(a.last_fired_at.as_deref())
        .or_else(|| parse_ts(Some(&a.created_at)))
        .unwrap_or(now);
    let next_run_at = next_fire_after(&schedule, now).map(|dt| dt.to_rfc3339());
    let mut decision = StartupDecision {
        fires: Vec::new(),
        skipped_missed: 0,
        dropped_catchup: 0,
        last_fired_at: None,
        next_run_at,
    };
    if base > now {
        // 时钟回拨等异常：合并基数为 0，只推进指针，不补跑。
        return Ok(decision);
    }
    let missed = count_occurrences(&schedule, base, now);
    if missed == 0 {
        // next_run_at 已过但日历上没有落点（如表达式被改过）：只推进。
        return Ok(decision);
    }
    match a.missed_policy {
        MissedPolicy::Skip => {
            decision.skipped_missed = missed;
        }
        MissedPolicy::RunOnce => {
            // 默认：合并为一次执行，run log 记 missed: n。
            decision.fires.push((now, missed));
            decision.last_fired_at = Some(now.to_rfc3339());
        }
        MissedPolicy::Catchup => {
            let occs = occurrences_between(&schedule, base, now);
            let keep = occs.len().min(CATCHUP_MAX as usize);
            decision.fires = occs.into_iter().take(keep).map(|dt| (dt, 1)).collect();
            decision.dropped_catchup = missed - keep as u64;
            decision.last_fired_at = decision
                .fires
                .last()
                .map(|(dt, _)| dt.to_rfc3339())
                .or(Some(now.to_rfc3339()));
        }
    }
    Ok(decision)
}

// ── 执行层接口 ───────────────────────────────────────────────────

/// 一次 run 的终态。session_id 由执行层决定（shared/fresh 会话策略）并回写
/// run 记录；失败原因进 error；denied_count 记录 ask 类权限被自动拒绝的
/// 次数（无人值守红线：ask 即拒且可诊断，RFC §D4）。
#[derive(Debug, Clone, PartialEq)]
pub struct RunOutcome {
    pub status: RunStatus,
    pub session_id: Option<String>,
    pub error: Option<String>,
    pub denied_count: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStatus {
    Done,
    Failed,
    Interrupted,
}

impl RunOutcome {
    #[must_use]
    pub fn status_str(&self) -> &'static str {
        match self.status {
            RunStatus::Done => "done",
            RunStatus::Failed => "failed",
            RunStatus::Interrupted => "interrupted",
        }
    }

    #[must_use]
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

/// automation run 的执行层。daemon 侧实现：SessionManager 构造/复用
/// automation 会话 agent + mode preset gate（缺省 restricted posture），
/// 与 chat 同一条 permission/Guardian/脱敏路径；ask 类权限在无交互 approver
/// 的 gate 下直接拒绝（不弹交互，无人值守红线）。
#[async_trait::async_trait]
pub trait AutomationExecutor: Send + Sync + 'static {
    async fn execute(
        &self,
        automation: &Automation,
        run: &AutomationRun,
        cancel: CancellationToken,
    ) -> RunOutcome;
}

// ── 调度器 ───────────────────────────────────────────────────────

/// 调度器控制面：daemon 装配时创建，API/TUI/stop 路径持有对应端。
#[derive(Clone)]
pub struct SchedulerControl {
    /// 取消：daemon 退出（stop 排空完成后）。只停循环，不强杀 in-flight run。
    pub cancel: CancellationToken,
    /// 暂停触发（daemon draining 期间拒发新 turn——D6-2② 的调度侧延伸）。
    pub pause: Arc<AtomicBool>,
    /// store 变更通知（automation 增删改/启停后 bump，立即重算唤醒点）。
    pub reload_tx: watch::Sender<u64>,
    /// run 完成回报：立即重查 due（覆盖「唤醒时被 in-flight 挡住」的窗口，
    /// 完成后无需等下一个钳制唤醒点）。
    pub retry_tx: mpsc::UnboundedSender<String>,
}

impl SchedulerControl {
    #[must_use]
    pub fn new() -> (Self, SchedulerEndpoints) {
        let (reload_tx, reload_rx) = watch::channel(0u64);
        let (retry_tx, retry_rx) = mpsc::unbounded_channel();
        (
            Self {
                cancel: CancellationToken::new(),
                pause: Arc::new(AtomicBool::new(false)),
                reload_tx,
                retry_tx,
            },
            SchedulerEndpoints {
                reload_rx,
                retry_rx,
            },
        )
    }

    /// API 改动 store 后调用：调度器立即重算唤醒点。
    /// 用 `send_modify` 原子自增：同一语句里先 `borrow()` 再 `send()` 会让
    /// 读锁 guard 活到 send 拿写锁时，std RwLock 同线程直接死锁。
    pub fn notify_reload(&self) {
        self.reload_tx.send_modify(|v| *v = v.wrapping_add(1));
    }
}

/// 调度器消费端（与 [`SchedulerControl`] 配对）。
pub struct SchedulerEndpoints {
    reload_rx: watch::Receiver<u64>,
    retry_rx: mpsc::UnboundedReceiver<String>,
}

/// 时间驱动调度循环。一个 daemon 进程一个实例；store 为 [`AutomationStore`]，
/// 执行层注入。循环退出（cancel）不杀 in-flight run——它们由 drain 语义
/// （SessionManager busy 判定）先行等待，或在进程退出时自然终止并留下
/// running 记录由下次启动标 interrupted。
pub struct AutomationScheduler {
    repo: Arc<AutomationStore>,
    exec: Arc<dyn AutomationExecutor>,
    control: SchedulerControl,
    endpoints: SchedulerEndpoints,
}

impl AutomationScheduler {
    #[must_use]
    pub fn new(
        repo: Arc<AutomationStore>,
        exec: Arc<dyn AutomationExecutor>,
        control: SchedulerControl,
        endpoints: SchedulerEndpoints,
    ) -> Self {
        Self {
            repo,
            exec,
            control,
            endpoints,
        }
    }

    /// spawn 调度循环（daemon start 装配用）。
    #[must_use]
    pub fn spawn(self) -> JoinHandle<()> {
        tokio::spawn(self.run())
    }

    /// 主循环。见模块注释：启动扫描 → select { cancel, reload, sleep_until }。
    pub async fn run(mut self) {
        // ① 启动扫描：孤儿 run 标 interrupted + missed 策略处置（§D5）。
        let repo = Arc::clone(&self.repo);
        match tokio::task::spawn_blocking(move || repo.mark_interrupted_orphans()).await {
            Ok(Ok(0)) => {}
            Ok(Ok(n)) => tracing::warn!("automation: marked {n} orphan run(s) interrupted"),
            Ok(Err(e)) => tracing::error!("automation: orphan scan failed: {e}"),
            Err(e) => tracing::error!("automation: orphan scan task failed: {e}"),
        }
        let mut inflight: HashMap<String, JoinHandle<()>> = HashMap::new();
        self.startup_missed(&mut inflight).await;

        let mut wake = self.compute_wake().await;
        loop {
            let sleeper = async {
                match wake {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending::<()>().await,
                }
            };
            tokio::select! {
                _ = self.control.cancel.cancelled() => break,
                _ = self.endpoints.reload_rx.changed() => {
                    wake = self.compute_wake().await;
                }
                Some(_automation_id) = self.endpoints.retry_rx.recv() => {
                    // 某 run 完成：可能释放了被挡住的 due 项，立即重查。
                    // pause 检查在 fire_due 入口统一收口（draining 期间
                    // in-flight run 完成也不得拉起新触发，RFC §D6-2②）。
                    self.fire_due(&mut inflight).await;
                    wake = self.compute_wake().await;
                }
                _ = sleeper => {
                    if self.control.pause.load(Ordering::SeqCst) {
                        // draining：不发新 turn，稍后重查（pause 解除后自然恢复）。
                        wake = Some(tokio::time::Instant::now() + PAUSE_POLL);
                        continue;
                    }
                    self.fire_due(&mut inflight).await;
                    wake = self.compute_wake().await;
                }
            }
        }
        tracing::info!("automation scheduler stopped");
    }

    /// 启动扫描：对每条 due automation 应用 missed 策略（§D5）。
    async fn startup_missed(&self, inflight: &mut HashMap<String, JoinHandle<()>>) {
        let now = Utc::now();
        let repo = Arc::clone(&self.repo);
        let now_s = now.to_rfc3339();
        let due = match tokio::task::spawn_blocking(move || repo.list_due(&now_s)).await {
            Ok(Ok(due)) => due,
            Ok(Err(e)) => {
                tracing::error!("automation: startup scan query failed: {e}");
                return;
            }
            Err(e) => {
                tracing::error!("automation: startup scan task failed: {e}");
                return;
            }
        };
        for a in due {
            let decision = match decide_startup(&a, now) {
                Ok(d) => d,
                Err(e) => {
                    // 表达式坏掉的 automation 不阻塞其余项；保持指针不动，
                    // 每次启动都会在这里报出可诊断的错误。
                    tracing::error!("automation {}: startup decision failed: {e}", a.id);
                    continue;
                }
            };
            // skip：记一条 skipped run（合并数入 missed_count），不执行。
            if decision.skipped_missed > 0 {
                let run = AutomationRun {
                    id: crate::automation_store::new_id(),
                    automation_id: a.id.clone(),
                    fired_at: now.to_rfc3339(),
                    started_at: None,
                    finished_at: None,
                    status: "skipped".to_string(),
                    session_id: None,
                    task_id: None,
                    error: Some(format!(
                        "missed: {} skipped by missed_policy=skip",
                        decision.skipped_missed
                    )),
                    missed_count: decision.skipped_missed,
                    denied_count: 0,
                };
                let repo = Arc::clone(&self.repo);
                let run2 = run.clone();
                if let Err(e) = tokio::task::spawn_blocking(move || repo.record_run(&run2)).await {
                    tracing::error!("automation {}: skip record failed: {e:?}", a.id);
                }
            }
            // 推进调度指针（触发与推进分离时也不会重放：next_run_at 已到未来）。
            // skip 策略 last_fired_at 传 None → 保持原值。
            let last_fired = decision.last_fired_at.clone();
            let next = decision.next_run_at.clone();
            let repo = Arc::clone(&self.repo);
            let aid = a.id.clone();
            if let Err(e) = tokio::task::spawn_blocking(move || {
                repo.advance_schedule(&aid, last_fired.as_deref(), next.as_deref())
            })
            .await
            {
                tracing::error!("automation {}: advance after startup failed: {e:?}", a.id);
            }
            // 待执行序列交给单任务串行补跑（in-flight 守卫防并发双跑）。
            if !decision.fires.is_empty() && !inflight.contains_key(&a.id) {
                if decision.dropped_catchup > 0 {
                    tracing::warn!(
                        "automation {}: dropped {} catchup fire(s) beyond cap {CATCHUP_MAX}",
                        a.id,
                        decision.dropped_catchup
                    );
                }
                let handle = tokio::spawn(run_fire_sequence(
                    Arc::clone(&self.repo),
                    Arc::clone(&self.exec),
                    a.clone(),
                    decision.fires,
                    self.control.cancel.clone(),
                    self.control.retry_tx.clone(),
                ));
                inflight.insert(a.id.clone(), handle);
            }
        }
    }

    /// 当前应唤醒时刻：enabled automation 里最早的 next_run_at；落在过去则
    /// 钳到 now + WAKE_CLAMP（due 项由启动扫描/唤醒分支即时处理）。
    async fn compute_wake(&self) -> Option<tokio::time::Instant> {
        let repo = Arc::clone(&self.repo);
        let wake: Option<String> = match tokio::task::spawn_blocking(move || repo.next_wake()).await
        {
            Ok(Ok(w)) => w,
            Ok(Err(e)) => {
                tracing::error!("automation: next_wake query failed: {e}");
                return Some(tokio::time::Instant::now() + WAKE_CLAMP);
            }
            Err(e) => {
                tracing::error!("automation: next_wake task failed: {e}");
                return Some(tokio::time::Instant::now() + WAKE_CLAMP);
            }
        };
        let dt = parse_ts(wake.as_deref())?;
        let delta = (dt - Utc::now()).to_std().ok();
        let at = tokio::time::Instant::now() + delta.unwrap_or(std::time::Duration::ZERO);
        if at < tokio::time::Instant::now() {
            Some(tokio::time::Instant::now() + WAKE_CLAMP)
        } else {
            Some(at)
        }
    }

    /// 触发所有到期 automation（enabled 且 next_run_at <= now，且无 in-flight
    /// run）。运行期触发一次只发一个触发点（catchup 的停机补跑在启动扫描；
    /// 运行期被 in-flight 挡住的触发由 retry 通道在完成后补发一次）。
    async fn fire_due(&self, inflight: &mut HashMap<String, JoinHandle<()>>) {
        inflight.retain(|_, handle| !handle.is_finished());
        // pause（draining）在单一收口拒绝新触发：sleeper 与 retry 两条路径
        // 都经过这里，in-flight run 完成回报也不能绕过（RFC §D6-2②）。
        if self.control.pause.load(Ordering::SeqCst) {
            return;
        }
        let now = Utc::now();
        let repo = Arc::clone(&self.repo);
        let now_s = now.to_rfc3339();
        let due = match tokio::task::spawn_blocking(move || repo.list_due(&now_s)).await {
            Ok(Ok(due)) => due,
            Ok(Err(e)) => {
                tracing::error!("automation: due query failed: {e}");
                return;
            }
            Err(e) => {
                tracing::error!("automation: due task failed: {e}");
                return;
            }
        };
        for a in due {
            if inflight.contains_key(&a.id) {
                continue;
            }
            let repo = Arc::clone(&self.repo);
            let aid = a.id.clone();
            let active = match tokio::task::spawn_blocking(move || repo.has_active_run(&aid)).await
            {
                Ok(Ok(active)) => active,
                Ok(Err(e)) => {
                    tracing::error!("automation {}: active check failed: {e}", a.id);
                    continue;
                }
                Err(e) => {
                    tracing::error!("automation {}: active check task failed: {e:?}", a.id);
                    continue;
                }
            };
            if active {
                // 上一进程遗留的 running（本轮启动扫描刚标的 interrupted 不会
                // 命中这里）；保守跳过，等 retry/下一次唤醒。
                continue;
            }
            self.fire_single(a, inflight).await;
        }
    }

    /// 单次运行期触发：run 落库 + 推进指针（同事务）→ spawn 执行。
    /// 注意：run 行由这里创建并落库；执行任务只负责 execute + 收尾，
    /// 不得重复记账（重复记账会留下永久 running 的孤儿行，导致后续触发
    /// 被 has_active_run 永久跳过）。
    async fn fire_single(&self, a: Automation, inflight: &mut HashMap<String, JoinHandle<()>>) {
        let now = Utc::now();
        let run = AutomationRun {
            id: crate::automation_store::new_id(),
            automation_id: a.id.clone(),
            fired_at: now.to_rfc3339(),
            started_at: Some(now.to_rfc3339()),
            finished_at: None,
            status: "running".to_string(),
            session_id: None,
            task_id: None,
            error: None,
            missed_count: 0,
            denied_count: 0,
        };
        // 推进指针：next_run_at = now 之后的下一触发点。
        let next = match parse_cron(&a.cron) {
            Ok(s) => next_fire_after(&s, now).map(|dt| dt.to_rfc3339()),
            Err(e) => {
                tracing::error!("automation {}: cron re-parse failed: {e}", a.id);
                None
            }
        };
        let repo = Arc::clone(&self.repo);
        let run2 = run.clone();
        let fired = run.fired_at.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || {
            repo.record_run_and_advance(&run2, &fired, next.as_deref())
        })
        .await
        {
            tracing::error!("automation {}: run record failed: {e:?}", a.id);
            return;
        }
        let handle = tokio::spawn(run_execute_task(
            Arc::clone(&self.repo),
            Arc::clone(&self.exec),
            a,
            run.clone(),
            self.control.cancel.clone(),
            self.control.retry_tx.clone(),
        ));
        inflight.insert(run.automation_id.clone(), handle);
    }
}

/// 串行执行一串触发点（启动扫描用：catchup 多元素 / run_once 单元素），
/// 每个触发点恰好一行 run（落库 → 执行 → 收尾）；全部完成后回报 retry。
/// cancel 取消当前触发点（标 interrupted），后续触发点不再执行。
/// 调用约定：调度指针由调用方推进（startup_missed 的 advance_schedule；
/// 运行期 fire_single 走 `record_run_and_advance` 原子路径，不进本函数）。
async fn run_fire_sequence(
    repo: Arc<AutomationStore>,
    exec: Arc<dyn AutomationExecutor>,
    automation: Automation,
    fires: Vec<(DateTime<Utc>, u64)>,
    cancel: CancellationToken,
    retry_tx: mpsc::UnboundedSender<String>,
) {
    for (fired_at, missed) in fires {
        let run = AutomationRun {
            id: crate::automation_store::new_id(),
            automation_id: automation.id.clone(),
            fired_at: fired_at.to_rfc3339(),
            started_at: Some(now_iso()),
            finished_at: None,
            status: "running".to_string(),
            session_id: None,
            task_id: None,
            error: None,
            missed_count: missed,
            denied_count: 0,
        };
        let repo2 = Arc::clone(&repo);
        let run2 = run.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || repo2.record_run(&run2)).await {
            tracing::error!("automation {}: catchup record failed: {e:?}", automation.id);
            return;
        }
        execute_and_finish(&repo, &exec, &automation, run, &cancel).await;
    }
    let _ = retry_tx.send(automation.id.clone());
}

/// 执行单个已落库的 run 并收尾（done/failed/interrupted）。cancel 落到
/// interrupted 分支（execute future 在 await 点被丢弃）。executor panic
/// 被捕获并落为 failed 终态——否则 run 行永久停在 running，
/// has_active_run 把该 automation 静默卡死到进程重启（评审 3.1）。
async fn execute_and_finish(
    repo: &Arc<AutomationStore>,
    exec: &Arc<dyn AutomationExecutor>,
    automation: &Automation,
    run: AutomationRun,
    cancel: &CancellationToken,
) {
    let outcome = tokio::select! {
        o = std::panic::AssertUnwindSafe(exec.execute(automation, &run, cancel.clone()))
            .catch_unwind() => match o {
                Ok(outcome) => outcome,
                Err(panic) => {
                    let detail = panic_message(&panic);
                    tracing::error!(
                        automation = %automation.id,
                        run = %run.id,
                        panic = %detail,
                        "automation executor panicked; run marked failed"
                    );
                    RunOutcome {
                        status: RunStatus::Failed,
                        session_id: None,
                        error: Some(format!("executor panicked: {detail}")),
                        denied_count: 0,
                    }
                }
            },
        _ = cancel.cancelled() => RunOutcome {
            status: RunStatus::Interrupted,
            session_id: None,
            error: None,
            denied_count: 0,
        },
    };
    finish_run_with_retry(repo, automation, &run, &outcome).await;
}

/// 提取 panic payload 的可读信息（&str/String/其他）。
fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

/// 收尾写库：失败重试一次（busy 窗口等瞬态）；仍失败则记错误日志——
/// 下次启动扫描会把遗留 running 行标 interrupted，不会永久卡死调度。
async fn finish_run_with_retry(
    repo: &Arc<AutomationStore>,
    automation: &Automation,
    run: &AutomationRun,
    outcome: &RunOutcome,
) {
    let status = outcome.status_str().to_string();
    let session_id = outcome.session_id().map(str::to_string);
    let error = outcome.error().map(str::to_string);
    let denied = outcome.denied_count;
    for attempt in 0..2u8 {
        let repo3 = Arc::clone(repo);
        let run_id = run.id.clone();
        let status2 = status.clone();
        let session2 = session_id.clone();
        let error2 = error.clone();
        let result = tokio::task::spawn_blocking(move || {
            repo3.finish_run(
                &run_id,
                &status2,
                session2.as_deref(),
                error2.as_deref(),
                denied,
            )
        })
        .await;
        match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) if attempt == 0 => {
                tracing::warn!(
                    automation = %automation.id,
                    run = %run.id,
                    error = %e,
                    "finish_run failed once; retrying"
                );
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
            other => {
                tracing::error!(
                    automation = %automation.id,
                    run = %run.id,
                    error = ?other,
                    "finish_run failed twice; run stays until next startup scan marks it interrupted"
                );
                return;
            }
        }
    }
}

/// 运行期单次执行任务（fire_single spawn 的执行体）：execute + 收尾 +
/// retry 回报。run 行已由 fire_single 经 `record_run_and_advance` 落库，
/// 这里绝不重复记账（重复记账会留下永久 running 的孤儿行，导致后续触发
/// 被 has_active_run 永久跳过）。
async fn run_execute_task(
    repo: Arc<AutomationStore>,
    exec: Arc<dyn AutomationExecutor>,
    automation: Automation,
    run: AutomationRun,
    cancel: CancellationToken,
    retry_tx: mpsc::UnboundedSender<String>,
) {
    execute_and_finish(&repo, &exec, &automation, run, &cancel).await;
    let _ = retry_tx.send(automation.id.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation_store::{open_at, AutomationStore, MissedPolicy, SessionPolicy};
    use chrono::TimeZone;

    fn automation(id: &str, cron: &str, policy: MissedPolicy) -> Automation {
        Automation {
            id: id.to_string(),
            name: "t".to_string(),
            cron: cron.to_string(),
            prompt: "p".to_string(),
            session_policy: SessionPolicy::Shared,
            mode_preset: "plan".to_string(),
            enabled: true,
            created_at: "2026-01-01T00:00:00+00:00".to_string(),
            last_fired_at: None,
            next_run_at: None,
            missed_policy: policy,
        }
    }

    // ── cron 解析 ──

    #[test]
    fn parse_cron_accepts_five_and_six_field_forms() {
        // 5 字段（分钟级习惯写法）→ 归一化后可解析。
        assert!(parse_cron("*/5 * * * *").is_ok());
        assert!(parse_cron("0 3 * * *").is_ok());
        // 6/7 字段原生格式。
        assert!(parse_cron("0 0 2 * * *").is_ok());
        assert!(parse_cron("0 0 2 1 1 * 2026").is_ok());
        let err = parse_cron("not a cron").expect_err("非法表达式必须报错");
        assert!(err.contains("invalid cron"), "错误应含原文便于诊断: {err}");
        assert!(parse_cron("").is_err());
        assert!(parse_cron("   ").is_err());
    }

    #[test]
    fn next_fire_counts_and_lists_occurrences() {
        let s = parse_cron("0 0 * * * *").expect("hourly at minute 0 (6-field: sec min hour …)");
        // 6 字段 = 秒 分 时 日 月 周：`0 0 * * * *` = 每小时整点。
        let after = Utc.with_ymd_and_hms(2026, 6, 1, 10, 30, 0).unwrap();
        let next = next_fire_after(&s, after).expect("has next");
        assert_eq!(
            next,
            Utc.with_ymd_and_hms(2026, 6, 1, 11, 0, 0).unwrap(),
            "next_fire 应落在下一个整点"
        );
        let to = Utc.with_ymd_and_hms(2026, 6, 1, 15, 0, 0).unwrap();
        // to 含端点：11/12/13/14/15 点共 5 次。
        assert_eq!(count_occurrences(&s, after, to), 5);
        let occs = occurrences_between(&s, after, to);
        assert_eq!(occs.len(), 5);
        assert!(occs.windows(2).all(|w| w[0] < w[1]), "升序");
    }

    /// DST 固定时区注入：next_fire 统一 UTC 评估，断言换算到固定时区后
    /// 「本地墙钟时刻」跨 DST 切换日保持稳定（固定时区无跳变——这是调度
    /// 语义的明确约定，见模块注释）。
    #[test]
    fn next_fire_with_injected_fixed_zone_is_dst_stable() {
        let s = parse_cron("0 0 2 * * *").expect("daily 02:00:00 UTC (6-field)");
        let zone = chrono::FixedOffset::east_opt(5 * 3600 + 30 * 60).expect("offset");
        // 美国 2026 夏令时切换日（3 月第 2 个周日 = 2026-03-08）前后各取一点。
        let before = Utc.with_ymd_and_hms(2026, 3, 7, 0, 0, 0).unwrap();
        let after = Utc.with_ymd_and_hms(2026, 3, 9, 0, 0, 0).unwrap();
        let n1 = next_fire_after(&s, before).expect("next 1");
        let n2 = next_fire_after(&s, after).expect("next 2");
        let l1 = n1.with_timezone(&zone);
        let l2 = n2.with_timezone(&zone);
        assert_eq!(l1.format("%H:%M:%S").to_string(), "07:30:00");
        assert_eq!(l2.format("%H:%M:%S").to_string(), "07:30:00");
        // 同一天内的两个触发点间隔恒为 24h（固定时区无 DST 跳变）。
        let daily = parse_cron("0 0 2 * * *").unwrap();
        let a = next_fire_after(&daily, before).unwrap();
        let b = next_fire_after(&daily, a).unwrap();
        assert_eq!((b - a).num_hours(), 24);
    }

    #[test]
    fn compute_next_run_at_returns_rfc3339() {
        let s = compute_next_run_at("*/10 * * * *", Utc::now()).expect("ok");
        assert!(s.is_some());
        let parsed = chrono::DateTime::parse_from_rfc3339(&s.unwrap()).expect("rfc3339");
        assert!(parsed > Utc::now(), "next_run_at 必须在未来");
        let bad = compute_next_run_at("bogus", Utc::now()).expect_err("invalid");
        assert!(bad.contains("invalid cron"));
    }

    // ── missed 三策略（纯函数）──

    fn with_runs(a: &Automation, last_fired: &str, next_run: &str) -> Automation {
        let mut a = a.clone();
        a.last_fired_at = Some(last_fired.to_string());
        a.next_run_at = Some(next_run.to_string());
        a
    }

    #[test]
    fn run_once_merges_missed_into_single_fire() {
        // 停机跨过 3 个整点触发（02:00/03:00/04:00），run_once → 1 次执行，
        // missed: 3，next_run_at 推进到未来。
        let s = automation("a", "0 0 * * * *", MissedPolicy::RunOnce);
        let a = with_runs(&s, "2026-06-01T01:30:00+00:00", "2026-06-01T02:00:00+00:00");
        let now = Utc.with_ymd_and_hms(2026, 6, 1, 4, 30, 0).unwrap();
        let d = decide_startup(&a, now).expect("decision");
        assert_eq!(d.fires.len(), 1, "合并为一次");
        assert_eq!(d.fires[0].1, 3, "missed: n");
        assert_eq!(d.skipped_missed, 0);
        assert_eq!(
            d.next_run_at.as_deref(),
            Some("2026-06-01T05:00:00+00:00"),
            "推进到 now 之后的下一个触发点"
        );
    }

    #[test]
    fn skip_policy_records_and_advances_without_firing() {
        let s = automation("a", "0 0 * * * *", MissedPolicy::Skip);
        let a = with_runs(&s, "2026-06-01T01:30:00+00:00", "2026-06-01T02:00:00+00:00");
        let now = Utc.with_ymd_and_hms(2026, 6, 1, 4, 30, 0).unwrap();
        let d = decide_startup(&a, now).expect("decision");
        assert!(d.fires.is_empty(), "skip 不执行");
        assert_eq!(d.skipped_missed, 3, "记 skipped 合并数");
        assert!(d.last_fired_at.is_none(), "last_fired_at 保持原值");
        assert_eq!(d.next_run_at.as_deref(), Some("2026-06-01T05:00:00+00:00"));
    }

    #[test]
    fn catchup_backfills_up_to_cap_and_drops_rest() {
        let s = automation("a", "0 0 * * * *", MissedPolicy::Catchup);
        // 错过 7 个触发点 → 补 5、丢 2。
        let a = with_runs(&s, "2026-06-01T01:30:00+00:00", "2026-06-01T02:00:00+00:00");
        let now = Utc.with_ymd_and_hms(2026, 6, 1, 8, 30, 0).unwrap();
        let d = decide_startup(&a, now).expect("decision");
        assert_eq!(d.fires.len(), CATCHUP_MAX as usize, "补跑封顶 5");
        assert_eq!(d.dropped_catchup, 2, "超出上限丢弃");
        assert_eq!(
            d.fires[0].0,
            Utc.with_ymd_and_hms(2026, 6, 1, 2, 0, 0).unwrap()
        );
        assert!(
            d.fires.iter().all(|(_, m)| *m == 1),
            "逐次补跑 missed 各记 1"
        );
        assert_eq!(
            d.next_run_at.as_deref(),
            Some("2026-06-01T09:00:00+00:00"),
            "补跑后指针直接到未来"
        );
    }

    #[test]
    fn no_missed_occurrences_only_advances_pointer() {
        // next_run_at 已过但 last_fired 之后日历上无落点（表达式被改过的场景）。
        // 6 字段 = 秒 分 时 日 月 周：每年 1 月 1 日 00:00:00。
        let s = automation("a", "0 0 0 1 1 *", MissedPolicy::RunOnce);
        let a = with_runs(&s, "2026-06-01T00:00:00+00:00", "2027-01-01T00:00:00+00:00");
        let now = Utc.with_ymd_and_hms(2026, 6, 2, 0, 0, 0).unwrap();
        // next_run_at(2027) > now：list_due 不会选中它；这里直接验证基数为 0 的行为。
        let d = decide_startup(&a, now).expect("decision");
        assert!(d.fires.is_empty());
        assert_eq!(d.skipped_missed, 0);
    }

    #[test]
    fn invalid_cron_is_diagnosable_not_panic() {
        let s = automation("a", "garbage", MissedPolicy::RunOnce);
        let err = decide_startup(&s, Utc::now()).expect_err("坏表达式报错");
        assert!(err.contains("invalid cron"));
    }

    // ── 调度循环（集成语义：store + mock executor）──

    use std::sync::atomic::AtomicUsize;

    struct MockExec {
        started_tx: mpsc::UnboundedSender<u64>,
        gate: Arc<tokio::sync::Notify>,
        /// execute 结束前需要 gate 释放才返回（模拟进行中 turn）。
        block: bool,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl AutomationExecutor for MockExec {
        async fn execute(
            &self,
            _automation: &Automation,
            _run: &AutomationRun,
            _cancel: CancellationToken,
        ) -> RunOutcome {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let _ = self.started_tx.send(1);
            if self.block {
                self.gate.notified().await;
            }
            RunOutcome {
                status: RunStatus::Done,
                session_id: Some(format!("automation-{}", _automation.id)),
                error: None,
                denied_count: 0,
            }
        }
    }

    async fn due_automation_in_store(
        store: &AutomationStore,
        id: &str,
        missed: MissedPolicy,
        last_fired_min_ago_secs: i64,
    ) -> Automation {
        use chrono::{Datelike, Timelike};
        let mut a = automation(id, "0 0 * * * *", missed);
        // next_run_at 放在过去（整点），last_fired 放在其前一分钟 → 启动扫描
        // 视为 due（运行期触发时 missed 基数不重要）。
        let now = Utc::now();
        let past = now - chrono::Duration::seconds(last_fired_min_ago_secs);
        let fired = past - chrono::Duration::minutes(1);
        a.next_run_at = Some(format!(
            "{:04}-{:02}-{:02}T{:02}:00:00+00:00",
            past.year(),
            past.month(),
            past.day(),
            past.hour()
        ));
        a.last_fired_at = Some(fired.to_rfc3339());
        store.upsert_automation(&a).expect("upsert");
        a
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn startup_missed_run_once_records_merged_fire() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = Arc::new(open_at(&dir.path().join("a.db")).expect("store"));
        due_automation_in_store(&store, "a1", MissedPolicy::RunOnce, 3 * 3600).await;
        let (control, endpoints) = SchedulerControl::new();
        let (started_tx, _started_rx) = mpsc::unbounded_channel();
        let exec: Arc<dyn AutomationExecutor> = Arc::new(MockExec {
            started_tx,
            gate: Arc::new(tokio::sync::Notify::new()),
            block: false,
            calls: AtomicUsize::new(0),
        });
        let sched = AutomationScheduler::new(Arc::clone(&store), exec, control.clone(), endpoints);
        let handle = sched.spawn();
        // 启动扫描应立即合并触发一次，missed 记 n（>=1），随后循环空转。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let runs = loop {
            let runs = store.list_runs("a1", 10).expect("runs");
            if !runs.is_empty() || std::time::Instant::now() > deadline {
                break runs;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!(runs.len(), 1, "run_once 合并为一次执行");
        assert_eq!(runs[0].status, "done");
        assert!(runs[0].missed_count >= 1, "missed 计数 >= 1");
        assert!(runs[0].finished_at.is_some());
        // 推进后不再处于 due。
        let now = now_iso();
        let due = store.list_due(&now).expect("due");
        assert!(due.iter().all(|a| a.id != "a1"), "指针已推进");
        control.cancel.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancel_stops_loop_and_marks_inflight_interrupted() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = Arc::new(open_at(&dir.path().join("a.db")).expect("store"));
        due_automation_in_store(&store, "a1", MissedPolicy::RunOnce, 3 * 3600).await;
        let (control, endpoints) = SchedulerControl::new();
        let (started_tx, mut started_rx) = mpsc::unbounded_channel();
        let exec: Arc<dyn AutomationExecutor> = Arc::new(MockExec {
            started_tx,
            gate: Arc::new(tokio::sync::Notify::new()),
            block: true, // 模拟进行中 turn
            calls: AtomicUsize::new(0),
        });
        let sched = AutomationScheduler::new(Arc::clone(&store), exec, control.clone(), endpoints);
        let handle = sched.spawn();
        // 等 executor 真正开跑（取消语义要打在进行中的 run 上）。
        tokio::time::timeout(std::time::Duration::from_secs(5), started_rx.recv())
            .await
            .expect("executor started")
            .expect("channel open");
        control.cancel.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(3), handle)
            .await
            .expect("scheduler loop exits on cancel")
            .expect("no panic");
        // run 已按 interrupted 收尾（取消语义：不再执行，但有终态可诊断）。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let status = loop {
            let runs = store.list_runs("a1", 10).expect("runs");
            if let Some(r) = runs.first() {
                if r.status != "running" || std::time::Instant::now() > deadline {
                    break r.status.clone();
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!(status, "interrupted");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fire_due_is_blocked_by_pause_single_choke_point() {
        // 回归（评审 2.1）：pause 检查必须在 fire_due 入口统一收口——
        // retry 回报路径（in-flight run 完成时）也不得绕过 draining。
        let dir = tempfile::tempdir().expect("tmp");
        let store = Arc::new(open_at(&dir.path().join("a.db")).expect("store"));
        let mut a = automation("a1", "* * * * * *", MissedPolicy::RunOnce);
        a.next_run_at = Some((Utc::now() - chrono::Duration::seconds(1)).to_rfc3339());
        store.upsert_automation(&a).expect("upsert");
        let (control, endpoints) = SchedulerControl::new();
        let (started_tx, _started_rx) = mpsc::unbounded_channel();
        let exec: Arc<dyn AutomationExecutor> = Arc::new(MockExec {
            started_tx,
            gate: Arc::new(tokio::sync::Notify::new()),
            block: false,
            calls: AtomicUsize::new(0),
        });
        let sched = AutomationScheduler::new(Arc::clone(&store), exec, control.clone(), endpoints);
        control.pause.store(true, Ordering::SeqCst);
        let mut inflight: HashMap<String, JoinHandle<()>> = HashMap::new();
        sched.fire_due(&mut inflight).await;
        assert!(
            store.list_runs("a1", 10).expect("runs").is_empty(),
            "pause 期间 fire_due 不得触发（含直接调用）"
        );
        control.pause.store(false, Ordering::SeqCst);
        sched.fire_due(&mut inflight).await;
        assert_eq!(
            store.list_runs("a1", 10).expect("runs").len(),
            1,
            "pause 解除后 fire_due 正常触发"
        );
        control.cancel.cancel();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fires_repeatedly_on_schedule() {
        // 回归：in-flight 句柄必须回收，否则同一条 automation 只触发一次。
        let dir = tempfile::tempdir().expect("tmp");
        let store = Arc::new(open_at(&dir.path().join("a.db")).expect("store"));
        let mut a = automation("a1", "* * * * * *", MissedPolicy::RunOnce); // 每秒
        a.next_run_at = Some((Utc::now() + chrono::Duration::seconds(1)).to_rfc3339());
        store.upsert_automation(&a).expect("upsert");
        let (control, endpoints) = SchedulerControl::new();
        let (started_tx, _started_rx) = mpsc::unbounded_channel();
        let exec: Arc<dyn AutomationExecutor> = Arc::new(MockExec {
            started_tx,
            gate: Arc::new(tokio::sync::Notify::new()),
            block: false,
            calls: AtomicUsize::new(0),
        });
        let sched = AutomationScheduler::new(Arc::clone(&store), exec, control.clone(), endpoints);
        let handle = sched.spawn();
        control.notify_reload();
        // ≥2.5s 内应触发 ≥2 次（每秒一档 + 唤醒钳制冗余）。
        tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
        let done = store
            .list_runs("a1", 100)
            .expect("runs")
            .into_iter()
            .filter(|r| r.status == "done")
            .count();
        assert!(done >= 2, "同一条 automation 应重复触发，实际 {done} 次");
        control.cancel.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pause_defers_and_reload_wakes_scheduler() {
        let dir = tempfile::tempdir().expect("tmp");
        let store = Arc::new(open_at(&dir.path().join("a.db")).expect("store"));
        // 先建一条未来 1 秒触发的 automation（模拟 API 创建），调度器启动后
        // 经 reload 通知纳入唤醒计算。
        let mut a = automation("a1", "* * * * * *", MissedPolicy::RunOnce); // 每秒
        a.next_run_at = Some((Utc::now() + chrono::Duration::seconds(1)).to_rfc3339());
        store.upsert_automation(&a).expect("upsert");
        let (control, endpoints) = SchedulerControl::new();
        let (started_tx, _started_rx) = mpsc::unbounded_channel();
        let exec: Arc<dyn AutomationExecutor> = Arc::new(MockExec {
            started_tx,
            gate: Arc::new(tokio::sync::Notify::new()),
            block: false,
            calls: AtomicUsize::new(0),
        });
        // draining：pause 打开 → 到点也不触发。
        control.pause.store(true, Ordering::SeqCst);
        let sched = AutomationScheduler::new(Arc::clone(&store), exec, control.clone(), endpoints);
        let handle = sched.spawn();
        control.notify_reload();
        tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
        assert!(
            store.list_runs("a1", 10).expect("runs").is_empty(),
            "pause（draining）期间不得触发新 run"
        );
        // 解除 pause → 下一个轮询周期恢复触发。
        control.pause.store(false, Ordering::SeqCst);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(6);
        let fired = loop {
            let n = store.list_runs("a1", 10).expect("runs").len();
            if n > 0 || std::time::Instant::now() > deadline {
                break n > 0;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        };
        assert!(fired, "pause 解除后恢复触发");
        control.cancel.cancel();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(2), handle).await;
    }
}
