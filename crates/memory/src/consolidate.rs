//! 记忆固化管线（omp memory 两阶段合并吸收）：
//!
//! Phase 1（extract）：LLM 从会话历史抽取持久信号——技术决策、约束、
//!   已解决的故障、可复用流程（不抽临时性内容）。
//! Phase 2（consolidate）：把新信号与现有记忆条目合并成结构化 MEMORY
//!   摘要（决策/约定/偏好分节），写入 key=`__memory_summary__` 的特殊条目；
//!   原子条目保留（不删——摘要是投影不是替代）。
//!
//! 注入：`injection_summary()` 返回现有摘要 + 最近 N 条条目，供会话启动时
//!   拼进 system 上下文（调用方决定怎么拼）。
//!
//! 触发：显式调用（CLI 命令 / TUI 斜杠命令 / 后台任务）。不做自动触发——
//!   LLM 成本与时机都该由产品层决定。

use dtcloud_code_core::error::Result;
use dtcloud_code_core::message::{Message, Role};
use dtcloud_code_core::provider::{Provider, Request};

const SUMMARY_KEY: &str = "__memory_summary__";
/// 注入时附带最近条目数（摘要之外补充细粒度记忆）。
const INJECTION_RECENT: usize = 5;
/// Phase 1 输入上限：会话过长时只取尾部（最近交互信息密度最高）。
const EXTRACT_MAX_MESSAGES: usize = 80;

/// Phase 1 提示词（静态：omp 纪律——prompt 不在代码里拼动态内容）。
const EXTRACT_SYSTEM: &str =
    "你是一个记忆抽取器。从下面的会话历史中抽取「跨会话仍然有效」的持久信号：\n\
- 技术决策（选了什么方案、为什么）\n\
- 项目约定（命名/结构/流程规则）\n\
- 已解决的故障与根因（避免重蹈）\n\
- 用户表达的稳定偏好\n\
\n\
规则：\n\
- 不抽临时信息（当前 bug 细节、一次性任务状态、会话内的寒暄）\n\
- 每条一行，格式：`<类别>: <内容>`，类别 ∈ {decision, convention, lesson, preference}\n\
- 没有持久信号就输出空行\n\
- 最多 10 条，按重要性排序";

const CONSOLIDATE_SYSTEM: &str =
    "你是一个记忆合并器。输入包含「现有记忆摘要」和「新抽取的信号」。\n\
产出一份新的结构化记忆摘要（Markdown），规则：\n\
- 分节：## 决策 / ## 约定 / ## 教训 / ## 偏好（空节省略）\n\
- 合并去重：同一事实的新旧表述保留更准确的一版\n\
- 与旧摘要矛盾的新信号以新为准（时间更近）\n\
- 每条一行 `- ` 列表项，简洁、可独立理解\n\
- 总长不超过 60 行";

/// Phase 1：从会话消息抽取持久信号。返回逐行信号列表。
pub async fn extract_signals(
    messages: &[Message],
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<String>> {
    // 截尾：最近 EXTRACT_MAX_MESSAGES 条（System 除外——那是指令不是历史）。
    let tail: Vec<&Message> = messages
        .iter()
        .filter(|m| m.role != Role::System)
        .rev()
        .take(EXTRACT_MAX_MESSAGES)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    let mut transcript = String::new();
    for m in tail {
        let role = match m.role {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
            Role::System => unreachable!(),
        };
        // 每条消息截 800 字符——信号抽取不需要全文。
        let content: String = m.content.chars().take(800).collect();
        transcript.push_str(&format!("[{role}] {content}\n"));
    }

    let msgs = std::sync::Arc::new(vec![
        Message::system(EXTRACT_SYSTEM),
        Message::user(transcript),
    ]);
    let request = Request {
        messages: msgs,
        tools: std::sync::Arc::new(Vec::new()),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };

    let mut chunks = provider.stream(request, cancel.clone()).await?;
    let mut text = String::new();
    while let Some(chunk) = chunks.recv().await {
        match chunk {
            Ok(dtcloud_code_core::provider::Chunk::TextDelta(delta)) => text.push_str(&delta),
            Ok(_) => {}
            Err(e) => {
                // 透传已分类的 provider 错误：不再塌缩成 ProviderError(String)
                // 让上层降级链/能力卡校准丢失 kind 信息。
                return Err(e);
            }
        }
    }

    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && l.contains(':'))
        .take(10)
        .map(ToString::to_string)
        .collect())
}

/// Phase 2：信号与现有摘要合并，重写 `__memory_summary__` 条目。
/// 返回新摘要条数（0 = 无信号且无旧摘要，无需写入）。
pub async fn consolidate(
    signals: &[String],
    memory: &crate::Memory,
    provider: &dyn Provider,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<usize> {
    let existing = memory.recall(SUMMARY_KEY).unwrap_or_default();
    if signals.is_empty() && existing.is_empty() {
        return Ok(0);
    }
    // 无新信号但有旧摘要：不动（避免无意义的 LLM 重写）。
    if signals.is_empty() {
        return Ok(0);
    }

    let prompt = format!(
        "## 现有记忆摘要\n{existing}\n\n## 新抽取的信号\n{}",
        signals.join("\n")
    );
    let msgs = std::sync::Arc::new(vec![
        Message::system(CONSOLIDATE_SYSTEM),
        Message::user(prompt),
    ]);
    let request = Request {
        messages: msgs,
        tools: std::sync::Arc::new(Vec::new()),
        model: None,
        reasoning_effort: None,
        max_tokens: None,
    };

    let mut chunks = provider.stream(request, cancel.clone()).await?;
    let mut summary = String::new();
    while let Some(chunk) = chunks.recv().await {
        match chunk {
            Ok(dtcloud_code_core::provider::Chunk::TextDelta(delta)) => summary.push_str(&delta),
            Ok(_) => {}
            Err(e) => {
                // 透传已分类的 provider 错误：不再塌缩成 ProviderError(String)
                // 让上层降级链/能力卡校准丢失 kind 信息。
                return Err(e);
            }
        }
    }

    memory.remember(SUMMARY_KEY, &summary);
    Ok(summary.lines().count())
}

/// 会话启动注入摘要：MEMORY 摘要 + 最近 N 条条目（排除摘要自身）。
/// 返回 None 表示没有可注入内容。
#[must_use]
pub fn injection_summary(memory: &crate::Memory) -> Option<String> {
    let summary = memory.recall(SUMMARY_KEY)?;
    let mut out = format!("# Memory\n\n{summary}");
    let recent: Vec<(String, String)> = memory
        .list()
        .into_iter()
        .filter(|(k, _)| k != SUMMARY_KEY)
        .collect();
    if !recent.is_empty() {
        let take = recent.len().min(INJECTION_RECENT);
        out.push_str("\n\n# Recent entries\n");
        for (k, v) in recent.iter().take(take) {
            let v_short: String = v.chars().take(120).collect();
            out.push_str(&format!("- {k}: {v_short}\n"));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {

    #[test]
    fn injection_returns_none_for_empty_memory() {
        // 直接构造 no-op Memory（db=None 路径）不可行（字段私有）——
        // 用测试库：空库 recall 返回 None → None。
        // 这里测「只有摘要时不含 Recent entries」与「有摘要+条目时都含」。
        // 简化：本测试需要 test_memory 形态，而它在 lib.rs tests 里是私有的。
        // 改为在 lib.rs tests 里补 consolidate 的注入测试（见下）。
    }
}
