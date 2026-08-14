//! Model Capabilities —— 结构化能力卡。
//!
//! 把原来 `ProviderPreset` 里单一的 `vision: bool` 升级成完整权能描述，
//! 消除 `vision.rs` 的硬编码特例。能力卡是漏斗式路由、降级链排序、
//! 运行时校准三者的共同决策基础。
//!
//! ## 设计原则
//!
//! - **硬性能力**（`HardCapabilities`）：门控用，任一不满足即排除候选。
//!   如"发图片必须 vision=true"。
//! - **软性擅长**（`strengths`）：打分用，影响排序而非过滤。
//! - **难度上限**（`max_tier`）：这个模型最多能扛多难的活。
//! - **运维特性**（`cost_tier` / `reliability`）：降级链排序依据。
//! - **来源标记**（`Evidence`）：能力点的来源 + 置信度，供防误杀的
//!   "阈值翻转 + 成功回滚"使用（阶段 6 实现）。

use serde::{Deserialize, Serialize};

/// 模型能力卡。
///
/// 一个模型的完整权能描述。来源有三（按可信度递减）：
/// 1. **preset 预置**（代码内置，开发者维护）
/// 2. **LLM 查询填充**（阶段 7 的 `probe_via_llm`，带 confidence）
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

/// 解析 preset 覆盖文件路径：`$HOME/.dtcloud-code/preset_overrides.json`。
/// `$HOME` 未设置时返回 None（测试隔离）。
#[must_use]
pub fn preset_overrides_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        std::path::PathBuf::from(home)
            .join(".dtcloud-code")
            .join("preset_overrides.json"),
    )
}

/// 读取覆盖文件（best-effort：文件不存在/损坏返回空默认，不报错）。
/// 用 OnceCell 缓存，避免每次 `preset_capabilities` 都读盘。
fn load_preset_overrides() -> &'static PresetOverrides {
    static CACHED: once_cell::sync::OnceCell<PresetOverrides> = once_cell::sync::OnceCell::new();
    CACHED.get_or_init(|| {
        let Some(path) = preset_overrides_path() else {
            return PresetOverrides::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => PresetOverrides::default(), // 文件不存在 = 正常（没覆盖）
        }
    })
}

/// 写入覆盖文件（原子写：先写 tmp 再 rename，避免半截写损坏）。
/// `source` 标记覆盖来源（runtime_calibration / remote_update / user_manual）。
pub fn save_preset_overrides(overrides: &PresetOverrides) -> std::result::Result<(), String> {
    let path = preset_overrides_path()
        .ok_or_else(|| "$HOME 未设置，无法定位 preset_overrides.json".to_string())?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let json = serde_json::to_string_pretty(overrides).map_err(|e| format!("序列化失败: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| format!("写入 tmp 失败: {e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("rename 失败: {e}"))?;
    Ok(())
}

/// 内置预设能力卡——按 preset 名查。
///
/// 与 `provider_presets.rs::get_preset` 对齐：每个已知 preset 在这里有
/// 对应的能力描述。查不到的返回 `None`，调用方退化为保守默认（阶段 4
/// 的漏斗会用 `ModelCapabilities::default()`）。
///
/// **版本化（阶段 16）**：优先查 `preset_overrides.json`（远程更新/运行时
/// 校准写入），其次用代码内置 preset。这让供应商更新模型后不用改代码
/// 就能刷新能力卡。
///
/// 注意：这里的值是"开发者维护的初值"，运行时校准（阶段 6/8）会基于
/// 实测修正它们（尤其 reliability 和 context_window）。
#[must_use]
pub fn preset_capabilities(name: &str) -> Option<ModelCapabilities> {
    // 1. 优先查覆盖文件（阶段 16 版本化）
    let overrides = load_preset_overrides();
    if let Some(caps) = overrides.overrides.get(name) {
        return Some(caps.clone());
    }
    // 2. 回退到代码内置 preset
    builtin_preset_capabilities(name)
}

/// 代码内置 preset（不含覆盖文件逻辑）。供 `preset_capabilities` 内部
/// 和测试直接调用。
#[must_use]
fn builtin_preset_capabilities(name: &str) -> Option<ModelCapabilities> {
    // 局部构造辅助，减少重复样板。
    // 字段顺序：hard, strengths, max_tier, cost_tier, reliability, ctx, max_out
    let caps = |vision: bool,
                tool: bool,
                reasoning: bool,
                long_ctx: bool,
                strengths: &[TaskStrength],
                tier: DifficultyTier,
                cost: u8,
                rel: f32,
                ctx: u32,
                out: u32| ModelCapabilities {
        hard: HardCapabilities {
            vision,
            tool_use: tool,
            reasoning,
            long_context: long_ctx,
            code_interpreter: false,
            audio: false,
        },
        strengths: strengths.to_vec(),
        max_tier: tier,
        cost_tier: cost,
        reliability: rel,
        context_window: ctx,
        max_output: out,
        evidence: CapabilityEvidence::default(),
    };

    use TaskStrength::*;
    Some(match name {
        // ── DeepSeek ──
        "deepseek-chat" => caps(
            false,
            true,
            false,
            false,
            &[Code, Debug, DtCloud],
            DifficultyTier::Standard,
            2,
            0.95,
            64_000,
            8_000,
        ),
        "deepseek-reasoner" => caps(
            false,
            true,
            true,
            false,
            &[Plan, Refactor, Debug],
            DifficultyTier::Hard,
            3,
            0.90,
            64_000,
            8_000,
        ),
        "deepseek-vl2" => caps(
            true,
            true,
            false,
            false,
            &[Code, Debug],
            DifficultyTier::Standard,
            2,
            0.93,
            64_000,
            8_000,
        ),

        // ── 智谱 GLM ──
        "glm-4" => caps(
            false,
            true,
            false,
            true,
            &[Code, Explain, DtCloud],
            DifficultyTier::Standard,
            2,
            0.93,
            128_000,
            4_000,
        ),
        "glm-4-flash" => caps(
            false,
            true,
            false,
            true,
            &[Code, Explain],
            DifficultyTier::Trivial,
            1,
            0.97,
            128_000,
            4_000,
        ), // flash 反而更稳（不思考）
        "glm-4v" => caps(
            true,
            true,
            false,
            true,
            &[Code, Explain, DtCloud],
            DifficultyTier::Standard,
            2,
            0.92,
            128_000,
            4_000,
        ),

        // ── 通义千问 ──
        "qwen-turbo" => caps(
            false,
            true,
            false,
            false,
            &[Code, Explain],
            DifficultyTier::Trivial,
            1,
            0.95,
            8_000,
            2_000,
        ),
        "qwen-plus" => caps(
            false,
            true,
            false,
            true,
            &[Code, DtCloud, Debug],
            DifficultyTier::Standard,
            2,
            0.94,
            128_000,
            8_000,
        ),
        "qwen-vl-plus" => caps(
            true,
            true,
            false,
            true,
            &[Code, Explain],
            DifficultyTier::Standard,
            2,
            0.92,
            128_000,
            8_000,
        ),

        // ── Claude（原生多模态）──
        "claude" => caps(
            true,
            true,
            true,
            true,
            &[Plan, Code, Review, Refactor, Security],
            DifficultyTier::Hard,
            5,
            0.93,
            200_000,
            8_000,
        ),

        // ── 本地 ──
        "ollama" => caps(
            false,
            true,
            false,
            false,
            &[Code],
            DifficultyTier::Standard,
            1,
            0.85,
            8_000,
            4_000,
        ), // 本地稳定性看硬件，给保守值
        "siliconflow" => caps(
            false,
            true,
            false,
            false,
            &[Code, Explain],
            DifficultyTier::Standard,
            1,
            0.90,
            32_000,
            4_000,
        ),

        // ── 国内常用大模型供应商 ──
        // MiniMax(MiniMax Tech) MiniMax-M3: 原生多模态(图/视频) + 工具调用 +
        // Interleaved Thinking,官方模型概览标注 1M 上下文。
        "MiniMax" => caps(
            true, // vision
            true, // tool_use
            true, // reasoning
            true, // long_context (>=128K)
            &[Plan, Code, Review, Refactor, DtCloud],
            DifficultyTier::Hard,
            4, // cost_tier: 旗舰价位
            0.93,
            1_000_000,
            8_000,
        ),
        // MiniMax Anthropic API 兼容端点。
        "minimax-m3" => caps(
            true, // vision: M3 支持图片/视频
            true, // tool_use
            true, // reasoning: adaptive thinking
            true, // long_context: 1M
            &[Plan, Code, Review, Refactor, DtCloud],
            DifficultyTier::Hard,
            4,
            0.93,
            1_000_000,
            8_000,
        ),
        "minimax-m2.7" => caps(
            false, // vision: M2.x 不支持图片/视频
            true,  // tool_use
            true,  // reasoning: thinking 无法关闭
            true,  // long_context: 204.8K
            &[Plan, Refactor, Debug],
            DifficultyTier::Hard,
            4,
            0.92,
            204_800,
            8_000,
        ),
        "minimax-m2.7-highspeed" => caps(
            false,
            true,
            true,
            true,
            &[Plan, Refactor, Debug],
            DifficultyTier::Hard,
            4,
            0.92,
            204_800,
            8_000,
        ),
        "minimax-m2.5" => caps(
            false,
            true,
            true,
            true,
            &[Code, Debug, DtCloud, Refactor],
            DifficultyTier::Standard,
            3,
            0.93,
            204_800,
            8_000,
        ),
        "minimax-m2.5-highspeed" => caps(
            false,
            true,
            true,
            true,
            &[Code, Debug, Refactor],
            DifficultyTier::Standard,
            3,
            0.92,
            204_800,
            8_000,
        ),
        "minimax-m2.1" => caps(
            false,
            true,
            true,
            true,
            &[Code, Debug, DtCloud],
            DifficultyTier::Standard,
            3,
            0.92,
            204_800,
            8_000,
        ),
        "minimax-m2.1-highspeed" => caps(
            false,
            true,
            true,
            true,
            &[Code, Debug],
            DifficultyTier::Standard,
            3,
            0.91,
            204_800,
            8_000,
        ),
        "minimax-m2" => caps(
            false,
            true,
            true,
            true,
            &[Code, Debug, DtCloud],
            DifficultyTier::Standard,
            2,
            0.92,
            204_800,
            8_000,
        ),
        // 小米 MiMo mimo-v2.5-pro: 支持工具调用 + thinking,文档未列 VL 多模态。
        "MiMo" => caps(
            false, // vision (未确认)
            true,  // tool_use
            true,  // reasoning (thinking)
            false, // long_context
            &[Code, Debug, DtCloud, Explain],
            DifficultyTier::Standard,
            2,
            0.90,
            64_000,
            8_000,
        ),

        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_chat_has_expected_capabilities() {
        let c = preset_capabilities("deepseek-chat").unwrap();
        assert!(c.hard.tool_use);
        assert!(!c.hard.vision);
        assert!(!c.hard.reasoning);
        assert_eq!(c.max_tier, DifficultyTier::Standard);
        assert_eq!(c.cost_tier, 2);
        assert!(c.strengths.contains(&TaskStrength::Code));
    }

    #[test]
    fn glm_flash_is_trivial_tier_cheapest() {
        // 你举的"git commit 用 flash"场景对应的能力卡
        let c = preset_capabilities("glm-4-flash").unwrap();
        assert_eq!(c.max_tier, DifficultyTier::Trivial);
        assert_eq!(c.cost_tier, 1); // 最便宜
        assert!(c.reliability > 0.95); // flash 反而更稳
        assert!(c.hard.tool_use);
        assert!(!c.hard.vision);
    }

    #[test]
    fn claude_is_hard_tier_most_capable() {
        // 你举的"大型重构用强模型"场景对应的能力卡
        let c = preset_capabilities("claude").unwrap();
        assert_eq!(c.max_tier, DifficultyTier::Hard);
        assert_eq!(c.cost_tier, 5); // 最贵
        assert!(c.hard.vision);
        assert!(c.hard.reasoning);
        assert!(c.hard.long_context);
        assert!(c.strengths.contains(&TaskStrength::Refactor));
        assert!(c.strengths.contains(&TaskStrength::Plan));
    }

    #[test]
    fn vision_models_all_marked_vision() {
        // 对齐原 provider_presets 的 test_vision_flag_set_correctly
        for name in &[
            "deepseek-vl2",
            "glm-4v",
            "qwen-vl-plus",
            "claude",
            "MiniMax",
            "minimax-m3",
        ] {
            let c = preset_capabilities(name).unwrap_or_else(|| panic!("{name} exists"));
            assert!(c.hard.vision, "{name} should be vision-capable");
        }
        for name in &[
            "deepseek-chat",
            "deepseek-reasoner",
            "glm-4",
            "glm-4-flash",
            "qwen-turbo",
            "qwen-plus",
            "ollama",
            "siliconflow",
            "MiMo",
        ] {
            let c = preset_capabilities(name).unwrap_or_else(|| panic!("{name} exists"));
            assert!(!c.hard.vision, "{name} should NOT be vision-capable");
        }
    }

    #[test]
    fn unknown_model_returns_none() {
        assert!(preset_capabilities("nonexistent-xyz").is_none());
    }

    #[test]
    fn default_caps_are_conservative() {
        let d = ModelCapabilities::default();
        assert!(!d.hard.vision); // 默认不假设任何能力
        assert!(!d.hard.tool_use);
        assert_eq!(d.max_tier, DifficultyTier::Standard);
    }

    #[test]
    fn difficulty_tier_ordering() {
        assert!(DifficultyTier::Hard > DifficultyTier::Standard);
        assert!(DifficultyTier::Standard > DifficultyTier::Trivial);
        assert_eq!(DifficultyTier::Trivial.as_u8(), 0);
        assert_eq!(DifficultyTier::Hard.as_u8(), 2);
    }

    #[test]
    fn all_presets_have_matching_capabilities() {
        // 对齐 provider_presets::list_presets，确保没有 preset 漏配能力卡。
        // 如果新增 preset 但忘了加能力卡，这里会失败。
        use crate::provider_presets::list_presets;
        for (name, _desc) in list_presets() {
            assert!(
                preset_capabilities(name).is_some(),
                "preset '{name}' 缺少能力卡定义——请在 preset_capabilities() 里补上"
            );
        }
    }

    #[test]
    fn strengths_serde_roundtrip() {
        let s = TaskStrength::Refactor;
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, "\"refactor\"");
        let back: TaskStrength = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn difficulty_serde_roundtrip() {
        for tier in [
            DifficultyTier::Trivial,
            DifficultyTier::Standard,
            DifficultyTier::Hard,
        ] {
            let json = serde_json::to_string(&tier).unwrap();
            let back: DifficultyTier = serde_json::from_str(&json).unwrap();
            assert_eq!(back, tier);
        }
    }

    // ── Evidence 阈值翻转 + 成功回滚单测（防误杀第 3 层）──

    fn caps_with_vision() -> ModelCapabilities {
        let mut c = ModelCapabilities::default();
        c.hard.vision = true;
        c
    }

    #[test]
    fn single_failure_does_not_flip_capability() {
        // 防误杀核心：单次失败不翻转（默认阈值 3），避免抖动误杀
        let mut c = caps_with_vision();
        let flipped = c.record_capability_failure(CapabilityKey::Vision);
        assert!(!flipped, "单次失败不应翻转");
        assert!(c.hard.vision, "vision 仍应为 true");
    }

    #[test]
    fn three_consecutive_failures_flip_capability() {
        let mut c = caps_with_vision();
        assert!(!c.record_capability_failure(CapabilityKey::Vision)); // 1
        assert!(!c.record_capability_failure(CapabilityKey::Vision)); // 2
        assert!(
            c.record_capability_failure(CapabilityKey::Vision),
            "第 3 次应翻转"
        );
        assert!(!c.hard.vision, "翻转后 vision=false");
        // 翻转后置信度降级
        let ev = c.evidence.points.get(&CapabilityKey::Vision).unwrap();
        assert_eq!(ev.source, EvidenceSource::RuntimeVerified);
        assert!((ev.confidence - 0.6).abs() < 0.01);
    }

    #[test]
    fn success_resets_failure_count() {
        // 成功一次清零失败计数，连续失败必须从头算
        let mut c = caps_with_vision();
        c.record_capability_failure(CapabilityKey::Vision); // 1
        c.record_capability_failure(CapabilityKey::Vision); // 2
        c.record_capability_success(CapabilityKey::Vision); // 清零
                                                            // 现在再失败 2 次不应翻转（计数从 0 重新开始）
        assert!(!c.record_capability_failure(CapabilityKey::Vision)); // 1
        assert!(
            !c.record_capability_failure(CapabilityKey::Vision),
            "成功清零后需重新累计 3 次"
        );
        assert!(c.hard.vision);
    }

    #[test]
    fn flipped_capability_recovers_after_three_successes() {
        // 成功回滚：被误翻转的 false，连续成功 3 次恢复为 true
        let mut c = caps_with_vision();
        // 先触发翻转
        for _ in 0..3 {
            c.record_capability_failure(CapabilityKey::Vision);
        }
        assert!(!c.hard.vision, "应已翻转为 false");
        // 连续成功 3 次恢复
        c.record_capability_success(CapabilityKey::Vision); // 1
        assert!(!c.hard.vision, "1 次成功不恢复");
        c.record_capability_success(CapabilityKey::Vision); // 2
        assert!(!c.hard.vision, "2 次成功不恢复");
        c.record_capability_success(CapabilityKey::Vision); // 3
        assert!(c.hard.vision, "3 次成功应恢复");
    }

    #[test]
    fn reliability_updates_on_success_and_failure() {
        let mut c = ModelCapabilities {
            reliability: 0.5,
            ..Default::default()
        };
        c.record_reliability_success();
        // EMA: 0.5*0.9 + 1.0*0.1 = 0.55
        assert!(
            (c.reliability - 0.55).abs() < 0.01,
            "成功后 reliability 应升"
        );
        c.record_reliability_failure();
        // EMA: 0.55*0.9 = 0.495
        assert!(
            (c.reliability - 0.495).abs() < 0.01,
            "失败后 reliability 应降"
        );
    }

    #[test]
    fn capability_key_get_set_roundtrip() {
        let mut hc = HardCapabilities::default();
        for key in [
            CapabilityKey::Vision,
            CapabilityKey::ToolUse,
            CapabilityKey::Reasoning,
            CapabilityKey::Audio,
            CapabilityKey::LongContext,
            CapabilityKey::CodeInterpreter,
        ] {
            assert!(!key.get(&hc), "默认全 false");
            key.set(&mut hc, true);
            assert!(key.get(&hc), "set true 后 get 应为 true");
        }
    }

    #[test]
    fn evidence_serde_roundtrip_preserves_counts() {
        let mut c = caps_with_vision();
        c.record_capability_failure(CapabilityKey::Vision);
        c.record_capability_failure(CapabilityKey::Vision);
        let json = serde_json::to_string(&c).unwrap();
        let back: ModelCapabilities = serde_json::from_str(&json).unwrap();
        let ev = back.evidence.points.get(&CapabilityKey::Vision).unwrap();
        assert_eq!(ev.failure_count, 2, "序列化应保留失败计数");
    }
}
