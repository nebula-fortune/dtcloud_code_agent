//! 降级链的数据类型：配置、运行时健康统计、持久化快照、链项与降级信息。
//! 决策与 IO 留在 [`super`]。

use crate::provider::Provider;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Instant;

/// 降级链的配置（从 `[fallback]` 配置段加载，阶段 10）。
#[derive(Debug, Clone)]
pub struct FallbackConfig {
    /// 是否启用降级链。默认 false——保持旧行为（阶段 10 配置层开启）。
    pub enabled: bool,
    /// 熔断阈值：连续失败 N 次后熔断该 provider。
    pub circuit_threshold: u32,
    /// 熔断冷却时长（秒）。
    pub circuit_cooldown_secs: u64,
}

impl Default for FallbackConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            circuit_threshold: 3,
            circuit_cooldown_secs: 60,
        }
    }
}

/// 降级链的运行时健康统计 + 熔断状态。每个 provider 独立一份。

#[derive(Debug, Clone, Default)]
pub(super) struct ProviderHealth {
    /// 连续失败计数（成功后清零）。达 `circuit_threshold` 触发熔断。
    pub(super) consecutive_failures: u32,
    /// 熔断到期时间（`Some` = Open 态，冷却中；`None` = Closed 态）。
    pub(super) circuit_open_until: Option<Instant>,
    /// 本次熔断实际使用的冷却时长（秒，可能来自 Retry-After 或配置默认）。
    /// 诊断/日志用，不影响决策。
    pub(super) last_cooldown_secs: u64,
    /// 累计成功调用次数（统计用，不影响决策）。
    pub(super) success_count: u64,
    /// 累计失败调用次数。
    pub(super) failure_count: u64,
}

/// 阶段 33：ProviderHealth 的可序列化快照（Instant 不可序列化，用 epoch 秒替代）。
/// 持久化到 `~/.dtcloud-code/provider_health.json`，跨进程保留熔断状态。
#[derive(Debug, Clone, Serialize, Deserialize)]

pub(super) struct ProviderHealthSnapshot {
    pub(super) consecutive_failures: u32,
    /// 熔断到期时间（Unix epoch 秒）。None = Closed 态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) circuit_open_until_epoch: Option<i64>,
    pub(super) last_cooldown_secs: u64,
    pub(super) success_count: u64,
    pub(super) failure_count: u64,
}

/// 阶段 33：持久化的健康状态文件结构。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]

pub(super) struct PersistedHealth {
    /// 文件格式版本（向后兼容）。
    #[serde(default)]
    pub(super) version: u32,
    /// 写入时间（Unix epoch 秒）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) saved_at_epoch: Option<i64>,
    /// provider name → 健康快照。
    #[serde(default)]
    pub(super) providers: HashMap<String, ProviderHealthSnapshot>,
}

/// 降级链的一项：provider + 它的能力卡上下文窗口（用于兼容校验）。
pub(super) struct ProviderEntry {
    pub(super) provider: std::sync::Arc<dyn Provider>,
    /// 该 provider 的上下文窗口（用于降级前的兼容校验）。
    /// 0 = 未知，跳过校验（保守允许，让模型自己报 ContextTooLong 再降级）。
    pub(super) context_window: u32,
}

/// 阶段 45：一次降级的信息（供 UI 展示）。
#[derive(Debug, Clone)]
pub struct FailoverInfo {
    /// 失败的首选 provider 名。
    pub from: String,
    /// 接管的备选 provider 名。
    pub to: String,
    /// 降级原因（ProviderErrorKind，用于展示）。
    pub reason: crate::error::ProviderErrorKind,
}
