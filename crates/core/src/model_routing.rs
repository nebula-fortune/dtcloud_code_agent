//! Model routing — 自动按任务类型分配模型。
//!
//! 对标 oh-my-openagent 的 model routing 功能。根据用户 prompt 自动检测任务类型
//! (plan/code/review/explain)，按 `[routing]` 配置段选择合适的模型，免去手动
//! `/model` 切换。
//!
//! 检测逻辑基于关键词匹配（轻量级，无需额外 LLM 调用）：
//! - plan:   设计、架构、规划、方案、重构方案
//! - code:   编写、修改、实现、修复、添加、创建
//! - review: 审查、检查、审计、review、安全
//! - explain: 解释、分析、是什么、为什么、如何

use dtcloud_code_config::RoutingConfig;
use dtcloud_code_config::RoutingRules;

/// Detected task category from a user prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskCategory {
    Plan,
    Code,
    Review,
    Explain,
}

impl TaskCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            TaskCategory::Plan => "plan",
            TaskCategory::Code => "code",
            TaskCategory::Review => "review",
            TaskCategory::Explain => "explain",
        }
    }
}

/// Detects the task category from a user prompt using keyword matching.
pub fn classify_task(prompt: &str) -> TaskCategory {
    let lower = prompt.to_lowercase();

    // Plan keywords — 设计、架构、规划
    let plan_kw = [
        "设计", "架构", "规划", "方案", "重构方案", "技术选型",
        "architecture", "design", "plan", "blueprint", "refactor plan",
        "系统设计", "模块设计", "接口设计",
    ];
    // Code keywords — 编写、修改、修复
    let code_kw = [
        "编写", "修改", "实现", "修复", "添加", "创建", "写一个",
        "implement", "fix", "add", "create", "build", "code",
        "重构", "优化", "改", "bug", "错误", "报错",
        "feature", "功能", "开发",
    ];
    // Review keywords — 审查、检查
    let review_kw = [
        "审查", "检查", "审计", "review", "audit", "security",
        "安全漏洞", "代码质量", "lint", "漏洞", "合规",
    ];
    // Explain keywords — 解释、分析
    let explain_kw = [
        "解释", "分析", "为什么", "如何", "是什么", "怎么回事",
        "explain", "why", "how", "what is", "describe",
        "总结", "概括", "介绍一下",
    ];

    // Check in priority order: plan → review → code → explain
    if plan_kw.iter().any(|kw| lower.contains(kw)) {
        return TaskCategory::Plan;
    }
    if review_kw.iter().any(|kw| lower.contains(kw)) {
        return TaskCategory::Review;
    }
    if code_kw.iter().any(|kw| lower.contains(kw)) {
        return TaskCategory::Code;
    }
    if explain_kw.iter().any(|kw| lower.contains(kw)) {
        return TaskCategory::Explain;
    }

    // Default: treat as code task (most common)
    TaskCategory::Code
}

/// Route a task to the appropriate model based on config.
/// Returns `Some(model_name)` if a model override should be applied,
/// or `None` if the default model should be used.
pub fn route_model(config: &RoutingConfig, prompt: &str) -> Option<String> {
    if !config.enabled {
        return None;
    }
    let category = classify_task(prompt);
    match category {
        TaskCategory::Plan => config.rules.plan.clone(),
        TaskCategory::Code => config.rules.code.clone(),
        TaskCategory::Review => config.rules.review.clone(),
        TaskCategory::Explain => config.rules.explain.clone(),
    }
    .or_else(|| config.rules.default.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_plan_by_architecture() {
        assert_eq!(classify_task("设计一个用户认证系统"), TaskCategory::Plan);
        assert_eq!(classify_task("plan the database schema"), TaskCategory::Plan);
    }

    #[test]
    fn classify_code_by_fix() {
        assert_eq!(classify_task("修复登录页面的bug"), TaskCategory::Code);
        assert_eq!(classify_task("implement the login API"), TaskCategory::Code);
    }

    #[test]
    fn classify_review_by_audit() {
        assert_eq!(classify_task("审查这段代码的安全性"), TaskCategory::Review);
        assert_eq!(classify_task("review the pull request"), TaskCategory::Review);
    }

    #[test]
    fn classify_explain_by_why() {
        assert_eq!(classify_task("解释一下这个函数的作用"), TaskCategory::Explain);
        assert_eq!(classify_task("how does the auth flow work"), TaskCategory::Explain);
    }

    #[test]
    fn classify_defaults_to_code() {
        assert_eq!(classify_task("做一个TODO列表"), TaskCategory::Code);
    }

    #[test]
    fn classify_plan_has_priority_over_code() {
        // "重新设计" matches both plan (设计) and code (重构) → plan wins
        assert_eq!(classify_task("重新设计用户界面"), TaskCategory::Plan);
    }

    #[test]
    fn route_disabled_returns_none() {
        let config = RoutingConfig::default();
        assert_eq!(route_model(&config, "fix the bug"), None);
    }

    #[test]
    fn route_returns_matching_model() {
        let config = RoutingConfig {
            enabled: true,
            rules: RoutingRules {
                code: Some("deepseek-chat".into()),
                plan: Some("claude-sonnet".into()),
                review: Some("claude-opus".into()),
                explain: None,
                default: Some("deepseek-chat".into()),
            },
        };
        assert_eq!(route_model(&config, "设计数据库"), Some("claude-sonnet".into()));
        assert_eq!(route_model(&config, "fix the bug"), Some("deepseek-chat".into()));
        assert_eq!(route_model(&config, "解释一段代码的作用"), Some("deepseek-chat".into())); // explain→None→default
    }
}
