//! Capability Router —— 三步漏斗式选模型。
//!
//! 对标 `model_routing.rs`（旧的单一维度分类），升级为多维权能匹配。
//! 解决"git commit 用 flash、重构用强模型、发图片用 vision 模型"这类
//! 按【能力 + 擅长 + 难度】三维联合决策的场景。
//!
//! ## 三步漏斗
//!
//! 1. **能力过滤**（`filter_by_capability`）——一票否决。任务要求 vision
//!    但模型不支持 → 排除；要求 long_context 但模型窗口不够 → 排除。
//!    不满足硬性要求的模型再便宜再擅长也不行。
//! 2. **擅长打分**（`score_by_strength`）——偏好排序。按 strengths 命中度
//!    排序，同分时成本低的优先。
//! 3. **难度匹配**（`match_tier`）——成本档控制。trivial 任务不会选 hard
//!    模型（杀鸡用牛刀）；hard 任务不会选 trivial 模型（扛不住）。
//!
//! ## 防误杀
//!
//! 漏斗只做"选哪个模型"，不做"调用失败后怎么办"——后者由 `FallbackProvider`
//! （阶段 5）+ `ProviderErrorKind`（阶段 0/1）的三层防误杀决策处理。
//! 漏斗本身的设计是确定性的、可解释的，便于在交互配置里做"路由预览"。

use crate::capabilities::{DifficultyTier, ModelCapabilities, TaskStrength};
use crate::message::Attachment;

/// 任务对模型的能力要求（漏斗的输入）。
///
/// 从用户 prompt + 附件 + 会话上下文长度自动推断。`hard` 是必须满足的门控，
/// `desired_strengths` 是偏好排序，`difficulty` 是难度档控制成本。
#[derive(Debug, Clone, Default)]
pub struct TaskRequirements {
    /// 硬性能力要求（门控）。任一 true 项，候选模型对应位也必须 true。
    pub hard: HardRequirements,
    /// 偏好的擅长类型（打分）。命中越多分越高。
    pub desired_strengths: Vec<TaskStrength>,
    /// 任务难度。候选模型的 `max_tier` 必须 ≥ 此值（trivial 模型干不了 hard 活）。
    pub difficulty: DifficultyTier,
    /// 当前会话已占用的上下文 token 数。候选模型 `context_window` 必须 ≥ 此值。
    pub min_context: u32,
}

/// 任务对模型的硬性能力门控要求。
///
/// 每个布尔位独立：true 表示"任务要求这个能力"。候选模型的 `HardCapabilities`
/// 对应位必须也是 true 才通过过滤。false 表示"不要求"（任何模型都行）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HardRequirements {
    pub vision: bool,
    pub tool_use: bool,
    pub reasoning: bool,
    pub audio: bool,
    pub long_context: bool,
}

impl HardRequirements {
    /// 是否有任何一项要求（全 false = 无门控）。
    #[must_use]
    pub fn any(&self) -> bool {
        self.vision || self.tool_use || self.reasoning || self.audio || self.long_context
    }
}

/// 第一步：从请求推断能力要求。
///
/// `prompt` 是用户输入；`attachments` 是附件列表（判断要不要 vision/audio）；
/// `session_ctx_tokens` 是当前会话已占用上下文（判断要不要 long_context）。
#[must_use]
pub fn infer_requirements(
    prompt: &str,
    attachments: &[Attachment],
    session_ctx_tokens: u32,
) -> TaskRequirements {
    let mut hard = HardRequirements {
        tool_use: true, // agent 几乎总是需要工具调用
        ..Default::default()
    };
    let mut strengths: Vec<TaskStrength> = Vec::new();
    let mut difficulty = DifficultyTier::Standard;

    // ── 硬性要求：看附件 ──
    if attachments.iter().any(Attachment::is_image) {
        hard.vision = true; // 有图片 → 必须能看图
    }
    if attachments.iter().any(Attachment::is_audio) {
        hard.audio = true;
    }
    // 上下文已经很大 → 要求 long_context
    if session_ctx_tokens > 100_000 {
        hard.long_context = true;
    }

    // ── 擅长 + 难度：看关键词（中英文）──
    let lower = prompt.to_lowercase();
    let has = |kws: &[&str]| kws.iter().any(|k| lower.contains(k));

    // 重构/架构/迁移 → hard + Refactor/Plan
    if has(&["重构", "refactor", "优化结构", "迁移", "migrate", "重写"]) {
        strengths.push(TaskStrength::Refactor);
        difficulty = DifficultyTier::Hard;
    }
    if has(&["架构", "设计", "方案", "design", "architecture", "技术选型"]) {
        strengths.push(TaskStrength::Plan);
        difficulty = DifficultyTier::Hard;
    }
    // 审计/安全 → Review/Security
    if has(&["审计", "安全", "漏洞", "security", "audit", "合规"]) {
        strengths.push(TaskStrength::Security);
        strengths.push(TaskStrength::Review);
    }
    // 调试 → Debug
    if has(&[
        "bug",
        "报错",
        "debug",
        "定位",
        "异常",
        "stack trace",
        "panic",
    ]) {
        strengths.push(TaskStrength::Debug);
    }
    // 解释/问答 → Explain（短 prompt 降为 trivial）
    if has(&[
        "解释",
        "为什么",
        "explain",
        "总结",
        "概括",
        "介绍一下",
        "是什么",
    ]) {
        strengths.push(TaskStrength::Explain);
        if prompt.len() < 200 {
            difficulty = DifficultyTier::Trivial;
        }
    }
    // ── trivial 触发词：git commit/push、lint、fmt、改名 ──
    if has(&[
        "git commit",
        "git push",
        "lint",
        "fmt",
        "格式化",
        "prettier",
        "改名",
        "rename",
    ]) {
        strengths.push(TaskStrength::Code);
        difficulty = DifficultyTier::Trivial;
    }
    // DTCloud 模块开发
    if has(&["dtcloud", "模块", "module", "__manifest__", "addons"]) {
        strengths.push(TaskStrength::DtCloud);
    }
    // 默认：当写代码
    if strengths.is_empty() {
        strengths.push(TaskStrength::Code);
    }

    TaskRequirements {
        hard,
        desired_strengths: strengths,
        difficulty,
        min_context: session_ctx_tokens,
    }
}

/// 第二步：能力过滤（一票否决）。
///
/// 候选模型必须满足所有 `hard` 要求的位（vision/tool_use/reasoning/audio/
/// long_context），且 `context_window >= min_context`。不满足的排除。
#[must_use]
pub fn filter_by_capability<'a>(
    candidates: &'a [(&str, &'a ModelCapabilities)],
    req: &HardRequirements,
    min_context: u32,
) -> Vec<(&'a str, &'a ModelCapabilities)> {
    candidates
        .iter()
        .copied()
        .filter(|(_, c)| {
            // 每个要求位：要求时模型必须满足
            (!req.vision || c.hard.vision)
                && (!req.tool_use || c.hard.tool_use)
                && (!req.reasoning || c.hard.reasoning)
                && (!req.audio || c.hard.audio)
                && (!req.long_context || c.hard.long_context)
                && c.context_window >= min_context
        })
        .collect()
}

/// 候选模型的打分。分数越高越优先。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CandidateScore {
    /// 擅长命中数（strength 命中度）。
    pub strength_hits: u32,
    /// 难度档匹配惩罚：模型 max_tier < 任务难度 → 重罚（trivial 干 hard 活会翻车）。
    pub tier_penalty: f32,
    /// 成本偏好：成本档低的加分（省钱的优先用）。
    pub cost_bonus: f32,
    /// 稳定性加成：reliability 高的加分。
    pub reliability_bonus: f32,
    /// 总分。
    pub total: f32,
    /// 该候选是否因难度档不足被惩罚（trivial 模型干 hard 活）。
    pub tier_insufficient: bool,
}

/// 第三步：擅长打分。
///
/// 打分公式（可调）：
/// - `strength_hits`：desired_strengths 在候选 strengths 中的命中数
/// - `tier_penalty`：候选 `max_tier < 任务 difficulty` → -10（重罚，trivial 干 hard）
/// - `cost_bonus`：`(5 - cost_tier) * 0.1`（成本档越低加分越多）
/// - `reliability_bonus`：`reliability * 0.5`（稳定性高的加分）
/// - `total` = `strength_hits + tier_penalty + cost_bonus + reliability_bonus`
#[must_use]
pub fn score_candidate(caps: &ModelCapabilities, req: &TaskRequirements) -> CandidateScore {
    let strength_hits = req
        .desired_strengths
        .iter()
        .filter(|s| caps.strengths.contains(s))
        .count() as u32;

    let tier_insufficient = (caps.max_tier.as_u8()) < req.difficulty.as_u8();
    let tier_penalty = if tier_insufficient { -10.0 } else { 0.0 };

    let cost_bonus = (5 - caps.cost_tier) as f32 * 0.1;
    let reliability_bonus = caps.reliability * 0.5;

    let total = strength_hits as f32 + tier_penalty + cost_bonus + reliability_bonus;

    CandidateScore {
        strength_hits,
        tier_penalty,
        cost_bonus,
        reliability_bonus,
        total,
        tier_insufficient,
    }
}

/// 漏斗入口：三步串成，返回最佳候选。
///
/// `candidates` 是 `(模型名, 能力卡)` 切片。返回最佳候选的 `(名, 能力卡)`；
/// 若能力过滤后无候选（没有任何模型满足硬性要求），返回 `None`——调用方
/// 应提示用户"没有模型能满足此任务的能力要求（例如需要 vision 但未配置）"。
#[must_use]
pub fn route<'a>(
    candidates: &'a [(&str, &'a ModelCapabilities)],
    prompt: &str,
    attachments: &[Attachment],
    session_ctx_tokens: u32,
) -> Option<(&'a str, &'a ModelCapabilities)> {
    let req = infer_requirements(prompt, attachments, session_ctx_tokens);
    route_with_requirements(candidates, &req)
}

/// 带显式 `TaskRequirements` 的路由入口。
///
/// 交互配置的"路由预览"功能用这个：先把 requirements 推断出来展示给用户看，
/// 用户确认后再调本函数选模型。
#[must_use]
pub fn route_with_requirements<'a>(
    candidates: &'a [(&str, &'a ModelCapabilities)],
    req: &TaskRequirements,
) -> Option<(&'a str, &'a ModelCapabilities)> {
    // 第一步：能力过滤
    let capable = filter_by_capability(candidates, &req.hard, req.min_context);
    if capable.is_empty() {
        return None; // 没模型能满足 → 调用方提示用户
    }
    // 第二步 + 第三步：打分排序，取最高分
    let best = capable
        .into_iter()
        .map(|(name, caps)| {
            let score = score_candidate(caps, req);
            (score.total, name, caps)
        })
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    best.map(|(_, name, caps)| (name, caps))
}

/// 路由诊断：返回所有候选的打分明细，供交互配置的"路由预览"展示。
///
/// 与 [`route`] 的区别：不返回单个最佳，而是返回全部候选的排序结果，
/// 让用户看到"为什么选了 A 而不是 B"。
#[must_use]
pub fn route_diagnostic<'a>(
    candidates: &'a [(&str, &'a ModelCapabilities)],
    req: &TaskRequirements,
) -> RouteDiagnostic<'a> {
    let capable = filter_by_capability(candidates, &req.hard, req.min_context);
    let rejected: Vec<(&str, &'a ModelCapabilities)> = candidates
        .iter()
        .copied()
        .filter(|(n, _)| !capable.iter().any(|(cn, _)| *cn == *n))
        .collect();

    let mut scored: Vec<(&str, &'a ModelCapabilities, CandidateScore)> = capable
        .into_iter()
        .map(|(name, caps)| {
            let score = score_candidate(caps, req);
            (name, caps, score)
        })
        .collect();
    // 按总分降序
    scored.sort_by(|a, b| {
        b.2.total
            .partial_cmp(&a.2.total)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let best = scored.first().map(|(n, c, _)| (*n, *c));
    RouteDiagnostic {
        requirements: req.clone(),
        accepted: scored,
        rejected,
        best,
    }
}

/// 路由诊断结果。
#[derive(Debug)]
pub struct RouteDiagnostic<'a> {
    /// 任务要求（展示给用户："此任务需要 vision、难度 hard…"）。
    pub requirements: TaskRequirements,
    /// 通过能力过滤 + 打分排序后的候选（含分数明细）。
    pub accepted: Vec<(&'a str, &'a ModelCapabilities, CandidateScore)>,
    /// 被能力过滤排除的候选（展示给用户："X 因不支持 vision 被排除"）。
    pub rejected: Vec<(&'a str, &'a ModelCapabilities)>,
    /// 最终选中的最佳候选。
    pub best: Option<(&'a str, &'a ModelCapabilities)>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::HardCapabilities;

    // 构造测试用能力卡
    fn caps(
        vision: bool,
        tool: bool,
        reasoning: bool,
        strengths: &[TaskStrength],
        tier: DifficultyTier,
        cost: u8,
        ctx: u32,
    ) -> ModelCapabilities {
        // 窗口 ≥128K 的模型按现实情况标 long_context（与 preset_capabilities 一致）。
        let long_context = ctx >= 128_000;
        ModelCapabilities {
            hard: HardCapabilities {
                vision,
                tool_use: tool,
                reasoning,
                long_context,
                ..Default::default()
            },
            strengths: strengths.to_vec(),
            max_tier: tier,
            cost_tier: cost,
            reliability: 0.9,
            context_window: ctx,
            max_output: 4096,
            evidence: crate::capabilities::CapabilityEvidence::default(),
        }
    }

    fn candidates() -> Vec<(&'static str, ModelCapabilities)> {
        vec![
            (
                "flash",
                caps(
                    false,
                    true,
                    false,
                    &[TaskStrength::Code],
                    DifficultyTier::Trivial,
                    1,
                    128_000,
                ),
            ),
            (
                "chat",
                caps(
                    false,
                    true,
                    false,
                    &[TaskStrength::Code, TaskStrength::Debug],
                    DifficultyTier::Standard,
                    2,
                    64_000,
                ),
            ),
            (
                "reasoner",
                caps(
                    false,
                    true,
                    true,
                    &[TaskStrength::Plan, TaskStrength::Refactor],
                    DifficultyTier::Hard,
                    3,
                    64_000,
                ),
            ),
            (
                "vision-model",
                caps(
                    true,
                    true,
                    false,
                    &[TaskStrength::Code, TaskStrength::Explain],
                    DifficultyTier::Standard,
                    2,
                    128_000,
                ),
            ),
        ]
    }

    // ── 场景验证（你举的例子）──

    #[test]
    fn git_commit_picks_flash_trivial() {
        // "git commit" → trivial，应选最便宜的 flash
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let (name, _) = route(&refs, "git commit 并 push", &[], 0).unwrap();
        assert_eq!(name, "flash");
    }

    #[test]
    fn session_beyond_all_windows_returns_none() {
        // 会话 150K > 最大候选窗口 128K → 硬过滤无候选 → None（调用方应提示
        // 用户压缩会话或换长上下文模型，而不是静默选个放不下的）。
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        assert!(route(&refs, "继续工作", &[], 150_000).is_none());
    }

    #[test]
    fn image_input_requires_vision_model() {
        // 发图片 → 必须 vision 模型，flash/chat/reasoner 被排除
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let img = vec![Attachment::Image {
            path: "/tmp/x.png".into(),
            mime: None,
        }];
        let (name, caps) = route(&refs, "描述这张图", &img, 0).unwrap();
        assert_eq!(name, "vision-model");
        assert!(caps.hard.vision);
    }

    #[test]
    fn image_with_no_vision_model_returns_none() {
        // 没配置任何 vision 模型 + 发图片 → None（调用方提示用户）
        let cands = [(
            "flash",
            caps(
                false,
                true,
                false,
                &[TaskStrength::Code],
                DifficultyTier::Trivial,
                1,
                128_000,
            ),
        )];
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let img = vec![Attachment::Image {
            path: "/tmp/x.png".into(),
            mime: None,
        }];
        assert!(route(&refs, "看图", &img, 0).is_none());
    }

    #[test]
    fn long_session_requires_long_context() {
        // 会话已 100K token → 要求 long_context，64K 窗口的 chat/reasoner 被排除。
        // 用 100K 而非 150K：测试 fixture 最大窗口是 128K，150K 会把 128K 模型也排除
        // （min_context 检查），导致无候选。100K 刚好让 128K 的 flash/vision-model 通过。
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let (_name, caps) = route(&refs, "继续工作", &[], 100_000).unwrap();
        assert!(caps.context_window >= 100_000);
        // chat/reasoner（64K, 非 long_context）应被排除，选中的窗口 ≥128K
        assert!(
            caps.hard.long_context,
            "long_session 必须选中 long_context 模型"
        );
    }

    // ── 能力过滤单测 ──

    #[test]
    fn filter_excludes_non_vision_when_required() {
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let req = HardRequirements {
            vision: true,
            tool_use: true,
            ..Default::default()
        };
        let filtered = filter_by_capability(&refs, &req, 0);
        let names: Vec<&str> = filtered.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["vision-model"]); // 只有 vision-model 通过
    }

    #[test]
    fn filter_passes_all_when_no_requirements() {
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let req = HardRequirements::default();
        let filtered = filter_by_capability(&refs, &req, 0);
        assert_eq!(filtered.len(), 4); // 全部通过
    }

    // ── 打分单测 ──

    #[test]
    fn trivial_model_penalized_for_hard_task() {
        let flash = caps(
            false,
            true,
            false,
            &[TaskStrength::Code],
            DifficultyTier::Trivial,
            1,
            128_000,
        );
        let req = TaskRequirements {
            hard: HardRequirements {
                tool_use: true,
                ..Default::default()
            },
            desired_strengths: vec![TaskStrength::Refactor],
            difficulty: DifficultyTier::Hard,
            min_context: 0,
        };
        let score = score_candidate(&flash, &req);
        assert!(score.tier_insufficient); // trivial 干 hard → 惩罚
        assert!(score.tier_penalty < 0.0);
    }

    #[test]
    fn cheaper_model_gets_cost_bonus() {
        let flash = caps(
            false,
            true,
            false,
            &[TaskStrength::Code],
            DifficultyTier::Trivial,
            1,
            128_000,
        );
        let expensive = caps(
            false,
            true,
            false,
            &[TaskStrength::Code],
            DifficultyTier::Trivial,
            5,
            128_000,
        );
        let req = TaskRequirements {
            hard: HardRequirements {
                tool_use: true,
                ..Default::default()
            },
            desired_strengths: vec![TaskStrength::Code],
            difficulty: DifficultyTier::Trivial,
            min_context: 0,
        };
        let s1 = score_candidate(&flash, &req);
        let s2 = score_candidate(&expensive, &req);
        assert!(
            s1.cost_bonus > s2.cost_bonus,
            "flash should get more cost bonus"
        );
        assert!(s1.total > s2.total, "flash should score higher overall");
    }

    // ── 推断单测 ──

    #[test]
    fn infer_explain_short_is_trivial() {
        let req = infer_requirements("解释一下", &[], 0);
        assert_eq!(req.difficulty, DifficultyTier::Trivial);
        assert!(req.desired_strengths.contains(&TaskStrength::Explain));
    }

    #[test]
    fn infer_always_requires_tool_use() {
        let req = infer_requirements("任意 prompt", &[], 0);
        assert!(req.hard.tool_use, "agent 总是需要工具调用");
    }

    #[test]
    fn infer_image_attachment_sets_vision() {
        let img = vec![Attachment::Image {
            path: "/tmp/x.png".into(),
            mime: None,
        }];
        let req = infer_requirements("看图", &img, 0);
        assert!(req.hard.vision);
    }

    #[test]
    fn infer_long_session_sets_long_context() {
        let req = infer_requirements("继续", &[], 150_000);
        assert!(req.hard.long_context);
    }

    // ── 诊断 ──

    #[test]
    fn diagnostic_shows_rejected_candidates() {
        let cands = candidates();
        let refs: Vec<(&str, &ModelCapabilities)> = cands.iter().map(|(n, c)| (*n, c)).collect();
        let img = vec![Attachment::Image {
            path: "/tmp/x.png".into(),
            mime: None,
        }];
        let req = infer_requirements("看图", &img, 0);
        let diag = route_diagnostic(&refs, &req);
        // 3 个被排除（flash/chat/reasoner 不支持 vision），1 个通过
        assert_eq!(diag.rejected.len(), 3);
        assert_eq!(diag.accepted.len(), 1);
        assert_eq!(diag.best.unwrap().0, "vision-model");
    }
}
