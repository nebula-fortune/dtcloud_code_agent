//! FallbackProvider —— 降级链执行层。
//!
//! 包装多个底层 provider，对外实现 `Provider` trait，对 agent loop 完全透明。
//! 当首选 provider 调用失败时，按降级链依次尝试备选模型，直到成功或全部耗尽。
//!
//! ## 防误杀的三层决策（与 ProviderErrorKind 对齐）
//!
//! 1. **瞬态错误**（RateLimited / Network / Timeout / ServerError / Overloaded）：
//!    provider 内层已做指数退避重试（MAX_RETRIES=3），到达降级链时已耗尽重试。
//!    降级链直接尝试下一个模型——不重复重试，避免双重重试最坏 3×3=9 次。
//!    这类错误**绝不写能力卡**（模型本身没问题，是额度/网络/服务方故障）。
//!
//! 2. **能力错误**（ContextTooLong / ModalityNotSupported / ToolUseNotSupported /
//!    ContentFiltered）：立即换模型 + **写能力卡**。这是真能力问题。
//!
//! 3. **配置错误**（AuthFailed / ModelNotFound / InsufficientBalance）：换模型 +
//!    **告警用户**（根因是配置，降级只是权宜）。
//!
//! ## 上下文兼容校验
//!
//! 降级前校验候选模型 `context_window` ≥ 当前会话 token 数（留 20% 余量）。
//! 不够则跳过该候选（否则切过去立刻 ContextTooLong，白费一次调用）。
//!
//! ## 熔断器
//!
//! 某模型连续失败 N 次后，短期内不再尝试（默认冷却 60s），避免每次都浪费
//! 重试延迟。候选链末尾永远保留"所有模型兜底"——即使全熔断也试一次，
//! 避免"所有模型都被熔断 → 无模型可用"的死锁。
//!
//! ## 流式空流/断流检测
//!
//! 降级链不预消费流（会破坏 mpsc 语义）。空流/断流检测由 agent loop 在
//! turn 结束后统计产出处理——降级链只覆盖"建立请求/拿响应头"阶段的失败，
//! 这与 provider 内层重试的覆盖范围一致。

use crate::error::{CoreError, ProviderErrorKind};
use crate::provider::{Chunk, Provider, Request};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

mod types;

pub use types::{FailoverInfo, FallbackConfig};
#[allow(clippy::redundant_pub_crate)]
use types::{PersistedHealth, ProviderEntry, ProviderHealth, ProviderHealthSnapshot};

/// 取锁策略：panic 中毒后恢复守卫（`into_inner`）。这两个锁只保护简单
/// 状态字段、从不跨 await 持有，中毒最多意味着熔断/降级状态短暂过期；
/// 反之 `.unwrap()` 会让持有锁时的一次 panic 级联成之后所有 provider
/// 调用永久 panic，比短暂脏状态更糟。
fn lock_unpoisoned<T>(lock: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match lock.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 装配首选 provider + 备选降级链（CLI / Desktop 共用的单一装配点）。
///
/// 首选 = `default_model` 命中项（否则列表首个）；其余按配置顺序作备选，
/// 构造失败的备选只 warn 跳过、不致命。链长 >1 时包 [`FallbackProvider`]
/// （熔断参数取 `config.fallback`），否则透传首选。
///
/// 前置：调用方需已注册 provider 工厂（`dtcloud_code_provider_openai::register()`
/// 等）——工厂注册表的所有权在各 provider crate，core 只做装配。
///
/// 返回 (provider, 首选条目克隆)：条目随结果外露（CLI 的 vision notice /
/// 模型菜单还要用），避免调用方重复一遍"default_model 命中否则首个"的选取。
pub fn build_provider_with_fallback(
    config: &dtcloud_code_config::Config,
) -> Result<
    (
        std::sync::Arc<dyn Provider>,
        dtcloud_code_config::ProviderEntry,
    ),
    String,
> {
    let provider_entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())
        .ok_or_else(|| "没有可用的 provider".to_string())?;

    // 统一转换入口（免费通道附带设备身份 extra；见 provider 模块文档）。
    let primary_cfg = crate::provider::provider_config_from_entry(provider_entry);
    let primary: std::sync::Arc<dyn Provider> = std::sync::Arc::from(
        crate::provider::new_provider(primary_cfg)
            .map_err(|e| format!("provider 初始化失败: {e}"))?,
    );

    if config.providers.len() <= 1 {
        return Ok((primary, provider_entry.clone()));
    }

    // 构造降级链：首选（已实例化）+ 其余备选（按配置顺序实例化）。
    let mut chain = vec![std::sync::Arc::clone(&primary)];
    let mut ctx_windows = vec![
        crate::capabilities::preset_capabilities(&provider_entry.model)
            .map(|c| c.context_window)
            .unwrap_or(0),
    ];
    for entry in &config.providers {
        if entry.name == provider_entry.name {
            continue;
        }
        let cfg = crate::provider::provider_config_from_entry(entry);
        match crate::provider::new_provider(cfg) {
            Ok(p) => {
                let ctx = crate::capabilities::preset_capabilities(&entry.model)
                    .map(|c| c.context_window)
                    .unwrap_or(0);
                chain.push(std::sync::Arc::from(p));
                ctx_windows.push(ctx);
            }
            Err(e) => {
                warn!(provider = %entry.name, error = %e, "备选 provider 构造失败，已从降级链移除");
            }
        }
    }
    if chain.len() <= 1 {
        // 只有一个 provider 能构造成功——退化为透传
        return Ok((primary, provider_entry.clone()));
    }
    info!(
        chain_len = chain.len(),
        "降级链已启用：{} 个 provider",
        chain.len()
    );
    // config 侧 FallbackConfig 和本模块同名但不同类型——逐字段转换，避免类型混淆。
    Ok((
        std::sync::Arc::new(FallbackProvider::new(
            chain,
            ctx_windows,
            FallbackConfig {
                enabled: config.fallback.enabled,
                circuit_threshold: config.fallback.circuit_threshold,
                circuit_cooldown_secs: config.fallback.circuit_cooldown_secs,
            },
        )),
        provider_entry.clone(),
    ))
}

pub struct FallbackProvider {
    /// 降级链，首选在前。
    chain: Vec<ProviderEntry>,
    /// 每个 provider 的健康状态（按 provider name 索引）。
    health: Mutex<HashMap<String, ProviderHealth>>,
    /// 降级配置。
    config: FallbackConfig,
    /// 阶段 28：降级发生次数计数器。每次 stream_with_fallback 切换到非首选
    /// provider 时 +1。Agent 采集层在 turn 前后读差值，判断本 turn 是否降级。
    failed_over_count: std::sync::atomic::AtomicU64,
    /// 阶段 45：最近一次降级信息（from → to + 原因）。Agent 在 stream 建立后
    /// 读取并 emit `StreamEvent::Failover`，让 UI 展示"换了模型 + 为什么换"。
    /// 用 Mutex<Option> 而非原子——信息是复合结构，且只在流建立边界读一次。
    last_failover: Mutex<Option<FailoverInfo>>,
    /// 是否持久化健康状态。测试专用构造 [`Self::new_no_persist`] 关掉它：
    /// 只跳过加载不够——record_success / record_failure 仍会保存，测试就会把
    /// mock provider 的状态写进真实的 `~/.dtcloud-code/provider_health.json`，
    /// 覆盖用户真实 provider 的熔断状态。
    persist: bool,
}

impl FallbackProvider {
    /// 构造降级链。
    ///
    /// `chain` 第一项是首选，其余是降级备选。`context_windows` 与 `chain`
    /// 等长，是各 provider 的上下文窗口（用于降级兼容校验）。
    ///
    /// 单 provider 时降级链退化为透传（`enabled=false` 或链长 1 都走首选）。
    #[must_use]
    pub fn new(
        chain: Vec<std::sync::Arc<dyn Provider>>,
        context_windows: Vec<u32>,
        config: FallbackConfig,
    ) -> Self {
        debug_assert_eq!(
            chain.len(),
            context_windows.len(),
            "chain 和 context_windows 长度必须一致"
        );
        let entries: Vec<ProviderEntry> = chain
            .into_iter()
            .zip(context_windows)
            .map(|(p, ctx)| ProviderEntry {
                provider: p,
                context_window: ctx,
            })
            .collect();
        let mut health = HashMap::new();
        for e in &entries {
            health.insert(e.provider.name().to_string(), ProviderHealth::default());
        }
        let fp = Self {
            chain: entries,
            health: Mutex::new(health),
            config,
            failed_over_count: std::sync::atomic::AtomicU64::new(0),
            last_failover: Mutex::new(None),
            persist: true,
        };
        // 阶段 33：构造时从持久化文件恢复熔断状态。
        // 商汤 5h 窗口场景：重启后不恢复的话会反复试已熔断的 provider。
        fp.load_persisted_health();
        fp
    }

    /// 阶段 37：测试专用构造——跳过持久化加载（避免测试环境读到真实
    /// `$HOME` 的 provider_health.json 把 provider 标记成熔断）。
    #[cfg(test)]
    pub fn new_no_persist(
        chain: Vec<std::sync::Arc<dyn Provider>>,
        context_windows: Vec<u32>,
        config: FallbackConfig,
    ) -> Self {
        debug_assert_eq!(
            chain.len(),
            context_windows.len(),
            "chain 和 context_windows 长度必须一致"
        );
        let entries: Vec<ProviderEntry> = chain
            .into_iter()
            .zip(context_windows)
            .map(|(p, ctx)| ProviderEntry {
                provider: p,
                context_window: ctx,
            })
            .collect();
        let mut health_map = HashMap::new();
        for e in &entries {
            health_map.insert(e.provider.name().to_string(), ProviderHealth::default());
        }
        Self {
            chain: entries,
            health: Mutex::new(health_map),
            config,
            failed_over_count: std::sync::atomic::AtomicU64::new(0),
            last_failover: Mutex::new(None),
            persist: false,
        }
    }

    /// 阶段 33：持久化文件路径 `~/.dtcloud-code/provider_health.json`。
    fn persisted_path() -> Option<std::path::PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            std::path::PathBuf::from(home)
                .join(".dtcloud-code")
                .join("provider_health.json"),
        )
    }

    /// 阶段 33：从持久化文件加载熔断状态（best-effort，文件不存在/损坏则跳过）。
    /// 只恢复"仍在冷却期内"的熔断——已过期的熔断不恢复（自然 Closed）。
    fn load_persisted_health(&self) {
        let Some(path) = Self::persisted_path() else {
            return;
        };
        let Ok(content) = std::fs::read_to_string(&path) else {
            return; // 文件不存在 = 正常（首次运行）
        };
        let Ok(persisted) = serde_json::from_str::<PersistedHealth>(&content) else {
            tracing::warn!("provider_health.json 解析失败，忽略持久化熔断状态");
            return;
        };
        let now_epoch = chrono::Utc::now().timestamp();
        let mut guard = lock_unpoisoned(&self.health);
        for (name, snap) in &persisted.providers {
            if let Some(h) = guard.get_mut(name) {
                h.consecutive_failures = snap.consecutive_failures;
                h.success_count = snap.success_count;
                h.failure_count = snap.failure_count;
                h.last_cooldown_secs = snap.last_cooldown_secs;
                // 只恢复"仍在冷却期内"的熔断；已过期的丢弃（Instant 重建）
                h.circuit_open_until = snap
                    .circuit_open_until_epoch
                    .filter(|&epoch| epoch > now_epoch)
                    .map(|epoch| {
                        let target = chrono::DateTime::from_timestamp(epoch, 0)
                            .unwrap_or_else(chrono::Utc::now);
                        let duration = (target - chrono::Utc::now())
                            .to_std()
                            .unwrap_or(Duration::from_secs(0));
                        Instant::now() + duration
                    });
            }
        }
        tracing::debug!(
            restored = guard
                .values()
                .filter(|h| h.circuit_open_until.is_some())
                .count(),
            "已从持久化文件恢复熔断状态"
        );
    }

    /// 阶段 33：把当前健康状态持久化到文件（best-effort，失败只 warn）。
    /// 在 record_failure 触发熔断 / record_success 状态真变化时调用。
    /// 文件 IO 挪到 spawn_blocking，避免同步写盘阻塞 async worker。
    fn save_persisted_health(&self) {
        if !self.persist {
            return;
        }
        let Some(path) = Self::persisted_path() else {
            return;
        };
        let guard = lock_unpoisoned(&self.health);
        let now_epoch = chrono::Utc::now().timestamp();
        let mut providers = HashMap::new();
        for (name, h) in guard.iter() {
            providers.insert(
                name.clone(),
                ProviderHealthSnapshot {
                    consecutive_failures: h.consecutive_failures,
                    circuit_open_until_epoch: h.circuit_open_until.map(|instant| {
                        // Instant → epoch：用 now + duration 计算
                        let remaining = instant.saturating_duration_since(Instant::now());
                        now_epoch + remaining.as_secs() as i64
                    }),
                    last_cooldown_secs: h.last_cooldown_secs,
                    success_count: h.success_count,
                    failure_count: h.failure_count,
                },
            );
        }
        drop(guard);
        let persisted = PersistedHealth {
            version: 1,
            saved_at_epoch: Some(now_epoch),
            providers,
        };
        let Ok(json) = serde_json::to_string_pretty(&persisted) else {
            return;
        };
        let write = move || {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_err() {
                return;
            }
            if let Err(e) = std::fs::rename(&tmp, &path) {
                tracing::warn!(error = %e, "provider_health.json 写入失败（不影响运行时）");
            }
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            // JoinHandle drop = 后台 detach 执行，正是所需语义。
            drop(tokio::task::spawn_blocking(write));
        } else {
            // 无 tokio 运行时（如单测）时退化为同步写。
            write();
        }
    }

    /// 阶段 28：读取累计降级次数（Agent 采集层在 turn 前后读差值判断本 turn 是否降级）。
    #[must_use]
    pub fn failed_over_count(&self) -> u64 {
        self.failed_over_count
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 阶段 45：取出最近一次降级信息（take——消费后为 None，避免重复 emit）。
    /// Agent 在 `provider.stream` 建立成功后调用，若返回 Some 则 emit
    /// `StreamEvent::Failover` 供 UI 展示。
    #[must_use]
    pub fn take_last_failover(&self) -> Option<FailoverInfo> {
        lock_unpoisoned(&self.last_failover).take()
    }

    /// 该 provider 当前是否被熔断（Open 态，冷却中）。
    fn is_circuit_open(&self, name: &str) -> bool {
        let guard = lock_unpoisoned(&self.health);
        guard
            .get(name)
            .and_then(|h| h.circuit_open_until)
            .is_some_and(|until| Instant::now() < until)
    }

    /// 记录一次成功：清零连续失败计数，关闭熔断（HalfOpen → Closed）。
    fn record_success(&self, name: &str) {
        let mut guard = lock_unpoisoned(&self.health);
        let state_changed = if let Some(h) = guard.get_mut(name) {
            // 只有熔断曾打开或此前有连续失败，状态才真正变化；
            // 稳态下的每次成功不必再写盘。
            let changed = h.consecutive_failures != 0 || h.circuit_open_until.is_some();
            h.consecutive_failures = 0;
            h.circuit_open_until = None;
            h.success_count += 1;
            changed
        } else {
            false
        };
        drop(guard);
        // 阶段 33：状态真变化时才持久化，让其它进程知道已恢复
        if state_changed {
            self.save_persisted_health();
        }
    }

    /// 记录一次失败：增加连续失败计数，达阈值则熔断。
    ///
    /// `retry_after_secs`：429/配额耗尽时服务器的 `Retry-After` 头（秒）。
    /// 有值时用它作为熔断冷却时长（商汤 1500 次/5h 窗口场景：
    /// Retry-After=18000 → 熔断 5 小时，而非默认 60s，避免每分钟白试一次）；
    /// None 时用配置默认值 `circuit_cooldown_secs`。
    fn record_failure(&self, name: &str, retry_after_secs: Option<u64>) {
        let mut guard = lock_unpoisoned(&self.health);
        let tripped = if let Some(h) = guard.get_mut(name) {
            h.consecutive_failures += 1;
            h.failure_count += 1;
            if h.consecutive_failures >= self.config.circuit_threshold
                && h.circuit_open_until.is_none()
            {
                // 动态冷却：优先用 Retry-After，否则用配置默认值。
                // Retry-After 封顶 6 小时（21600s），防恶意/异常值锁死太久。
                let cooldown = retry_after_secs
                    .map(|s| s.min(21_600))
                    .unwrap_or(self.config.circuit_cooldown_secs);
                h.circuit_open_until = Some(Instant::now() + Duration::from_secs(cooldown));
                h.last_cooldown_secs = cooldown;
                true
            } else {
                false
            }
        } else {
            false
        };
        drop(guard);
        if tripped {
            let used = retry_after_secs
                .map(|s| s.min(21_600))
                .unwrap_or(self.config.circuit_cooldown_secs);
            let source = if retry_after_secs.is_some() {
                "Retry-After"
            } else {
                "config default"
            };
            warn!(
                provider = name,
                threshold = self.config.circuit_threshold,
                cooldown_secs = used,
                cooldown_source = source,
                "降级链：provider 连续失败达阈值，熔断中"
            );
            // 阶段 33：熔断触发后持久化，让重启/其它进程知道该 provider 在冷却
            self.save_persisted_health();
        }
    }

    /// 当前会话占用的大致 token 数（粗估：messages 总字节数 / 4）。
    /// 用于降级前的上下文兼容校验。粗估足够——降级是"宁可多试一次"。
    /// 用 `len()`（字节数）而非 `chars().count()`：ASCII 下二者相等，
    /// CJK 下 3 字节/字 ÷ 4 ≈ 0.75 token/字，与实际 CJK token 密度接近，
    /// 且省去每轮对全历史逐字符解码的开销。
    pub fn estimate_session_tokens(messages: &[crate::message::Message]) -> u32 {
        let chars: usize = messages
            .iter()
            .map(|m| m.content.len() + m.tool_calls.len() * 50)
            .sum();
        (chars / 4) as u32
    }

    /// 候选模型的上下文窗口是否够装下当前会话（留 20% 余量给输出）。
    fn context_compatible(entry: &ProviderEntry, session_tokens: u32) -> bool {
        if entry.context_window == 0 {
            return true; // 未知 → 保守允许
        }
        // window * 0.8 >= session_tokens（避免浮点，用整数比较）
        entry.context_window as u64 * 80 >= session_tokens as u64 * 100
    }

    /// 降级链的真正实现（用 &self，不需要 Arc<Self>）。
    ///
    /// `Provider::stream` trait 方法包装调用这个。当 `enabled=false` 或链长 1
    /// 时直接透传首选，零开销。
    pub async fn stream_ref(
        &self,
        request: Request,
        cancel: CancellationToken,
    ) -> crate::error::Result<mpsc::Receiver<crate::error::Result<Chunk>>> {
        if !self.config.enabled || self.chain.len() == 1 {
            return self.chain[0].provider.stream(request, cancel).await;
        }
        self.stream_with_fallback(request, cancel).await
    }

    async fn stream_with_fallback(
        &self,
        request: Request,
        cancel: CancellationToken,
    ) -> crate::error::Result<mpsc::Receiver<crate::error::Result<Chunk>>> {
        if self.chain.is_empty() {
            return Err(CoreError::ProviderError(
                "降级链为空：没有配置任何 provider".into(),
            ));
        }

        let session_tokens = Self::estimate_session_tokens(&request.messages);
        let n = self.chain.len();
        // 存上一个失败的错误消息（CoreError 不 Clone，含 serde_json::Error），
        // 用 String 保留可读信息，最终兜底时重建为 ProviderError。
        let mut last_err_msg: Option<String> = None;
        // 阶段 45：记录"最后一次失败"的 provider 名 + 错误 kind，
        // 供成功分支（i>0）组装 FailoverInfo（from=失败的，to=接管的，reason=原因）。
        let mut last_failed_name: Option<String> = None;
        let mut last_fail_kind: Option<ProviderErrorKind> = None;

        for (i, entry) in self.chain.iter().enumerate() {
            let name = entry.provider.name();

            // 取消快速通道：token 已取消时不再尝试任何 provider——否则每个
            // provider 都立刻返回 Cancelled，被记成普通失败污染熔断统计，
            // 无辜 provider 可能被误熔断。
            if cancel.is_cancelled() {
                return Err(CoreError::Cancelled);
            }

            // 熔断检查：跳过 Open 态，但末尾兜底位除外（防"全熔断→无模型"死锁）
            if i < n - 1 && self.is_circuit_open(name) {
                info!(provider = name, "降级链：provider 熔断中，跳过");
                continue;
            }

            // 上下文兼容校验：窗口不够则跳过（避免切过去立刻 ContextTooLong）
            if !Self::context_compatible(entry, session_tokens) {
                info!(
                    provider = name,
                    session_tokens,
                    model_window = entry.context_window,
                    "降级链：窗口不足以装下当前会话，跳过"
                );
                continue;
            }

            match entry.provider.stream(request.clone(), cancel.clone()).await {
                Ok(rx) => {
                    // 流建立成功——直接透传。空流/断流检测由 agent loop
                    // turn 结束后统计产出处理（与 provider 内层重试范围一致）。
                    self.record_success(name);
                    // 阶段 28：切换到非首选 provider（i>0）→ 计为降级发生。
                    // Agent 采集层在 turn 前后读 failed_over_count 差值，填入 sample。
                    if i > 0 {
                        self.failed_over_count
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        // 阶段 45：记录降级信息（from=最后失败的 provider，to=接管的，reason=失败原因）
                        let info = FailoverInfo {
                            from: last_failed_name.clone().unwrap_or_else(|| "primary".into()),
                            to: name.to_string(),
                            reason: last_fail_kind.unwrap_or(ProviderErrorKind::Unknown),
                        };
                        *lock_unpoisoned(&self.last_failover) = Some(info);
                    }
                    return Ok(rx);
                }
                Err(err) => {
                    // 取消不是 provider 失败：不记熔断、不触发降级，直接透传，
                    // 由上层按 Cancelled 语义终止本轮 turn。
                    if matches!(err, CoreError::Cancelled) {
                        return Err(err);
                    }
                    // 从结构化错误里提取 Retry-After（商汤 5h 窗口场景），
                    // 传给 record_failure 让熔断器动态冷却。
                    let retry_after = match &err {
                        CoreError::ProviderErrorTyped {
                            retry_after_secs, ..
                        } => *retry_after_secs,
                        _ => None,
                    };
                    self.record_failure(name, retry_after);
                    // CoreError 不 Clone（含 serde_json::Error），存可读消息用于兜底。
                    last_err_msg = Some(err.to_string());
                    let kind = err.provider_kind().unwrap_or(ProviderErrorKind::Unknown);
                    // 阶段 45：记录失败信息供成功分支组装 FailoverInfo
                    last_failed_name = Some(name.to_string());
                    last_fail_kind = Some(kind);

                    // ── 防误杀核心分支 ──
                    //
                    // 关键设计：到达降级链的**所有错误都已经过 provider 内层重试**
                    // （MAX_RETRIES=3，含 429 的 Retry-After 等待）。所以即使是瞬态
                    // 错误（RateLimited/Network/Timeout），到达这里也意味着"该 provider
                    // 短期内确实不可用了"——比如商汤日日新 1500 次/5 小时窗口耗尽，
                    // provider 内层重试 3 次都 429，此时应降级到另一个还没耗尽配额的
                    // 模型，而非让用户干等 5 小时。
                    //
                    // 但瞬态错误的降级**绝不写能力卡**（is_capability_issue()=false）——
                    // 模型本身没问题，只是当前窗口/网络状态不行。窗口刷新后它仍然可用。
                    if kind.should_alert_user() {
                        // 配置错误：告警用户根因（降级只是权宜之计）
                        warn!(
                            from = name, %kind,
                            "降级链：配置类错误，建议检查 API key/余额/模型名"
                        );
                    }

                    // 能力问题或配置错误：should_failover()=true，立即换模型 + 可能写能力卡
                    // 瞬态错误（RateLimited/Network/Timeout/ServerError/Overloaded）：
                    //   should_failover()=false，但到达降级链=provider 内层重试已耗尽，
                    //   也要换模型（否则用户要等窗口刷新，可能数小时）。
                    //   区别只是：瞬态错误降级时不写能力卡。
                    let do_failover = kind.should_failover() || kind.is_retryable();

                    if do_failover {
                        warn!(from = name, %kind, "降级链：降级到下一个 provider");
                        // ⚠️ 只有 is_capability_issue 才写能力卡。
                        // RateLimited（含时间窗口配额耗尽）/Network/Balance/Timeout
                        // 的 is_capability_issue() 全为 false——绝不污染能力卡。
                        // 这是防误杀的核心：商汤 5 小时窗口耗尽不会让 glm-4-flash
                        // 被永久标记为"不可用"。
                        if kind.is_capability_issue() {
                            info!(
                                provider = name, %kind,
                                "能力问题检出（阶段 6/8 将据此更新能力卡）"
                            );
                        } else if kind.is_retryable() {
                            // 瞬态错误降级：记录但不写能力卡（窗口/网络会恢复）
                            info!(
                                provider = name, %kind,
                                "瞬态错误（provider 内层重试已耗尽），降级但不记能力卡"
                            );
                        }
                        continue;
                    }

                    // 非降级、非瞬态的错误（Unknown/BadRequest）：
                    // 保守起见也降级试下一个，但不写能力卡。
                    warn!(from = name, %kind, "降级链：未分类错误，保守降级");
                    continue;
                }
            }
        }

        // 最终兜底：携带最后一次失败的 kind（而非 Unknown），让上层保留
        // 瞬态/能力的区分语义。last_fail_kind 在循环内赋值，此处必有值
        //（chain 非空且全部失败才会走到这）；理论上不可达的 None 用 Unknown。
        let kind = last_fail_kind.unwrap_or(ProviderErrorKind::Unknown);
        Err(CoreError::ProviderErrorTyped {
            kind,
            status: None,
            message: last_err_msg
                .unwrap_or_else(|| "降级链：所有 provider 均失败或被熔断".to_string()),
            provider: last_failed_name.unwrap_or_default(),
            retry_after_secs: None,
        })
    }
}

#[async_trait::async_trait]
impl Provider for FallbackProvider {
    fn name(&self) -> &str {
        // 对外暴露首选 provider 的名字（保持兼容）。完整链路信息看 tracing 日志。
        self.chain
            .first()
            .map(|e| e.provider.name())
            .unwrap_or("fallback-chain")
    }

    fn model(&self) -> &str {
        self.chain
            .first()
            .map(|e| e.provider.model())
            .unwrap_or("unknown")
    }

    async fn stream(
        &self,
        request: Request,
        cancel: CancellationToken,
    ) -> crate::error::Result<mpsc::Receiver<crate::error::Result<Chunk>>> {
        self.stream_ref(request, cancel).await
    }

    /// 阶段 28：覆盖默认实现，暴露降级计数给 Agent 采集层。
    fn failed_over_count(&self) -> u64 {
        self.failed_over_count
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// 阶段 45：覆盖默认实现，暴露最近一次降级信息给 Agent（take 语义）。
    fn take_last_failover(&self) -> Option<FailoverInfo> {
        lock_unpoisoned(&self.last_failover).take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::Message;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    /// 测试用 provider：按配置返回成功或指定错误，统计调用次数。
    ///
    /// `fail_with` 是工厂闭包（不是 CoreError 实例）——因为 CoreError 不 Clone
    /// （含 serde_json::Error），闭包每次调用生成新错误对象，避免 clone。
    struct MockProvider {
        name: String,
        model: String,
        fail_with: Arc<dyn Fn() -> Option<CoreError> + Send + Sync>,
        call_count: AtomicU32,
    }

    impl MockProvider {
        fn new_ok(name: &str) -> Self {
            Self {
                name: name.to_string(),
                model: format!("{name}-model"),
                fail_with: Arc::new(|| None),
                call_count: AtomicU32::new(0),
            }
        }
        fn new_fail(name: &str, kind: ProviderErrorKind) -> Self {
            Self {
                name: name.to_string(),
                model: format!("{name}-model"),
                fail_with: Arc::new(move || Some(typed_err(kind))),
                call_count: AtomicU32::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl Provider for MockProvider {
        fn name(&self) -> &str {
            &self.name
        }
        fn model(&self) -> &str {
            &self.model
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> crate::error::Result<mpsc::Receiver<crate::error::Result<Chunk>>> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            let err = (self.fail_with)();
            if let Some(e) = err {
                return Err(e);
            }
            let (tx, rx) = mpsc::channel(64);
            let _ = tx.send(Ok(Chunk::TextDelta("hello".into()))).await;
            Ok(rx)
        }
    }

    fn typed_err(kind: ProviderErrorKind) -> CoreError {
        CoreError::ProviderErrorTyped {
            kind,
            status: Some(400),
            message: "test".into(),
            provider: "mock".into(),
            retry_after_secs: None,
        }
    }

    fn make_chain(
        chain: Vec<Arc<MockProvider>>,
        ctx_windows: Vec<u32>,
        config: FallbackConfig,
    ) -> (FallbackProvider, Vec<Arc<MockProvider>>) {
        let providers: Vec<Arc<dyn Provider>> =
            chain.into_iter().map(|p| p as Arc<dyn Provider>).collect();
        let fp = FallbackProvider::new(providers, ctx_windows, config);
        // 注意：MockProvider 被 Arc 包装后移入 chain，但 Arc<MockProvider> 的
        // 克隆仍可在外部读取 call_count——这里返回的 mocks 是用于验证调用次数的句柄。
        // 由于 new 消费了 Vec<Arc<dyn Provider>>，我们需要在外部保留 Arc<MockProvider>。
        // 修正：让 make_chain 接收并返回 mocks。
        (fp, vec![]) // 占位，下面的测试改用闭包内联验证
    }

    // 改进：用辅助函数同时构造 fp 和保留 mocks 句柄。
    fn make_chain_with_handles(
        mocks: Vec<Arc<MockProvider>>,
        ctx_windows: Vec<u32>,
        config: FallbackConfig,
    ) -> FallbackProvider {
        let providers: Vec<Arc<dyn Provider>> =
            mocks.into_iter().map(|p| p as Arc<dyn Provider>).collect();
        // 阶段 37：测试用 new_no_persist，避免读到真实 $HOME 的 provider_health.json
        FallbackProvider::new_no_persist(providers, ctx_windows, config)
    }

    fn simple_request() -> Request {
        Request {
            messages: Arc::new(vec![Message::user("hi")]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        }
    }

    // ── 场景验证 ──

    #[tokio::test]
    async fn primary_success_no_fallback() {
        // 首选成功 → 不尝试备选
        let primary = Arc::new(MockProvider::new_ok("primary"));
        let primary_calls = Arc::clone(&primary);
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let _backup_calls = Arc::clone(&backup);
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let mut rx = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await
            .unwrap();
        let mut got = String::new();
        while let Some(Ok(chunk)) = rx.recv().await {
            if let Chunk::TextDelta(t) = chunk {
                got.push_str(&t);
            }
        }
        assert_eq!(got, "hello");
        assert_eq!(
            primary_calls.call_count.load(Ordering::SeqCst),
            1,
            "首选应被调用 1 次"
        );
    }

    #[tokio::test]
    async fn cancelled_token_returns_cancelled_without_calling_providers() {
        // 取消快速通道：token 已取消 → 不触碰任何 provider，直接返回
        // Cancelled（修复前会逐个尝试并把 Cancelled 记成普通失败）。
        let primary = Arc::new(MockProvider::new_ok("primary"));
        let primary_calls = Arc::clone(&primary);
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let backup_calls = Arc::clone(&backup);
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let cancel = CancellationToken::new();
        cancel.cancel();
        let err = fp.stream_ref(simple_request(), cancel).await.unwrap_err();
        assert!(matches!(err, CoreError::Cancelled));
        assert_eq!(primary_calls.call_count.load(Ordering::SeqCst), 0);
        assert_eq!(backup_calls.call_count.load(Ordering::SeqCst), 0);
        assert_eq!(fp.failed_over_count(), 0);
    }

    #[tokio::test]
    async fn cancelled_error_from_provider_is_passed_through_not_recorded() {
        // provider 返回 Cancelled（内层等待中被用户取消）：不记熔断、
        // 不降级到下一个 provider，直接透传由上层按取消语义终止 turn。
        let primary = Arc::new(MockProvider {
            name: "primary".to_string(),
            model: "primary-model".to_string(),
            fail_with: Arc::new(|| Some(CoreError::Cancelled)),
            call_count: AtomicU32::new(0),
        });
        let primary_calls = Arc::clone(&primary);
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let backup_calls = Arc::clone(&backup);
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let err = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, CoreError::Cancelled));
        assert_eq!(primary_calls.call_count.load(Ordering::SeqCst), 1);
        assert_eq!(
            backup_calls.call_count.load(Ordering::SeqCst),
            0,
            "取消不得触发降级"
        );
        assert_eq!(fp.failed_over_count(), 0);
        assert!(!fp.is_circuit_open("primary"), "取消不得记入熔断统计");
    }

    #[tokio::test]
    async fn capability_error_triggers_failover() {
        // 首选报 ModalityNotSupported（能力问题）→ 降级到备选
        let primary = Arc::new(MockProvider::new_fail(
            "primary",
            ProviderErrorKind::ModalityNotSupported,
        ));
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let mut rx = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await
            .unwrap();
        assert!(rx.recv().await.is_some(), "应从 backup 拿到成功流");
    }

    #[tokio::test]
    async fn transient_error_failovers_after_provider_retry_exhausted() {
        // RateLimited 是瞬态——provider 内层重试已耗尽后到达降级链，
        // 降级链不重复重试，直接换下一个（防双重重试）。
        let primary = Arc::new(MockProvider::new_fail(
            "primary",
            ProviderErrorKind::RateLimited,
        ));
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let mut rx = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await
            .unwrap();
        assert!(rx.recv().await.is_some(), "RateLimited 后应降级到 backup");
    }

    #[tokio::test]
    async fn context_incompatible_skips_small_window_candidate() {
        // 会话 token 大 → 跳过窗口小的 provider，选窗口大的
        let big_msg = "x".repeat(200_000); // ~50K tokens
        let req = Request {
            messages: Arc::new(vec![Message::user(&big_msg)]),
            tools: Arc::new(vec![]),
            model: None,
            reasoning_effort: None,
            max_tokens: None,
        };
        let small = Arc::new(MockProvider::new_ok("small-window"));
        let big = Arc::new(MockProvider::new_ok("big-window"));
        let big_calls = Arc::clone(&big);
        let fp = make_chain_with_handles(
            vec![small, big],
            vec![8_000, 128_000], // small 8K（不够 50K*1.25），big 128K（够）
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let mut rx = fp.stream_ref(req, CancellationToken::new()).await.unwrap();
        assert!(rx.recv().await.is_some(), "应跳过小窗口选大窗口");
        assert_eq!(
            big_calls.call_count.load(Ordering::SeqCst),
            1,
            "大窗口应被调用"
        );
    }

    #[tokio::test]
    async fn disabled_fallback_uses_primary_directly() {
        // enabled=false → 直接走首选，即使它会失败
        let primary = Arc::new(MockProvider::new_fail(
            "primary",
            ProviderErrorKind::ServerError,
        ));
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: false,
                ..Default::default()
            },
        );
        let result = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await;
        assert!(result.is_err(), "禁用时直接返回首选的错误");
    }

    #[tokio::test]
    async fn all_fail_returns_last_error() {
        let primary = Arc::new(MockProvider::new_fail("a", ProviderErrorKind::ServerError));
        let backup = Arc::new(MockProvider::new_fail("b", ProviderErrorKind::Network));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                ..Default::default()
            },
        );
        let result = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await;
        assert!(result.is_err(), "全部失败应返回错误");
    }

    #[tokio::test]
    async fn circuit_breaker_opens_after_threshold() {
        // 连续失败达阈值 → 熔断，后续跳过
        let primary = Arc::new(MockProvider::new_fail(
            "primary",
            ProviderErrorKind::ServerError,
        ));
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                circuit_threshold: 2,
                ..Default::default()
            },
        );
        // 触发两次失败（primary 每次都失败，降级到 backup 成功）
        for _ in 0..2 {
            let _ = fp
                .stream_ref(simple_request(), CancellationToken::new())
                .await;
        }
        assert!(fp.is_circuit_open("primary"), "primary 应被熔断");
        assert!(!fp.is_circuit_open("backup"), "backup 成功过，不应熔断");
    }

    #[tokio::test]
    async fn circuit_opened_provider_skipped_on_next_call() {
        // 熔断后下次调用直接跳过该 provider
        let primary = Arc::new(MockProvider::new_fail(
            "primary",
            ProviderErrorKind::ServerError,
        ));
        let primary_calls = Arc::clone(&primary);
        let backup = Arc::new(MockProvider::new_ok("backup"));
        let fp = make_chain_with_handles(
            vec![primary, backup],
            vec![64_000, 64_000],
            FallbackConfig {
                enabled: true,
                circuit_threshold: 2,
                ..Default::default()
            },
        );
        // 两次失败触发熔断
        for _ in 0..2 {
            let _ = fp
                .stream_ref(simple_request(), CancellationToken::new())
                .await;
        }
        let calls_before = primary_calls.call_count.load(Ordering::SeqCst);
        // 第三次调用：primary 应被跳过（熔断中）
        let _ = fp
            .stream_ref(simple_request(), CancellationToken::new())
            .await;
        let calls_after = primary_calls.call_count.load(Ordering::SeqCst);
        assert_eq!(calls_before, calls_after, "熔断的 provider 不应被调用");
    }

    // ── 防误杀单测（验证错误分类边界）──

    #[test]
    fn rate_limited_never_capability_issue() {
        assert!(!ProviderErrorKind::RateLimited.is_capability_issue());
    }

    #[test]
    fn network_never_capability_issue() {
        assert!(!ProviderErrorKind::Network.is_capability_issue());
    }

    #[test]
    fn insufficient_balance_never_capability_issue() {
        assert!(!ProviderErrorKind::InsufficientBalance.is_capability_issue());
    }

    #[test]
    fn modality_not_supported_is_capability_issue() {
        assert!(ProviderErrorKind::ModalityNotSupported.is_capability_issue());
    }

    #[test]
    fn context_too_long_is_capability_issue() {
        assert!(ProviderErrorKind::ContextTooLong.is_capability_issue());
    }

    // ── 辅助函数单测 ──

    #[test]
    fn estimate_session_tokens_roughly_correct() {
        let msgs = vec![Message::user("hello world")]; // 11 chars / 4 ≈ 2
        let tokens = FallbackProvider::estimate_session_tokens(&msgs);
        assert!((2..=3).contains(&tokens), "粗估 token: {tokens}");
    }

    #[test]
    fn context_compatible_with_unknown_window_allows() {
        let entry = ProviderEntry {
            provider: Arc::new(MockProvider::new_ok("x")),
            context_window: 0, // 未知
        };
        assert!(FallbackProvider::context_compatible(&entry, 1_000_000));
    }

    #[test]
    fn context_compatible_with_20pct_margin() {
        let entry = ProviderEntry {
            provider: Arc::new(MockProvider::new_ok("x")),
            context_window: 100_000,
        };
        // 100K * 0.8 = 80K 余量；session 80K 刚好够
        assert!(FallbackProvider::context_compatible(&entry, 80_000));
        // session 81K 超余量
        assert!(!FallbackProvider::context_compatible(&entry, 81_000));
    }

    // 抑制未使用警告（make_chain 保留作向后兼容占位）
    #[allow(dead_code)]
    fn _silence_make_chain_warning() {
        let _ = make_chain;
    }
}
