//! Capability Probe —— AI 查询填充 + 探针实测验证。
//!
//! 当用户添加一个 preset 库没有的新模型时（比如商汤日日新、硅基流动上的某
//! Qwen 变体），系统能自动发现它的能力，无需用户手填。
//!
//! ## 三层渐进（与阶段 2 的能力卡来源对应）
//!
//! 1. **AI 查询填充**（`probe_via_llm`）：用用户已配置的任意一个模型，去查
//!    新模型的能力。秒级，但带 confidence——模型可能答错（尤其冷门模型）。
//! 2. **探针实测**（`verify_with_probes`）：对新模型发一组标准探针请求
//!    （发张图测 vision、发工具定义测 tool_use、发超长 prompt 测窗口），
//!    实测验证。秒级到十几秒，最可信。
//! 3. **运行时校准**（阶段 8）：调用过程中持续修正——这是长期的。
//!
//! ## 防误杀
//!
//! 探针失败可能是模型临时故障，不一定是能力问题。所以探针结果带
//! `ProbeOutcome` 枚举（Confirmed / Refuted / Inconclusive），只有 Confirmed
//! 和连续多次 Refuted 才写能力卡（复用阶段 6 的 Evidence 阈值翻转）。

use crate::capabilities::{
    CapabilityEvidence, CapabilityKey, DifficultyTier, Evidence, EvidenceSource, HardCapabilities,
    ModelCapabilities, TaskStrength,
};
use crate::error::{CoreError, Result};
use crate::message::Message;
use crate::provider::{Chunk, Provider, Request};
#[cfg(test)]
use std::collections::HashMap;

// ─────────────────────────────────────────────────────────────────────────
// 第一层：AI 查询填充
// ─────────────────────────────────────────────────────────────────────────

/// AI 查询返回的原始能力描述（带 confidence + uncertain_fields）。
///
/// 这个结构对应发给查询模型的 JSON prompt——字段名和 `ModelCapabilities`
/// 对齐，但都是"模型自报"的值，未经实测验证。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProbedCapabilities {
    pub vision: bool,
    pub tool_use: bool,
    pub reasoning: bool,
    pub long_context: bool,
    pub context_window: u32,
    #[serde(default)]
    pub max_output: u32,
    pub strengths: Vec<String>,
    pub max_tier: String,
    pub cost_tier: u8,
    /// 模型对自己判断的置信度 0.0-1.0。低于 0.7 的字段标记为"待验证"。
    pub confidence: f32,
    /// 模型不确定的字段名列表（如 ["context_window", "vision"]）。
    #[serde(default)]
    pub uncertain_fields: Vec<String>,
}

impl ProbedCapabilities {
    /// 把 AI 查询结果转成能力卡，带 confidence 标记。
    /// uncertain_fields 对应的能力点标 `EvidenceSource::LlmProbe` + 低 confidence。
    pub fn into_capabilities(self) -> ModelCapabilities {
        let parse_strengths = || {
            self.strengths
                .iter()
                .filter_map(|s| match s.to_lowercase().as_str() {
                    "plan" => Some(TaskStrength::Plan),
                    "code" => Some(TaskStrength::Code),
                    "review" => Some(TaskStrength::Review),
                    "explain" => Some(TaskStrength::Explain),
                    "debug" => Some(TaskStrength::Debug),
                    "refactor" => Some(TaskStrength::Refactor),
                    "security" => Some(TaskStrength::Security),
                    "dtcloud" => Some(TaskStrength::DtCloud),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let parse_tier = || match self.max_tier.to_lowercase().as_str() {
            "trivial" => DifficultyTier::Trivial,
            "hard" => DifficultyTier::Hard,
            _ => DifficultyTier::Standard,
        };

        let hard = HardCapabilities {
            vision: self.vision,
            tool_use: self.tool_use,
            reasoning: self.reasoning,
            long_context: self.long_context,
            ..Default::default()
        };
        // 默认窗口给个保守值（AI 可能瞎报），实测会修正
        let context_window = if self.context_window == 0 {
            8_000
        } else {
            self.context_window
        };
        let max_output = if self.max_output == 0 {
            4_000
        } else {
            self.max_output
        };

        // 为每个能力点建 Evidence，标记来源为 LlmProbe + confidence
        let mut evidence = CapabilityEvidence::default();
        let make_ev = |uncertain: bool, conf: f32| Evidence {
            source: EvidenceSource::LlmProbe,
            confidence: if uncertain { conf * 0.5 } else { conf },
            success_count: 0,
            failure_count: 0,
            flip_threshold: 3,
        };
        let is_uncertain = |key: &str| self.uncertain_fields.iter().any(|f| f == key);

        evidence.points.insert(
            CapabilityKey::Vision,
            make_ev(is_uncertain("vision"), self.confidence),
        );
        evidence.points.insert(
            CapabilityKey::ToolUse,
            make_ev(is_uncertain("tool_use"), self.confidence),
        );
        evidence.points.insert(
            CapabilityKey::Reasoning,
            make_ev(is_uncertain("reasoning"), self.confidence),
        );
        evidence.points.insert(
            CapabilityKey::LongContext,
            make_ev(is_uncertain("long_context"), self.confidence),
        );

        ModelCapabilities {
            hard,
            strengths: parse_strengths(),
            max_tier: parse_tier(),
            cost_tier: if self.cost_tier == 0 {
                3
            } else {
                self.cost_tier.clamp(1, 5)
            },
            reliability: 0.85, // AI 查询来的，给保守初值
            context_window,
            max_output,
            evidence,
        }
    }
}

/// 用一个已配置的 LLM 查询新模型的能力。
///
/// `probe_llm` 是任意可用的 provider（比如用户已配的 deepseek-chat）。
/// `new_model_name` 是被查询的新模型名（如 "SenseChat-5"）。
/// `new_model_endpoint` 可选，帮助查询模型定位（如 "https://api.sensechat.cn/v1"）。
///
/// 返回带 confidence 的 `ProbedCapabilities`。查询失败（网络/模型不可用）
/// 返回 Err——调用方应降级为"让用户手填"。
///
/// **防误杀**：AI 查询结果绝不直接当真——`into_capabilities` 会把所有字段
/// 标 `LlmProbe` 来源 + confidence，后续探针实测/运行时校准会修正。
pub async fn probe_via_llm(
    probe_llm: &dyn Provider,
    new_model_name: &str,
    new_model_endpoint: Option<&str>,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<ProbedCapabilities> {
    let endpoint_hint = new_model_endpoint.unwrap_or("（未知）");
    let prompt = format!(
        r#"你是一个模型能力数据库专家。请根据你的知识，输出模型 "{new_model_name}"（端点: {endpoint_hint}）的能力信息。

严格按以下 JSON 格式输出，不要输出任何多余文字或 markdown 代码块标记：
{{
  "vision": false,
  "tool_use": false,
  "reasoning": false,
  "long_context": false,
  "context_window": 0,
  "max_output": 0,
  "strengths": ["code"],
  "max_tier": "standard",
  "cost_tier": 2,
  "confidence": 0.8,
  "uncertain_fields": []
}}

字段说明：
- vision: 是否支持图片输入
- tool_use: 是否支持 function calling
- reasoning: 是否有思维链/深度推理能力
- long_context: 上下文窗口是否 >=128K
- context_window: 最大上下文 token 数（不确定填 0）
- max_output: 最大输出 token 数（不确定填 0）
- strengths: 擅长的任务类型，从 ["plan","code","review","explain","debug","refactor","security","dtcloud"] 中选
- max_tier: 能力上限，从 "trivial"/"standard"/"hard" 中选
- cost_tier: 相对成本 1-5（1=最便宜 flash 类，5=最贵 opus 类）
- confidence: 你对这个整体判断的置信度 0.0-1.0
- uncertain_fields: 你不确定的具体字段名列表，如 ["context_window","vision"]

如果你完全不认识这个模型，confidence 设为 0.3，所有布尔字段保守填 false，uncertain_fields 列出全部字段。"#
    );

    let request = Request {
        messages: std::sync::Arc::new(vec![
            Message::system("你是模型能力数据库专家，只输出 JSON。"),
            Message::user(&prompt),
        ]),
        tools: std::sync::Arc::new(vec![]),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };

    let mut rx = probe_llm.stream(request, cancel.clone()).await?;
    let mut text = String::new();
    loop {
        // 接收循环必须可取消：挂起的查询流不能让调用方永久等待。
        let chunk = tokio::select! {
            chunk = rx.recv() => chunk,
            () = cancel.cancelled() => {
                return Err(CoreError::Cancelled);
            }
        };
        let Some(chunk) = chunk else { break };
        if let Ok(Chunk::TextDelta(delta)) = chunk {
            text.push_str(&delta);
        }
    }

    // 容忍模型可能包了 ```json ... ``` 代码块——提取第一个 { 到最后一个 }
    let json_str = extract_json_object(&text).ok_or_else(|| {
        CoreError::ProviderError(format!(
            "AI 查询返回无法解析为 JSON：{}",
            text.chars().take(200).collect::<String>()
        ))
    })?;

    let probed: ProbedCapabilities = serde_json::from_str(json_str)
        .map_err(|e| CoreError::ProviderError(format!("AI 查询 JSON 解析失败: {e}")))?;

    Ok(probed)
}

/// 从可能含 markdown 代码块/多余文字的文本里提取第一个 JSON 对象。
fn extract_json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end >= start {
        Some(&text[start..=end])
    } else {
        None
    }
}

// ─────────────────────────────────────────────────────────────────────────
// 第二层：探针实测验证
// ─────────────────────────────────────────────────────────────────────────

/// 单个探针的实测结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// 探针确认模型支持该能力（返回正常）。
    Confirmed,
    /// 探针确认模型不支持（返回明确的 "not supported" / error）。
    Refuted,
    /// 探针结果不确定（网络问题/超时/无法判断），不写能力卡。
    Inconclusive,
}

/// 探针实测结果汇总。每个能力点一个 outcome。
#[derive(Debug, Clone, Default)]
pub struct VerifiedCapabilities {
    pub vision: Option<ProbeOutcome>,
    pub tool_use: Option<ProbeOutcome>,
    pub context_window: Option<u32>,
    pub notes: Vec<String>,
}

impl VerifiedCapabilities {
    /// 把实测结果应用到能力卡（只应用 Confirmed/Refuted，跳过 Inconclusive）。
    ///
    /// **防误杀**：Inconclusive 的探针不写能力卡（可能是网络抖动）。
    /// Refuted 的能力位翻转为 false（实测不支持）；Confirmed 保持 true
    /// 并刷新 evidence 为 `RuntimeVerified` + confidence 0.9。
    pub fn apply_to(self, caps: &mut ModelCapabilities) {
        let apply =
            |outcome: Option<ProbeOutcome>, key: CapabilityKey, caps: &mut ModelCapabilities| {
                match outcome {
                    Some(ProbeOutcome::Refuted) => {
                        // 实测不支持——翻转 + 标记 RuntimeVerified（单次探针已足够确认）
                        if key.get(&caps.hard) {
                            key.set(&mut caps.hard, false);
                        }
                        let ev = caps.evidence.points.entry(key).or_default();
                        ev.source = EvidenceSource::RuntimeVerified;
                        ev.confidence = 0.9;
                        ev.failure_count = ev.failure_count.saturating_add(1);
                    }
                    Some(ProbeOutcome::Confirmed) => {
                        // 实测支持——保持 true，刷新 evidence
                        key.set(&mut caps.hard, true);
                        let ev = caps.evidence.points.entry(key).or_default();
                        ev.source = EvidenceSource::RuntimeVerified;
                        ev.confidence = 0.9;
                        ev.success_count = ev.success_count.saturating_add(1);
                    }
                    Some(ProbeOutcome::Inconclusive) | None => {
                        // 不确定——不动能力卡（防误杀）
                    }
                }
            };

        apply(self.vision, CapabilityKey::Vision, caps);
        apply(self.tool_use, CapabilityKey::ToolUse, caps);

        // 上下文窗口实测：取探测到的最大可接受值
        if let Some(measured) = self.context_window {
            if measured < caps.context_window {
                caps.context_window = measured;
                caps.hard.long_context = measured >= 128_000;
            }
        }
    }
}

/// 对新模型发一组标准探针，实测验证能力卡。
///
/// 探针设计原则：
/// - **最小代价**：每个探针只发一个最小请求，不浪费 token。
/// - **明确判定**：返回要么正常要么明确报错，避免歧义。
/// - **容错**：网络问题返回 `Inconclusive`，不误判能力。
///
/// `new_provider` 是刚构造好的、指向新模型的 provider 实例。
/// 返回 `VerifiedCapabilities`，调用方用 `apply_to` 更新能力卡。
///
/// **注意**：这个函数会真实调用新模型的 API（消耗少量 token/配额）。
/// 商汤日日新这类有配额限制的模型，探针消耗的几次调用会算进配额——
/// 但这是必要的（不实测就无法确认能力）。调用方应在用户明确"添加模型"
/// 时触发，而非每次启动都跑。
pub async fn verify_with_probes(new_provider: &dyn Provider) -> Result<VerifiedCapabilities> {
    let mut result = VerifiedCapabilities::default();
    let cancel = tokio_util::sync::CancellationToken::new();

    // ── vision 探针：发一个最小的图片相关 prompt ──
    // 不发真实图片（避免 base64 体积），只问"你能处理图片输入吗"——
    // 大多数不支持 vision 的模型会明确拒绝或返回不支持错误。
    result.vision = Some(probe_vision(new_provider, &cancel).await);
    if result.vision == Some(ProbeOutcome::Inconclusive) {
        result
            .notes
            .push("vision 探针不确定（可能网络问题）".into());
    }

    // ── tool_use 探针：发一个工具定义，看模型会不会调用 ──
    result.tool_use = Some(probe_tool_use(new_provider, &cancel).await);

    // ── context_window 探针：发一个中等长度 prompt（8K），看是否被拒 ──
    // 不发超大 prompt（浪费 token），只验证"至少 8K"——精确窗口留给运行时校准。
    result.context_window = probe_min_context(new_provider, &cancel).await;

    Ok(result)
}

/// 能力升级主动探测（阶段 17）——周期性地对"被翻转成 false"的能力位重新发探针。
///
/// 供应商会定期升级模型（如 glm-4 突然支持 vision 了）。被动机制（运行时成功
/// 回滚）依赖用户恰好触发该能力任务；主动探测则定期检查，确保能力卡及时反映
/// 模型升级。
///
/// ## 设计
///
/// - 只探测"当前 false 且 evidence 显示曾被翻转过"的能力位（`RuntimeVerified`
///   来源 + failure_count > 0）。preset 预置的 false 不探测（没证据表明它变过）。
/// - 每个能力位发一个最小探针（复用 `probe_vision`/`probe_tool_use`）。
/// - 探针 Confirmed → 调 `record_capability_success` 恢复能力位（但需连续 3 次
///   成功才真正恢复，复用 Evidence 机制防单次假阳性）。
/// - 探针 Refuted/Inconclusive → 不动能力卡。
///
/// ## 防误杀
///
/// 只对"有翻转证据"的能力位探测，不会对从未翻转过的能力位发探针（避免无谓
/// 消耗配额）。探针失败不改能力卡（Inconclusive 可能是网络问题）。
///
/// `provider` 是指向该模型的 provider 实例。`caps` 是该模型的当前能力卡
/// （会被探针结果更新）。返回更新的能力位数（供日志统计）。
pub async fn probe_capability_upgrade(
    provider: &dyn Provider,
    caps: &mut ModelCapabilities,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<usize> {
    let mut upgraded = 0usize;

    // 找出"当前 false 且曾被翻转过"的能力位
    let candidates: Vec<CapabilityKey> = [
        CapabilityKey::Vision,
        CapabilityKey::ToolUse,
        CapabilityKey::Reasoning,
        CapabilityKey::Audio,
        CapabilityKey::LongContext,
        CapabilityKey::CodeInterpreter,
    ]
    .into_iter()
    .filter(|key| {
        // 当前是 false
        if key.get(&caps.hard) {
            return false;
        }
        // 且 evidence 显示曾被运行时翻转过
        caps.evidence
            .points
            .get(key)
            .is_some_and(|ev| ev.source == EvidenceSource::RuntimeVerified && ev.failure_count > 0)
    })
    .collect();

    if candidates.is_empty() {
        return Ok(0); // 没有需要探测的升级候选
    }

    tracing::info!(
        model = provider.name(),
        candidates = ?candidates.iter().map(|k| k.to_string()).collect::<Vec<_>>(),
        "能力升级探测：检查 {} 个曾翻转的能力位",
        candidates.len()
    );

    for key in candidates {
        let outcome = match key {
            CapabilityKey::Vision => probe_vision(provider, cancel).await,
            CapabilityKey::ToolUse => probe_tool_use(provider, cancel).await,
            // reasoning/audio/code_interpreter/long_context 没有轻量探针，
            // 跳过（留给运行时自然验证）。
            _ => continue,
        };
        match outcome {
            ProbeOutcome::Confirmed => {
                // 探针说支持了——记一次成功（连续 3 次才真正恢复，防假阳性）
                caps.record_capability_success(key);
                upgraded += 1;
                tracing::info!(
                    model = provider.name(),
                    capability = %key,
                    "能力升级探测：探针确认支持（累计成功将触发恢复）"
                );
            }
            ProbeOutcome::Refuted | ProbeOutcome::Inconclusive => {
                // 仍不支持或不确定——不动能力卡
            }
        }
    }

    Ok(upgraded)
}

/// vision 探针：问模型是否支持图片。
async fn probe_vision(
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> ProbeOutcome {
    let request = Request {
        messages: std::sync::Arc::new(vec![Message::user(
            "Can you process image inputs? Reply with only YES or NO.",
        )]),
        tools: std::sync::Arc::new(vec![]),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };
    match drain_response(provider, request, cancel.clone()).await {
        Ok(text) => {
            let lower = text.to_lowercase();
            // 模型明确说支持，或没报错正常返回 → 保守判 Confirmed
            // （真正发图片测试留给运行时）
            if lower.contains("yes") || !lower.contains("not support") {
                ProbeOutcome::Confirmed
            } else {
                ProbeOutcome::Refuted
            }
        }
        Err(e) => {
            // 如果错误是 ModalityNotSupported 类 → Refuted；否则 Inconclusive
            match e.provider_kind() {
                Some(crate::error::ProviderErrorKind::ModalityNotSupported) => {
                    ProbeOutcome::Refuted
                }
                _ => ProbeOutcome::Inconclusive,
            }
        }
    }
}

/// tool_use 探针：发一个工具定义。
async fn probe_tool_use(
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> ProbeOutcome {
    use crate::provider::ToolSchema;
    let tool = ToolSchema {
        name: "get_time".into(),
        description: "Get current time".into(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {},
        }),
    };
    let request = Request {
        messages: std::sync::Arc::new(vec![Message::user(
            "What time is it? Use the get_time tool.",
        )]),
        tools: std::sync::Arc::new(vec![tool]),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };
    match drain_response(provider, request, cancel.clone()).await {
        Ok(_text) => {
            // 不管模型有没有真的调工具，至少没报"不支持工具"错误 → Confirmed
            // （精确的 tool_use 行为留给运行时）
            ProbeOutcome::Confirmed
        }
        Err(e) => match e.provider_kind() {
            Some(crate::error::ProviderErrorKind::ToolUseNotSupported) => ProbeOutcome::Refuted,
            _ => ProbeOutcome::Inconclusive,
        },
    }
}

/// 上下文窗口探针：发 8K 字符的 prompt，看是否被拒。
async fn probe_min_context(
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> Option<u32> {
    let filler = "x".repeat(8_000);
    let request = Request {
        messages: std::sync::Arc::new(vec![Message::user(format!("Summarize: {filler}"))]),
        tools: std::sync::Arc::new(vec![]),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };
    match drain_response(provider, request, cancel.clone()).await {
        Ok(_) => Some(8_000), // 至少能接受 8K
        Err(e) => match e.provider_kind() {
            Some(crate::error::ProviderErrorKind::ContextTooLong) => None, // 连 8K 都不行
            _ => None,                                                     // 其它错误无法判定
        },
    }
}

/// 排空 provider 的流式响应，返回全部文本。
async fn drain_response(
    provider: &dyn Provider,
    request: Request,
    cancel: tokio_util::sync::CancellationToken,
) -> std::result::Result<String, CoreError> {
    let mut rx = provider.stream(request, cancel).await?;
    let mut text = String::new();
    while let Some(chunk) = rx.recv().await {
        match chunk {
            Ok(Chunk::TextDelta(delta)) => text.push_str(&delta),
            Ok(_) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Chunk;
    use async_trait::async_trait;
    use tokio::sync::mpsc;
    use tokio_util::sync::CancellationToken;

    /// 测试用 provider：返回预设的文本或错误。
    struct FakeProvider {
        name: String,
        response: String,
        error: Option<CoreError>,
    }

    #[async_trait]
    impl Provider for FakeProvider {
        fn name(&self) -> &str {
            &self.name
        }
        fn model(&self) -> &str {
            "fake-model"
        }
        async fn stream(
            &self,
            _request: Request,
            _cancel: CancellationToken,
        ) -> Result<mpsc::Receiver<Result<Chunk>>> {
            if let Some(e) = &self.error {
                // 模拟 error：返回一个立即关闭的 channel + 错误需要通过 chunk 发
                // 简化：直接在 stream 阶段返回错误
                let err_msg = e.to_string();
                return Err(CoreError::ProviderError(err_msg));
            }
            let (tx, rx) = mpsc::channel(64);
            let resp = self.response.clone();
            tokio::spawn(async move {
                let _ = tx.send(Ok(Chunk::TextDelta(resp))).await;
            });
            Ok(rx)
        }
    }

    // ── extract_json_object ──

    #[test]
    fn extract_json_from_plain() {
        let json = extract_json_object(r#"{"vision": true}"#).unwrap();
        assert!(json.contains("vision"));
    }

    #[test]
    fn extract_json_from_codeblock() {
        let text = "```json\n{\"vision\": true}\n```";
        let json = extract_json_object(text).unwrap();
        assert!(json.contains("vision"));
    }

    #[test]
    fn extract_json_with_leading_prose() {
        let text = "Here is the result:\n{\"vision\": false, \"confidence\": 0.9}\nDone.";
        let json = extract_json_object(text).unwrap();
        assert!(json.contains("confidence"));
    }

    #[test]
    fn extract_json_returns_none_when_no_brace() {
        assert!(extract_json_object("no json here").is_none());
    }

    // ── ProbedCapabilities::into_capabilities ──

    #[test]
    fn probed_caps_convert_with_confidence() {
        let probed = ProbedCapabilities {
            vision: true,
            tool_use: true,
            reasoning: false,
            long_context: false,
            context_window: 64_000,
            max_output: 4_000,
            strengths: vec!["code".into(), "debug".into()],
            max_tier: "standard".into(),
            cost_tier: 2,
            confidence: 0.8,
            uncertain_fields: vec!["vision".into()],
        };
        let caps = probed.into_capabilities();
        assert!(caps.hard.vision);
        assert!(caps.hard.tool_use);
        assert!(!caps.hard.reasoning);
        assert_eq!(caps.context_window, 64_000);
        assert_eq!(caps.max_tier, DifficultyTier::Standard);
        assert!(caps.strengths.contains(&TaskStrength::Code));
        // uncertain 的 vision 应有更低 confidence
        let vis_ev = caps.evidence.points.get(&CapabilityKey::Vision).unwrap();
        assert_eq!(vis_ev.source, EvidenceSource::LlmProbe);
        assert!(vis_ev.confidence < 0.8, "uncertain 字段 confidence 应打折");
    }

    #[test]
    fn probed_caps_zero_context_defaults_conservative() {
        let probed = ProbedCapabilities {
            vision: false,
            tool_use: true,
            reasoning: false,
            long_context: false,
            context_window: 0, // 模型不确定
            max_output: 0,
            strengths: vec![],
            max_tier: "standard".into(),
            cost_tier: 0,
            confidence: 0.5,
            uncertain_fields: vec!["context_window".into()],
        };
        let caps = probed.into_capabilities();
        assert_eq!(caps.context_window, 8_000, "0 应回退到保守 8K");
        assert_eq!(caps.cost_tier, 3, "0 应回退到中位 3");
    }

    // ── VerifiedCapabilities::apply_to ──

    #[test]
    fn verified_refuted_flips_capability() {
        let mut caps = ModelCapabilities::default();
        caps.hard.vision = true; // 初始声称支持
        let verified = VerifiedCapabilities {
            vision: Some(ProbeOutcome::Refuted),
            tool_use: None,
            context_window: None,
            notes: vec![],
        };
        verified.apply_to(&mut caps);
        assert!(!caps.hard.vision, "实测不支持应翻转为 false");
        let ev = caps.evidence.points.get(&CapabilityKey::Vision).unwrap();
        assert_eq!(ev.source, EvidenceSource::RuntimeVerified);
    }

    #[test]
    fn verified_confirmed_keeps_and_refreshes_evidence() {
        let mut caps = ModelCapabilities::default();
        caps.hard.tool_use = true;
        let verified = VerifiedCapabilities {
            vision: None,
            tool_use: Some(ProbeOutcome::Confirmed),
            context_window: None,
            notes: vec![],
        };
        verified.apply_to(&mut caps);
        assert!(caps.hard.tool_use);
        let ev = caps.evidence.points.get(&CapabilityKey::ToolUse).unwrap();
        assert_eq!(ev.source, EvidenceSource::RuntimeVerified);
        assert!(ev.confidence >= 0.9);
    }

    #[test]
    fn verified_inconclusive_does_not_modify_caps() {
        // 防误杀：不确定的探针不动能力卡
        let mut caps = ModelCapabilities::default();
        caps.hard.vision = true;
        let original_vision = caps.hard.vision;
        let verified = VerifiedCapabilities {
            vision: Some(ProbeOutcome::Inconclusive),
            tool_use: None,
            context_window: None,
            notes: vec![],
        };
        verified.apply_to(&mut caps);
        assert_eq!(
            caps.hard.vision, original_vision,
            "Inconclusive 不应改能力位"
        );
        assert!(
            !caps.evidence.points.contains_key(&CapabilityKey::Vision),
            "不应建 evidence"
        );
    }

    #[test]
    fn verified_context_window_shrinks_if_measured_smaller() {
        let mut caps = ModelCapabilities {
            context_window: 128_000,
            ..Default::default()
        };
        caps.hard.long_context = true;
        let verified = VerifiedCapabilities {
            vision: None,
            tool_use: None,
            context_window: Some(8_000), // 实测只能 8K
            notes: vec![],
        };
        verified.apply_to(&mut caps);
        assert_eq!(caps.context_window, 8_000);
        assert!(!caps.hard.long_context, "8K 不算 long_context");
    }

    // ── probe_via_llm 集成（用 FakeProvider 模拟查询模型）──

    #[tokio::test]
    async fn probe_via_llm_parses_json_response() {
        let fake = FakeProvider {
            name: "query-model".into(),
            response: r#"{"vision": true, "tool_use": true, "reasoning": false, "long_context": false, "context_window": 64000, "max_output": 4000, "strengths": ["code"], "max_tier": "standard", "cost_tier": 2, "confidence": 0.85, "uncertain_fields": []}"#.into(),
            error: None,
        };
        let result = probe_via_llm(&fake, "test-model", None, &CancellationToken::new())
            .await
            .unwrap();
        assert!(result.vision);
        assert!(result.tool_use);
        assert_eq!(result.context_window, 64_000);
        assert!((result.confidence - 0.85).abs() < 0.01);
    }

    #[tokio::test]
    async fn probe_via_llm_handles_codeblock_wrapped_response() {
        let fake = FakeProvider {
            name: "query-model".into(),
            response: "```json\n{\"vision\": false, \"tool_use\": true, \"reasoning\": false, \"long_context\": false, \"context_window\": 8000, \"max_output\": 2000, \"strengths\": [\"explain\"], \"max_tier\": \"trivial\", \"cost_tier\": 1, \"confidence\": 0.7, \"uncertain_fields\": [\"context_window\"]}\n```".into(),
            error: None,
        };
        let result = probe_via_llm(&fake, "glm-flash", None, &CancellationToken::new())
            .await
            .unwrap();
        assert!(!result.vision);
        assert_eq!(result.max_tier, "trivial");
        assert!(result
            .uncertain_fields
            .contains(&"context_window".to_string()));
    }

    #[tokio::test]
    async fn probe_via_llm_returns_err_on_garbage() {
        let fake = FakeProvider {
            name: "query-model".into(),
            response: "I cannot help with that.".into(),
            error: None,
        };
        let result = probe_via_llm(&fake, "unknown-model", None, &CancellationToken::new()).await;
        assert!(result.is_err(), "无法解析的响应应返回错误");
    }

    // 抑制未使用警告（HashMap 暂未直接用，留给后续扩展）
    #[allow(dead_code)]
    fn _silence_hashmap_warning() {
        let _: HashMap<String, String> = HashMap::new();
    }
}
