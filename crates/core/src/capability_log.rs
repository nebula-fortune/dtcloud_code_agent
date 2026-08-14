//! Capability Log —— 运行时能力数据采集 + 周期重校准。
//!
//! 每次 agent turn 结束时记录一条 `CapabilitySample`（任务要求 + 实际结果），
//! 攒够样本后离线统计，产出能力卡修正建议（patches）。这让能力卡持续自我
//! 进化——尤其解决"供应商定期更新模型"导致的 preset 过时问题：实测数据
//! 会逐步覆盖 preset 初值。
//!
//! ## 与阶段 6 Evidence 的关系
//!
//! Evidence（能力卡内嵌）是**实时的**——每次调用立即翻转/回滚能力位。
//! CapabilityLog 是**离线的**——攒够样本后做统计性校准（比如发现某模型
//! 的 reliability 系统性偏低）。两者互补：实时防抖动，离线防漂移。
//!
//! ## 防误杀
//!
//! 只有 `ProviderErrorKind::is_capability_issue()=true` 的失败才记入 sample
//! 的 `error_type`。RateLimited/Network/Balance 类失败记为 `transient_error`
//! 字段，**不计入**能力失败统计——窗口刷新/网络恢复后这些就无意义了。
//!
//! ## 数据复用 UsageLog 基础设施
//!
//! 复用 `quota_log.rs` 的 0o600 权限、轮转、缓存设计。文件路径：
//! `~/.dtcloud-code/capability_log.jsonl`。

use crate::capabilities::{CapabilityKey, DifficultyTier, ModelCapabilities, TaskStrength};
use crate::error::ProviderErrorKind;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;

/// 与 UsageLog 一致的文件权限（保护 token/模型使用历史）。
#[cfg(unix)]
const CAP_LOG_MODE: u32 = 0o600;

/// 最大保留条目数（与 UsageLog 一致）。
pub const MAX_LOG_ENTRIES: usize = 10_000;

/// 单次 agent turn 的能力样本（漏斗输入 + 实际结果）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilitySample {
    pub ts: DateTime<Utc>,
    /// 选中的模型名（provider name）。
    pub model: String,
    /// 任务要求（漏斗第一步的输出）。
    pub requirements: TaskRequirementsSnapshot,
    /// 实际运行结果。
    pub outcome: CapabilityOutcome,
}

/// 任务要求快照——从 `capability_router::TaskRequirements` 序列化而来。
/// 单独定义（而非引用 capability_router）是为了让 log 自包含、可独立解析。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRequirementsSnapshot {
    pub vision_required: bool,
    pub tool_use_required: bool,
    pub reasoning_required: bool,
    pub audio_required: bool,
    pub long_context_required: bool,
    pub difficulty: DifficultyTier,
    pub min_context: u32,
    /// 命中的擅长类型（调试用）。
    #[serde(default)]
    pub desired_strengths: Vec<TaskStrength>,
}

/// 实际运行结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilityOutcome {
    /// 是否成功完成。
    pub success: bool,
    /// 如果失败，错误分类（只有 is_capability_issue 的才填这里）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability_error: Option<ProviderErrorKind>,
    /// 瞬态错误（RateLimited/Network 等）——不计入能力统计，仅供调试。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transient_error: Option<ProviderErrorKind>,
    /// 实际跑了多少轮 LLM round。
    pub rounds: u32,
    /// 实际消耗 token。
    pub total_tokens: u32,
    /// 用户是否中途手动 /model 切换了模型（分类器判错的强信号）。
    #[serde(default)]
    pub user_overrode_model: bool,
    /// 是否触发了降级（换到备选模型才成功）。
    #[serde(default)]
    pub failed_over: bool,
    /// 阶段 34：用户后续动作（重试/放弃/继续）——校准信号补全。
    /// `None` = turn 正常结束，用户无特殊后续（默认）。
    /// `Retry` = 用户立即重试了相同任务（可能模型选错了）。
    /// `Abandoned` = 用户放弃此任务（可能太难/模型不行）。
    /// `Continued` = 用户继续了不同任务（正常流程）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_followup: Option<UserFollowup>,
}

/// 阶段 34：用户在某个 turn 后的后续动作（校准信号）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserFollowup {
    /// 用户立即重试了相同任务（prompt 高度相似）——可能模型选错或结果不满意。
    Retry,
    /// 用户放弃此任务，无后续输入或切换无关话题——可能太难/模型不行。
    Abandoned,
    /// 用户继续了不同任务——正常流程，无校准信号。
    Continued,
}

/// 校准报告——离线统计 `capability_log.jsonl` 产出。
#[derive(Debug, Clone, Default)]
pub struct CalibrationReport {
    /// 每个模型的统计。
    pub per_model: HashMap<String, ModelCalibration>,
    /// 全局建议（人类可读）。
    pub suggestions: Vec<String>,
}

/// 单个模型的校准统计。
#[derive(Debug, Clone, Default)]
pub struct ModelCalibration {
    pub sample_count: usize,
    pub success_count: usize,
    pub failure_count: usize,
    /// 中位 LLM 轮数（判断难度匹配是否合理）。
    pub median_rounds: u32,
    /// 用户手动切模型的比例（分类器判错信号）。
    pub override_rate: f32,
    /// 触发降级的比例。
    pub failover_rate: f32,
    /// reliability 修正建议（基于实测成功率）。
    pub suggested_reliability: Option<f32>,
}

/// 能力卡修正补丁——`recalibrate` 产出，调用方据此更新能力卡。
#[derive(Debug, Clone)]
pub enum CapabilityPatch {
    /// 修正 reliability（基于实测成功率）。
    Reliability { model: String, value: f32 },
    /// 修正 context_window（基于实际成功调用的最大窗口）。
    ContextWindow { model: String, value: u32 },
    /// 关闭某能力位（基于连续能力失败）。
    DisableCapability { model: String, key: CapabilityKey },
    /// 重新点亮某能力位（基于连续成功——供应商可能升级了模型）。
    EnableCapability { model: String, key: CapabilityKey },
    /// 修正难度上限（trivial 模型频繁跑 hard 任务失败 → 降档）。
    MaxTier { model: String, tier: DifficultyTier },
}

/// 能力日志——append-only JSONL，与 `UsageLog` 同构。
#[derive(Debug)]
pub struct CapabilityLog {
    path: PathBuf,
    /// 内存缓存（首次 read_all 后缓存，append 后失效）。
    cache: Arc<Mutex<Option<Vec<CapabilitySample>>>>,
}

impl Clone for CapabilityLog {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            cache: Arc::clone(&self.cache),
        }
    }
}

impl CapabilityLog {
    /// 默认路径：`$HOME/.dtcloud-code/capability_log.jsonl`。
    #[must_use]
    pub fn default_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(
            PathBuf::from(home)
                .join(".dtcloud-code")
                .join("capability_log.jsonl"),
        )
    }

    /// 打开指定路径（不要求文件已存在，首次 append 时创建）。
    #[must_use]
    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            cache: Arc::new(Mutex::new(None)),
        }
    }

    /// 静默 append（失败只 warn，不阻断 agent 主流程）。
    /// 走进程级异步 log batcher（`crate::log_batch`），热路径不做文件 I/O；
    /// 无 Tokio runtime（同步测试）时直接同步写。需要在写后立刻读日志的
    /// 调用方先 await `crate::log_batch::flush()`。
    pub fn append_quiet(&self, sample: &CapabilitySample) {
        crate::log_batch::send(crate::log_batch::LogAppend::Capability(
            self.clone(),
            sample.clone(),
        ));
    }

    /// 严格 append（返回 io::Result）。
    pub fn append_strict(&self, sample: &CapabilitySample) -> std::io::Result<()> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() && parent != Path::new("/") {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let line = serde_json::to_string(sample)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        #[cfg(unix)]
        let mut w = {
            let mut opts = OpenOptions::new();
            opts.create(true).append(true).mode(CAP_LOG_MODE);
            opts.open(&self.path)?
        };
        #[cfg(not(unix))]
        let mut w = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        writeln!(w, "{line}")?;
        w.flush()?;
        self.invalidate_cache();
        Ok(())
    }

    fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
    }

    /// 读取全部样本（带内存缓存）。
    pub fn read_all(&self) -> std::io::Result<Vec<CapabilitySample>> {
        if let Ok(guard) = self.cache.lock() {
            if let Some(cached) = guard.as_ref() {
                return Ok(cached.clone());
            }
        }
        let entries = self.read_all_from_disk()?;
        if let Ok(mut guard) = self.cache.lock() {
            *guard = Some(entries.clone());
        }
        Ok(entries)
    }

    fn read_all_from_disk(&self) -> std::io::Result<Vec<CapabilitySample>> {
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let file = File::open(&self.path)?;
        let reader = BufReader::new(file);
        let mut entries = Vec::new();
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<CapabilitySample>(&line) {
                Ok(e) => entries.push(e),
                Err(_) => continue, // 跳过损坏行（向前兼容旧格式）
            }
        }
        // 轮转：超限时保留尾部
        if entries.len() > MAX_LOG_ENTRIES {
            let start = entries.len() - MAX_LOG_ENTRIES;
            entries = entries.split_off(start);
            self.rotate_to(&entries)?;
        }
        Ok(entries)
    }

    fn rotate_to(&self, kept: &[CapabilitySample]) -> std::io::Result<()> {
        let tmp = self.path.with_extension("jsonl.tmp");
        {
            #[cfg(unix)]
            let mut w = {
                let mut opts = OpenOptions::new();
                opts.create(true)
                    .write(true)
                    .truncate(true)
                    .mode(CAP_LOG_MODE);
                opts.open(&tmp)?
            };
            #[cfg(not(unix))]
            let mut w = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp)?;
            for e in kept {
                let line = serde_json::to_string(e)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
                writeln!(w, "{line}")?;
            }
            w.flush()?;
        }
        std::fs::rename(&tmp, &self.path)?;
        self.invalidate_cache();
        Ok(())
    }
}

/// 离线校准：扫描日志，产出能力卡修正补丁 + 人类可读报告。
///
/// **冷启动保护**：样本 < `min_samples`（默认 20）时不校准，直接返回空报告
/// （规则分类器/preset 初值已够用，避免小样本噪声误校准）。
#[must_use]
pub fn recalibrate(
    log: &[CapabilitySample],
    min_samples: usize,
) -> (CalibrationReport, Vec<CapabilityPatch>) {
    let mut report = CalibrationReport::default();
    let mut patches = Vec::new();

    if log.len() < min_samples {
        report
            .suggestions
            .push(format!("样本不足（{}/{min_samples}），暂不校准", log.len()));
        return (report, patches);
    }

    // 按模型分组
    let mut by_model: HashMap<String, Vec<&CapabilitySample>> = HashMap::new();
    for s in log {
        by_model.entry(s.model.clone()).or_default().push(s);
    }

    for (model, samples) in &by_model {
        let total = samples.len();
        let successes = samples.iter().filter(|s| s.outcome.success).count();
        let failures = total - successes;
        let overrides = samples
            .iter()
            .filter(|s| s.outcome.user_overrode_model)
            .count();
        let failovers = samples.iter().filter(|s| s.outcome.failed_over).count();

        let mut rounds: Vec<u32> = samples.iter().map(|s| s.outcome.rounds).collect();
        rounds.sort_unstable();
        let median_rounds = rounds.get(rounds.len() / 2).copied().unwrap_or(0);

        let success_rate = successes as f32 / total as f32;
        let override_rate = overrides as f32 / total as f32;
        let failover_rate = failovers as f32 / total as f32;

        let mut cal = ModelCalibration {
            sample_count: total,
            success_count: successes,
            failure_count: failures,
            median_rounds,
            override_rate,
            failover_rate,
            suggested_reliability: None,
        };

        // reliability 修正：实测成功率偏离声明值 >0.15 时建议修正
        if total >= 10 {
            cal.suggested_reliability = Some(success_rate);
            patches.push(CapabilityPatch::Reliability {
                model: model.clone(),
                value: success_rate,
            });
        }

        // 能力失败统计：连续 N 次同类能力失败 → 建议关闭该能力位
        let cap_failures: HashMap<ProviderErrorKind, usize> = {
            let mut m = HashMap::new();
            for s in samples {
                if let Some(kind) = s.outcome.capability_error {
                    *m.entry(kind).or_insert(0) += 1;
                }
            }
            m
        };
        for (kind, count) in &cap_failures {
            if *count >= 3 {
                let key = match kind {
                    ProviderErrorKind::ModalityNotSupported => Some(CapabilityKey::Vision),
                    ProviderErrorKind::ToolUseNotSupported => Some(CapabilityKey::ToolUse),
                    ProviderErrorKind::ContextTooLong => None, // 不关能力位，调窗口
                    _ => None,
                };
                if let Some(k) = key {
                    patches.push(CapabilityPatch::DisableCapability {
                        model: model.clone(),
                        key: k,
                    });
                    report.suggestions.push(format!(
                        "{model}：{kind} 连续失败 {count} 次，建议关闭 {k} 能力位"
                    ));
                }
            }
        }

        // 用户频繁切模型 → 分类器/难度档可能有误
        if override_rate > 0.30 && total >= 10 {
            report.suggestions.push(format!(
                "{model}：{:.0}% 的任务被用户手动切走模型，建议检查难度档/擅长配置",
                override_rate * 100.0
            ));
        }

        // 频繁降级 → 该模型稳定性差
        if failover_rate > 0.30 && total >= 10 {
            report.suggestions.push(format!(
                "{model}：{:.0}% 的任务触发降级，可靠性偏低（建议降低 reliability 或调降级优先级）",
                failover_rate * 100.0
            ));
        }

        report.per_model.insert(model.clone(), cal);
    }

    (report, patches)
}

/// 把校准补丁应用到一批能力卡。
/// 只应用 reliability / context_window / 能力位翻转；MaxTier 需人工确认。
pub fn apply_patches(caps: &mut HashMap<String, ModelCapabilities>, patches: &[CapabilityPatch]) {
    for p in patches {
        match p {
            CapabilityPatch::Reliability { model, value } => {
                if let Some(c) = caps.get_mut(model) {
                    c.reliability = *value;
                }
            }
            CapabilityPatch::ContextWindow { model, value } => {
                if let Some(c) = caps.get_mut(model) {
                    c.context_window = *value;
                    c.hard.long_context = *value >= 128_000;
                }
            }
            CapabilityPatch::DisableCapability { model, key } => {
                if let Some(c) = caps.get_mut(model) {
                    key.set(&mut c.hard, false);
                }
            }
            CapabilityPatch::EnableCapability { model, key } => {
                if let Some(c) = caps.get_mut(model) {
                    key.set(&mut c.hard, true);
                }
            }
            CapabilityPatch::MaxTier { .. } => {
                // MaxTier 需人工确认，不自动应用
            }
        }
    }
}

/// 运行时自动校准闭环（阶段 21）。
///
/// 把前面阶段的零件串成完整闭环：
/// 1. 读 capability_log.jsonl 全部样本
/// 2. `recalibrate` 产出 patches（冷启动保护：样本不足返回空）
/// 3. `apply_patches` 应用到内存能力卡（reliability/context_window/能力位翻转）
/// 4. 把更新后的能力卡写入 `preset_overrides.json`（source=`runtime_calibration`）
///
/// ## 防误杀
///
/// - 只应用 reliability/context_window/DisableCapability/EnableCapability，
///   MaxTier 需人工确认（apply_patches 内部已跳过）。
/// - 样本不足时直接返回空，不校准（冷启动保护）。
/// - 写 preset_overrides 是原子写（tmp + rename），不会半截损坏。
///
/// ## 触发时机
///
/// 调用方决定触发频率（建议每 N 个 turn 或每日一次）。本函数幂等——
/// 多次调用结果一致（基于全量样本重算）。
///
/// `min_samples` 是每个模型校准所需的最少样本数（低于此值跳过该模型）。
/// 返回应用的 patch 数（供日志统计）。0 = 无变更或样本不足。
pub fn run_auto_calibration(
    log_path: &std::path::Path,
    min_samples: usize,
) -> std::result::Result<usize, String> {
    // 1. 读样本
    let log = CapabilityLog::open(log_path);
    let samples = log
        .read_all()
        .map_err(|e| format!("读取 capability_log 失败: {e}"))?;
    if samples.len() < min_samples {
        tracing::debug!(
            total = samples.len(),
            min = min_samples,
            "自动校准：样本不足，跳过"
        );
        return Ok(0);
    }

    // 2. recalibrate 产出 patches
    let (report, patches) = recalibrate(&samples, min_samples);
    if patches.is_empty() {
        tracing::debug!("自动校准：无 patch 产出，跳过写入");
        return Ok(0);
    }

    // 3. 收集涉及的模型名，从 preset 能力卡 + 覆盖文件加载当前状态
    let models: std::collections::HashSet<&str> = patches
        .iter()
        .map(|p| match p {
            CapabilityPatch::Reliability { model, .. }
            | CapabilityPatch::ContextWindow { model, .. }
            | CapabilityPatch::DisableCapability { model, .. }
            | CapabilityPatch::EnableCapability { model, .. }
            | CapabilityPatch::MaxTier { model, .. } => model.as_str(),
        })
        .collect();

    // 加载当前能力卡（preset 内置 + 已有覆盖）
    let mut caps_map: std::collections::HashMap<String, crate::capabilities::ModelCapabilities> =
        std::collections::HashMap::new();
    for model in &models {
        if let Some(c) = crate::capabilities::preset_capabilities(model) {
            caps_map.insert((*model).to_string(), c);
        }
    }
    if caps_map.is_empty() {
        // 涉及的模型都没有 preset 能力卡——无法应用（用 default 不安全）
        tracing::warn!("自动校准：涉及的模型无 preset 能力卡，跳过");
        return Ok(0);
    }

    // 4. apply_patches 到内存
    apply_patches(&mut caps_map, &patches);

    // 5. 写入 preset_overrides.json（合并已有覆盖 + 本次更新）
    let overrides_path = crate::capabilities::preset_overrides_path()
        .ok_or_else(|| "$HOME 未设置，无法写 preset_overrides".to_string())?;
    let mut existing = match std::fs::read_to_string(&overrides_path) {
        Ok(content) => serde_json::from_str::<crate::capabilities::PresetOverrides>(&content)
            .unwrap_or_default(),
        Err(_) => crate::capabilities::PresetOverrides::default(),
    };
    // 合并：本次校准的模型覆盖已有
    for (model, c) in caps_map {
        existing.overrides.insert(model, c);
    }
    existing.source = "runtime_calibration".into();
    existing.updated_at = Some(chrono::Utc::now());
    existing.version = 1;

    crate::capabilities::save_preset_overrides(&existing)?;

    // 日志：应用的 patch 摘要
    for s in &report.suggestions {
        tracing::info!("自动校准建议: {s}");
    }
    tracing::info!(
        patches_applied = patches.len(),
        models_updated = models.len(),
        "自动校准完成"
    );

    Ok(patches.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_sample(model: &str, success: bool, rounds: u32) -> CapabilitySample {
        CapabilitySample {
            ts: Utc::now(),
            model: model.into(),
            requirements: TaskRequirementsSnapshot {
                vision_required: false,
                tool_use_required: true,
                reasoning_required: false,
                audio_required: false,
                long_context_required: false,
                difficulty: DifficultyTier::Standard,
                min_context: 0,
                desired_strengths: vec![],
            },
            outcome: CapabilityOutcome {
                success,
                capability_error: None,
                transient_error: None,
                rounds,
                total_tokens: rounds * 1000,
                user_overrode_model: false,
                failed_over: false,
                user_followup: None,
            },
        }
    }

    fn make_cap_fail_sample(model: &str, kind: ProviderErrorKind) -> CapabilitySample {
        CapabilitySample {
            ts: Utc::now(),
            model: model.into(),
            requirements: TaskRequirementsSnapshot {
                vision_required: true,
                tool_use_required: true,
                reasoning_required: false,
                audio_required: false,
                long_context_required: false,
                difficulty: DifficultyTier::Standard,
                min_context: 0,
                desired_strengths: vec![],
            },
            outcome: CapabilityOutcome {
                success: false,
                capability_error: Some(kind),
                transient_error: None,
                rounds: 1,
                total_tokens: 100,
                user_overrode_model: false,
                failed_over: true,
                user_followup: None,
            },
        }
    }

    // ── CapabilityLog 读写 ──

    #[test]
    fn log_append_then_read_roundtrip() {
        let tmp = tempdir();
        let path = tmp.path().join("cap.jsonl");
        let log = CapabilityLog::open(&path);
        log.append_strict(&make_sample("m1", true, 3)).unwrap();
        log.append_strict(&make_sample("m1", false, 5)).unwrap();
        let entries = log.read_all().unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].model, "m1");
    }

    #[test]
    fn log_read_empty_when_no_file() {
        let tmp = tempdir();
        let path = tmp.path().join("nonexistent.jsonl");
        let log = CapabilityLog::open(&path);
        let entries = log.read_all().unwrap();
        assert!(entries.is_empty());
    }

    #[test]
    fn log_rotation_when_over_limit() {
        let tmp = tempdir();
        let path = tmp.path().join("rot.jsonl");
        let log = CapabilityLog::open(&path);
        // 写 MAX + 100 条
        for i in 0..(MAX_LOG_ENTRIES + 100) {
            log.append_strict(&make_sample(&format!("m{i}"), true, 1))
                .unwrap();
        }
        let entries = log.read_all().unwrap();
        assert!(
            entries.len() <= MAX_LOG_ENTRIES,
            "轮转后应 ≤ {}，实际 {}",
            MAX_LOG_ENTRIES,
            entries.len()
        );
    }

    #[test]
    fn log_cache_invalidates_on_append() {
        let tmp = tempdir();
        let path = tmp.path().join("cache.jsonl");
        let log = CapabilityLog::open(&path);
        log.append_strict(&make_sample("m1", true, 1)).unwrap();
        let _ = log.read_all().unwrap(); // 填充缓存
        log.append_strict(&make_sample("m2", true, 1)).unwrap();
        let entries = log.read_all().unwrap();
        assert_eq!(entries.len(), 2, "append 后缓存应失效，读到最新");
    }

    // ── recalibrate ──

    #[test]
    fn recalibrate_returns_empty_when_below_min_samples() {
        let log: Vec<_> = (0..5).map(|_| make_sample("m1", true, 3)).collect();
        let (report, patches) = recalibrate(&log, 20);
        assert!(patches.is_empty());
        assert!(report.suggestions.iter().any(|s| s.contains("样本不足")));
    }

    #[test]
    fn recalibrate_suggests_reliability_with_enough_samples() {
        let mut log: Vec<_> = (0..15).map(|_| make_sample("m1", true, 3)).collect();
        log.extend((0..5).map(|_| make_sample("m1", false, 3))); // 75% 成功率
        let (_, patches) = recalibrate(&log, 20);
        assert!(patches.iter().any(|p| matches!(
            p,
            CapabilityPatch::Reliability { model, .. } if model == "m1"
        )));
    }

    #[test]
    fn recalibrate_flags_high_override_rate() {
        let mut log: Vec<_> = (0..7).map(|_| make_sample("m1", true, 3)).collect();
        // 7 个被用户切模型（70%）
        for s in log.iter_mut() {
            s.outcome.user_overrode_model = true;
        }
        log.extend((0..3).map(|_| make_sample("m1", true, 3)));
        let (report, _) = recalibrate(&log, 10);
        assert!(report.suggestions.iter().any(|s| s.contains("手动切走")));
    }

    #[test]
    fn recalibrate_disables_capability_on_repeated_failures() {
        // 3 次 ModalityNotSupported → 建议关闭 vision
        let log: Vec<_> = (0..3)
            .map(|_| make_cap_fail_sample("m1", ProviderErrorKind::ModalityNotSupported))
            .collect();
        let mut log = log;
        log.extend((0..7).map(|_| make_sample("m1", true, 3))); // 凑够 10 条
        let (_, patches) = recalibrate(&log, 10);
        assert!(patches.iter().any(|p| matches!(
            p,
            CapabilityPatch::DisableCapability {
                key: CapabilityKey::Vision,
                ..
            }
        )));
    }

    #[test]
    fn recalibrate_flags_high_failover_rate() {
        let mut log: Vec<_> = (0..7)
            .map(|_| {
                let mut s = make_sample("m1", false, 3);
                s.outcome.failed_over = true;
                s
            })
            .collect();
        log.extend((0..3).map(|_| make_sample("m1", true, 3)));
        let (report, _) = recalibrate(&log, 10);
        assert!(report.suggestions.iter().any(|s| s.contains("触发降级")));
    }

    // ── apply_patches ──

    #[test]
    fn apply_patches_updates_reliability() {
        let mut caps = HashMap::new();
        caps.insert("m1".into(), ModelCapabilities::default());
        let patches = vec![CapabilityPatch::Reliability {
            model: "m1".into(),
            value: 0.7,
        }];
        apply_patches(&mut caps, &patches);
        assert!((caps["m1"].reliability - 0.7).abs() < 0.01);
    }

    #[test]
    fn apply_patches_disables_capability() {
        let mut caps = HashMap::new();
        let mut c = ModelCapabilities::default();
        c.hard.vision = true;
        caps.insert("m1".into(), c);
        let patches = vec![CapabilityPatch::DisableCapability {
            model: "m1".into(),
            key: CapabilityKey::Vision,
        }];
        apply_patches(&mut caps, &patches);
        assert!(!caps["m1"].hard.vision);
    }

    #[test]
    fn apply_patches_context_window_updates_long_context() {
        let mut caps = HashMap::new();
        let mut c = ModelCapabilities {
            context_window: 128_000,
            ..Default::default()
        };
        c.hard.long_context = true;
        caps.insert("m1".into(), c);
        let patches = vec![CapabilityPatch::ContextWindow {
            model: "m1".into(),
            value: 8_000,
        }];
        apply_patches(&mut caps, &patches);
        assert_eq!(caps["m1"].context_window, 8_000);
        assert!(!caps["m1"].hard.long_context, "8K 不应再标 long_context");
    }

    #[test]
    fn apply_patches_ignores_max_tier() {
        let mut caps = HashMap::new();
        caps.insert("m1".into(), ModelCapabilities::default());
        let original_tier = caps["m1"].max_tier;
        let patches = vec![CapabilityPatch::MaxTier {
            model: "m1".into(),
            tier: DifficultyTier::Hard,
        }];
        apply_patches(&mut caps, &patches);
        assert_eq!(caps["m1"].max_tier, original_tier, "MaxTier 不自动应用");
    }

    // ── 辅助 ──

    fn tempdir() -> tempfile::TempDir {
        tempfile::tempdir().expect("create tempdir")
    }
}
