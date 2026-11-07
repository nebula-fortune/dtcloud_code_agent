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

/// 模型能力卡。
///
/// 一个模型的完整权能描述。来源有三（按可信度递减）：
/// 1. **preset 预置**（代码内置，开发者维护）
mod types;

pub use types::{
    CapabilityEvidence, CapabilityKey, DifficultyTier, Evidence, EvidenceSource, HardCapabilities,
    ModelCapabilities, PresetOverrides, TaskStrength,
};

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
        // ── DT-AI-Free 网关模型（free-gateway.zyfdtsite.com）──
        // 2026-11 网关档位路由后的常用模型（探索者→奇点档）。先验来自
        // 网关目录 + 实测（LongCat tool_use 经 --planner 冒烟实证；
        // MiniMax-M3 探测见 <think> 输出），runtime 三连败翻转自愈兜底。
        // 注意：模型名匹配大小写敏感，须与网关返回/配置一致。
        "LongCat-2.5-Preview" => caps(
            false,
            true,
            false,
            true,
            &[Code, Debug, DtCloud],
            DifficultyTier::Standard,
            1,
            0.80,
            1_000_000,
            8_000,
        ),
        "deepseek-v4-pro" => caps(
            false,
            true,
            false,
            true,
            &[Code, Debug, DtCloud, Refactor],
            DifficultyTier::Hard,
            1,
            0.80,
            1_000_000,
            8_000,
        ),
        "deepseek-flash" => caps(
            false,
            true,
            false,
            true,
            &[Code, Debug, DtCloud],
            DifficultyTier::Standard,
            1,
            0.80,
            1_000_000,
            8_000,
        ),
        "MiniMax-M3" => caps(
            false,
            true,
            true,
            false,
            &[Plan, Debug],
            DifficultyTier::Hard,
            1,
            0.80,
            1_000_000,
            8_000,
        ),
        "MiniMax-M2.7-highspeed" => caps(
            false,
            true,
            true,
            false,
            &[Code, Debug],
            DifficultyTier::Standard,
            1,
            0.80,
            204_800,
            8_000,
        ),
        "openrouter-free" => caps(
            false,
            true,
            false,
            false,
            &[Code, Debug],
            DifficultyTier::Standard,
            1,
            0.70,
            128_000,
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
    fn gateway_free_channel_models_have_cards() {
        // DT-AI-Free 兜底与探测候选必须有卡（doctor 曾对它们报"漏斗退化"）。
        for name in [
            "LongCat-2.5-Preview",
            "deepseek-v4-pro",
            "deepseek-flash",
            "MiniMax-M3",
            "MiniMax-M2.7-highspeed",
            "openrouter-free",
        ] {
            let c = preset_capabilities(name).unwrap_or_else(|| panic!("{name} 应有内置能力卡"));
            assert!(
                c.hard.tool_use,
                "{name} 是 agent 通道模型，tool_use 必须为 true"
            );
        }
        // LongCat 实证项：tool_use 经 --planner 冒烟验证；1M ctx 来自网关目录。
        let longcat = preset_capabilities("LongCat-2.5-Preview").unwrap();
        assert!(longcat.hard.long_context);
        assert_eq!(longcat.context_window, 1_000_000);
        assert_eq!(longcat.cost_tier, 1, "免费通道成本档最低");
        // MiniMax-M3 探测见 <think> 输出 → reasoning 先验 true。
        assert!(preset_capabilities("MiniMax-M3").unwrap().hard.reasoning);
    }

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
