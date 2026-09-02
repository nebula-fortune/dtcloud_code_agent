//! 能力卡数据模型：能力卡、证据、难度分层与覆盖结构。
//! preset 查询与覆盖文件 IO 留在 [`super`]。

use serde::{Deserialize, Serialize};

/// 3. **运行时实测**（阶段 6 的 Evidence + 阶段 8 的校准，最可信）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCapabilities {
    /// 硬性能力开关——门控用，不满足即一票否决。
    pub hard: HardCapabilities,
    /// 软性擅长任务类型——打分用，影响排序而非过滤。
    #[serde(default)]
    pub strengths: Vec<TaskStrength>,
    /// 这个模型最多能扛多难的活。难度路由据此过滤。
    pub max_tier: DifficultyTier,
    /// 相对成本档：1=最便宜（flash 类）… 5=最贵（opus 类）。
    /// 降级链优先用成本低的；同分时成本低的优先。
    pub cost_tier: u8,
    /// 已知稳定性 0.0-1.0（实测成功率）。降级链里稳定性低的排后面。
    /// 新 preset 给保守初值（0.9），运行时校准会修正。
    pub reliability: f32,
    /// 最大上下文窗口（tokens）。决定能否塞下大重构的完整上下文。
    pub context_window: u32,
    /// 最大输出 tokens。
    pub max_output: u32,
    /// 每个能力点的来源 + 置信度 + 观察次数（防误杀的第 3 层保险）。
    #[serde(default)]
    pub evidence: CapabilityEvidence,
}

impl Default for ModelCapabilities {
    /// 保守默认值：什么都"不支持"、standard 档、成本 3、稳定性 0.9。
    /// 用于未知自定义模型（preset 表查不到的）——降级到"按 cost_tier
    /// 排序"的保守策略，不假设任何能力。
    fn default() -> Self {
        Self {
            hard: HardCapabilities::default(),
            strengths: Vec::new(),
            max_tier: DifficultyTier::Standard,
            cost_tier: 3,
            reliability: 0.9,
            context_window: 8_000,
            max_output: 4_000,
            evidence: CapabilityEvidence::default(),
        }
    }
}

/// 能力点的来源标记。决定该能力声明有多可信。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum EvidenceSource {
    /// 代码内置 preset（开发者维护，可信度高）。
    #[default]
    Preset,
    /// LLM 查询填充（阶段 7 的 probe_via_llm，带 confidence，可信度中）。
    LlmProbe,
    /// 用户在 toml/交互配置里手填（可信度高，但可能过时）。
    UserManual,
    /// 运行时实测验证（阶段 6/8，最可信——真实调用证明过）。
    RuntimeVerified,
}

impl std::fmt::Display for EvidenceSource {
    /// 蛇形名（与 serde rename_all 一致），供 models_cmd 等格式化输出。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Preset => f.write_str("preset"),
            Self::LlmProbe => f.write_str("llm_probe"),
            Self::UserManual => f.write_str("user_manual"),
            Self::RuntimeVerified => f.write_str("runtime_verified"),
        }
    }
}

/// 单个能力点的证据：来源 + 置信度 + 成功/失败计数。
///
/// 阈值翻转 + 成功回滚的状态都靠这里的计数器驱动。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub source: EvidenceSource,
    /// 置信度 0.0-1.0。preset=1.0，LLM 查询看模型自信度，实测翻盘=0.6。
    pub confidence: f32,
    /// 运行时成功调用次数（任何调用成功都 +1）。
    #[serde(default)]
    pub success_count: u32,
    /// 运行时能力失败次数（**只有 is_capability_issue 的错误**才计入；
    /// RateLimited/Network/Balance 绝不计入——这是防误杀的核心）。
    #[serde(default)]
    pub failure_count: u32,
    /// 翻转阈值：连续失败达此值才翻转能力位。默认 3，防单次抖动误杀。
    pub flip_threshold: u32,
}

impl Default for Evidence {
    fn default() -> Self {
        Self {
            source: EvidenceSource::Preset,
            confidence: 1.0,
            success_count: 0,
            failure_count: 0,
            flip_threshold: 3,
        }
    }
}

/// 能力点的键——对应 `HardCapabilities` 的每个布尔位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityKey {
    Vision,
    ToolUse,
    Reasoning,
    CodeInterpreter,
    Audio,
    LongContext,
}

impl CapabilityKey {
    /// 从 `HardCapabilities` 读对应位。
    #[must_use]
    pub fn get(self, hc: &HardCapabilities) -> bool {
        match self {
            Self::Vision => hc.vision,
            Self::ToolUse => hc.tool_use,
            Self::Reasoning => hc.reasoning,
            Self::CodeInterpreter => hc.code_interpreter,
            Self::Audio => hc.audio,
            Self::LongContext => hc.long_context,
        }
    }

    /// 写 `HardCapabilities` 的对应位。
    pub fn set(self, hc: &mut HardCapabilities, val: bool) {
        match self {
            Self::Vision => hc.vision = val,
            Self::ToolUse => hc.tool_use = val,
            Self::Reasoning => hc.reasoning = val,
            Self::CodeInterpreter => hc.code_interpreter = val,
            Self::Audio => hc.audio = val,
            Self::LongContext => hc.long_context = val,
        }
    }
}

impl std::fmt::Display for CapabilityKey {
    /// 蛇形名（与 serde rename_all 一致），供校准报告格式化。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Vision => f.write_str("vision"),
            Self::ToolUse => f.write_str("tool_use"),
            Self::Reasoning => f.write_str("reasoning"),
            Self::CodeInterpreter => f.write_str("code_interpreter"),
            Self::Audio => f.write_str("audio"),
            Self::LongContext => f.write_str("long_context"),
        }
    }
}

/// 能力卡的证据集合——每个能力点一份 `Evidence`。
///
/// 存在 `HashMap<CapabilityKey, Evidence>` 里，只记录"有过运行时观察"的能力点。
/// preset 预置的能力点不进 map（用 `EvidenceSource::Preset` 默认值），
/// 只在运行时首次失败/成功时才为该点建立 entry。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CapabilityEvidence {
    #[serde(default)]
    pub points: std::collections::HashMap<CapabilityKey, Evidence>,
}

impl ModelCapabilities {
    /// 记录一次能力失败。
    ///
    /// **防误杀核心**：调用方必须保证只有 `ProviderErrorKind::is_capability_issue()=true`
    /// 的错误才调这个方法（降级链已做此过滤）。RateLimited/Network/Balance 绝不进这里。
    ///
    /// 连续失败 ≥ `flip_threshold` 且当前能力位为 true 时，翻转为 false
    /// （降置信度到 0.6，标记 `RuntimeVerified`）。返回 `true` 表示发生了翻转。
    pub fn record_capability_failure(&mut self, key: CapabilityKey) -> bool {
        let ev = self.evidence.points.entry(key).or_default();
        ev.failure_count += 1;
        ev.success_count = 0; // 连续失败计数（成功会清零）
        let flipped = ev.failure_count >= ev.flip_threshold && key.get(&self.hard);
        if flipped {
            key.set(&mut self.hard, false);
            ev.confidence = 0.6;
            ev.source = EvidenceSource::RuntimeVerified;
        }
        flipped
    }

    /// 记录一次能力成功——重置失败计数，连续成功可恢复能力位。
    ///
    /// 这是防误杀的"回滚"机制：即使之前误翻转了 vision=false（比如某天图片
    /// 接口临时抽风连续失败 3 次），只要后续图片任务在别的模型上成功、用户
    /// 手动切回来试也成功了，连续成功 3 次就会自动恢复 vision=true。
    pub fn record_capability_success(&mut self, key: CapabilityKey) {
        let ev = self.evidence.points.entry(key).or_default();
        ev.success_count += 1;
        ev.failure_count = 0; // 成功清零失败计数
                              // 之前被翻转为 false，连续成功 ≥3 次 → 恢复
        if ev.success_count >= 3 && !key.get(&self.hard) {
            key.set(&mut self.hard, true);
            ev.confidence = 0.7;
            ev.source = EvidenceSource::RuntimeVerified;
        }
    }

    /// 记录一次任意调用成功（非特定能力点）——用于刷新 reliability。
    /// reliability 是整体稳定性指标，任何成功调用都应刷新。
    pub fn record_reliability_success(&mut self) {
        // 用指数移动平均更新 reliability（新值权重 0.1）
        self.reliability = self.reliability * 0.9 + 1.0 * 0.1;
    }

    /// 记录一次调用失败（非能力问题，如网络/限流）——轻微降 reliability。
    /// 注意：这不翻转任何能力位，只影响 reliability 数值。
    pub fn record_reliability_failure(&mut self) {
        self.reliability *= 0.9;
    }
}

/// 硬性能力开关。每个布尔位是独立的"门控维度"。
///
/// `vision` 是其中之一——以前 `ProviderPreset` 只有这一个布尔，现在它
/// 和 tool_use / reasoning 等平级，路由逻辑统一查 `hard.<field>`，
/// 消除了 `vision.rs` 的特例硬编码。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardCapabilities {
    /// 支持图片输入（VL 多模态）。对应"发图片"场景的门控。
    #[serde(default)]
    pub vision: bool,
    /// 支持 function calling / 工具调用。agent 几乎总是需要这个。
    #[serde(default)]
    pub tool_use: bool,
    /// 有推理/思维链能力（reasoner 类模型，如 deepseek-reasoner）。
    #[serde(default)]
    pub reasoning: bool,
    /// 支持代码执行沙箱（部分模型有，预留）。
    #[serde(default)]
    pub code_interpreter: bool,
    /// 支持音频输入（预留）。
    #[serde(default)]
    pub audio: bool,
    /// 上下文窗口 ≥128K（long_context 标记）。
    #[serde(default)]
    pub long_context: bool,
}

/// 软性擅长任务类型。用于能力漏斗的"打分"阶段（排序，非过滤）。
///
/// 与 `model_routing.rs` 的旧 `TaskCategory`（plan/code/review/explain）
/// 兼容并扩展——新增 Debug/Refactor/Security/DtCloud。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStrength {
    /// 设计、架构、方案。
    Plan,
    /// 写代码、改代码（通用编程）。
    Code,
    /// 审查、审计。
    Review,
    /// 解释、问答。
    Explain,
    /// 调试、定位 bug。
    Debug,
    /// 重构、优化结构（跨文件、高难度）。
    Refactor,
    /// 安全分析。
    Security,
    /// DTCloud 模块开发（项目特定）。
    DtCloud,
}

/// 难度档。任务难度和模型能力上限都用这个枚举。
///
/// 排序：`Trivial < Standard < Hard`。模型 `max_tier` 不够任务难度时，
/// 漏斗会扣分或排除（trivial 模型干 hard 活会翻车）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DifficultyTier {
    /// 最简单：git commit/push、lint、改名、格式化。flash 类够用。
    Trivial,
    /// 常规：功能开发、修 bug、写接口。主力模型。
    #[default]
    Standard,
    /// 最难：系统重构、架构设计、跨模块迁移。需要 reasoner / 大模型。
    Hard,
}

impl DifficultyTier {
    /// 数值化（用于比较和算分）。
    #[must_use]
    pub fn as_u8(self) -> u8 {
        match self {
            Self::Trivial => 0,
            Self::Standard => 1,
            Self::Hard => 2,
        }
    }
}

impl std::fmt::Display for DifficultyTier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Trivial => f.write_str("trivial"),
            Self::Standard => f.write_str("standard"),
            Self::Hard => f.write_str("hard"),
        }
    }
}

impl std::fmt::Display for TaskStrength {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::Plan => "plan",
            Self::Code => "code",
            Self::Review => "review",
            Self::Explain => "explain",
            Self::Debug => "debug",
            Self::Refactor => "refactor",
            Self::Security => "security",
            Self::DtCloud => "dtcloud",
        };
        f.write_str(s)
    }
}

/// preset 覆盖文件结构——`~/.dtcloud-code/preset_overrides.json`。
///
/// 用于解决"供应商定期更新模型导致代码内置 preset 过时"的问题：
/// 远程更新或运行时校准把修正后的能力卡写入此文件，`preset_capabilities`
/// 查询时优先用它，无需改代码。
///
/// 格式：
/// ```json
/// {
///   "version": 1,
///   "updated_at": "2026-08-02T12:00:00Z",
///   "source": "runtime_calibration",
///   "overrides": {
///     "glm-4": { "vision": true, "context_window": 256000, ... }
///   }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetOverrides {
    /// 覆盖文件格式版本（向后兼容用）。
    pub version: u32,
    /// 最后更新时间。
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
    /// 覆盖来源：`"runtime_calibration"` / `"remote_update"` / `"user_manual"`。
    #[serde(default)]
    pub source: String,
    /// 模型名 → 覆盖的能力卡（只覆盖存在的字段，缺省用内置 preset 填充）。
    pub overrides: std::collections::HashMap<String, ModelCapabilities>,
}

impl Default for PresetOverrides {
    fn default() -> Self {
        Self {
            version: 1,
            updated_at: None,
            source: String::new(),
            overrides: std::collections::HashMap::new(),
        }
    }
}
