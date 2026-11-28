//! Error types for dtcloud-code-core.
//!
//! ## ProviderErrorTyped vs ProviderError
//!
//! 历史上所有 provider 错误都塞进 `ProviderError(String)`——一个不透明字符串，
//! 上层（降级链、重试逻辑、能力卡校准）无法结构化判断"这个错误该重试、该
//! 降级、还是该反馈到能力卡"。这正是误杀的根源：额度耗尽、网络抖动这类
//! 瞬态错误会被当成"模型能力不行"而永久拉黑一个好模型。
//!
//! `ProviderErrorTyped` 携带 [`ProviderErrorKind`] 分类，是降级链和重试逻辑
//! 的核心决策依据。旧的 `ProviderError(String)` 保留给无法分类的杂项错误
//! （向前兼容，所有现有调用点无需改动即可继续编译）。

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum CoreError {
    #[error("provider not found: {0}")]
    ProviderNotFound(String),

    #[error("tool not found: {0}")]
    ToolNotFound(String),

    /// 结构化 provider 错误——携带分类，供降级链/重试逻辑判断。
    ///
    /// 降级链据此决定：同模型重试 / 换模型降级 / 直接报错。
    /// 能力卡校准据此决定：是否把这次失败记入模型能力（只有
    /// [`ProviderErrorKind::is_capability_issue`] 为 true 才记）。
    /// 这是防误杀的核心——额度、网络、限流类错误绝不污染能力卡。
    #[error("provider error ({kind}) [{provider}] (status {status:?}): {message}")]
    ProviderErrorTyped {
        kind: ProviderErrorKind,
        /// HTTP 状态码（有则填，流式/连接级错误可能为 None）。
        status: Option<u16>,
        /// 人类可读描述（已脱敏）。
        message: String,
        /// 哪个 provider 报的（用于日志和降级链定位）。
        provider: String,
        /// 429 / 配额耗尽时服务器返回的 `Retry-After`（秒）。
        /// 熔断器据此动态决定冷却时长（商汤 1500 次/5h 窗口场景：
        /// Retry-After=18000 → 熔断 5 小时，而非默认 60s）。
        /// None = 服务器没给，熔断器用配置默认值。
        retry_after_secs: Option<u64>,
    },

    /// 旧的字符串变体保留，用于无法分类的错误（向前兼容）。
    ///
    /// 新代码应优先使用 [`CoreError::ProviderErrorTyped`]。此变体保留是为了
    /// 不破坏现有调用点（`sse.rs` 流错误、provider 构造错误等暂时无法分类
    /// 的场景），未来逐步迁移。
    #[error("provider error: {0}")]
    ProviderError(String),

    #[error("tool error: {0}")]
    ToolError(String),

    /// 结构化工具错误——携带分类，供宿主统计/分流与错误文案回归测试。
    ///
    /// 与 [`CoreError::ProviderErrorTyped`] 同款分层：`message` 是模型可见
    /// 的人类文案（已含「错在哪 + 恢复路径」），`kind` 是机器可判的稳定
    /// 分类。Display 输出 `[{kind}] {message}` 且**逐字节稳定**——错误文案
    /// 即 API，文案变更必须改 fixture（RFC batch8 S1）。构造点集中在
    /// [`crate::tool_errors`]，工具不应手写变体。
    #[error("[{kind}] {message}")]
    ToolErrorTyped {
        kind: ToolErrorKind,
        /// 模型可见文案（omp 风格：错在哪 + 常见原因 + 恢复路径）。
        message: String,
    },

    #[error("config error: {0}")]
    ConfigError(String),

    #[error("max steps exceeded")]
    MaxStepsExceeded,

    #[error("quota exceeded")]
    QuotaExceeded,

    /// Goal token 预算耗尽（batch13，对标 Qwen Code）：不是硬杀——turn 边界
    /// 已先给过软收尾机会；此错误的语义是「目标转 Paused，读 handoff note，
    /// 显式 reset 后才能续跑」。
    #[error("goal budget exhausted")]
    BudgetExceeded,

    #[error("cancelled")]
    Cancelled,

    #[error("JSON error: {0}")]
    JsonError(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, CoreError>;

impl CoreError {
    /// 如果是 provider 类错误（typed 或 legacy），返回其分类；
    /// legacy 字符串变体返回 [`ProviderErrorKind::Unknown`]。
    ///
    /// 降级链用这个方法统一判断，无需分别 match 两个变体。
    #[must_use]
    pub fn provider_kind(&self) -> Option<ProviderErrorKind> {
        match self {
            CoreError::ProviderErrorTyped { kind, .. } => Some(*kind),
            CoreError::ProviderError(_) => Some(ProviderErrorKind::Unknown),
            _ => None,
        }
    }

    /// 如果是 provider 类错误，返回其人类可读消息。
    #[must_use]
    pub fn provider_message(&self) -> Option<&str> {
        match self {
            CoreError::ProviderErrorTyped { message, .. } => Some(message),
            CoreError::ProviderError(s) => Some(s),
            _ => None,
        }
    }

    /// 该错误是否值得在同一模型上重试。
    ///
    /// 等价于 `self.provider_kind().map(|k| k.is_retryable()).unwrap_or(false)`，
    /// 提供便捷入口。
    #[must_use]
    pub fn is_retryable_provider_error(&self) -> bool {
        self.provider_kind()
            .is_some_and(ProviderErrorKind::is_retryable)
    }

    /// 该错误是否反映模型**能力**问题（应反馈到能力卡）。
    ///
    /// 注意：`RateLimited` / `InsufficientBalance` / `Network` / `Timeout`
    /// 全部返回 false——这是防误杀的关键，额度/网络问题绝不污染能力卡。
    #[must_use]
    pub fn is_capability_issue(&self) -> bool {
        self.provider_kind()
            .is_some_and(ProviderErrorKind::is_capability_issue)
    }

    /// 该错误是否应该触发降级（换模型）。
    #[must_use]
    pub fn should_failover(&self) -> bool {
        self.provider_kind()
            .is_some_and(ProviderErrorKind::should_failover)
    }
}

/// 工具错误的分类。宿主按 kind 统计/分流，不解析文案；fixture harness
/// 按 kind 断言错误文案回归（RFC batch8 S1）。命名与 [`ProviderErrorKind`]
/// 一致走蛇形小写。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolErrorKind {
    /// 目标内容在文件中不存在（edit 的 old_string 未命中）。
    NotFound,
    /// 目标文件无法读取（不存在、权限、是目录等）。
    ReadFailed,
    /// old_string 多命中且未带 replace_all。
    AmbiguousMatch,
    /// expect_tag 与磁盘现状不符——基于过期读缓存的编辑被拒绝。
    StaleTag,
    /// 文件沙箱拒绝该路径。
    SandboxDenied,
    /// 工具入参不完整或不可解析。
    InvalidArgs,
    /// 补丁体不合法（hunk 头、上下文行、路径走私等，S2 起使用）。
    InvalidPatch,
    /// 落盘失败（原子写任一步失败）。
    WriteFailed,
    /// loop_guard 判定的 identical-payload 循环（S4 启用文案升级）。
    LoopGuard,
}

impl std::fmt::Display for ToolErrorKind {
    /// 蛇形小写名（与 serde `rename_all = "snake_case"` 一致），
    /// 让 `#[error("[{kind}] {message}")]` 能格式化，且日志/JSON 字段统一。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 手写 match 与 ProviderErrorKind 同款，避免 serde 反射开销与漂移。
        match self {
            Self::NotFound => f.write_str("not_found"),
            Self::ReadFailed => f.write_str("read_failed"),
            Self::AmbiguousMatch => f.write_str("ambiguous_match"),
            Self::StaleTag => f.write_str("stale_tag"),
            Self::SandboxDenied => f.write_str("sandbox_denied"),
            Self::InvalidArgs => f.write_str("invalid_args"),
            Self::InvalidPatch => f.write_str("invalid_patch"),
            Self::WriteFailed => f.write_str("write_failed"),
            Self::LoopGuard => f.write_str("loop_guard"),
        }
    }
}

/// Provider 错误的分类。降级链和重试逻辑的核心决策依据。
///
/// 分类原则（防误杀的三道分界线）：
/// 1. [`is_retryable`](Self::is_retryable) — 同模型重试：瞬态错误（限流/网络/5xx）
/// 2. [`should_failover`](Self::should_failover) — 换模型降级：能力问题 + 服务方持久故障
/// 3. [`is_capability_issue`](Self::is_capability_issue) — 写能力卡：只有真能力问题
///
/// **关键防误杀设计**：`RateLimited` / `InsufficientBalance` / `Network` / `Timeout`
/// 这四个的 `is_capability_issue()` 全部返回 false。额度、网络问题绝不会污染能力卡。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProviderErrorKind {
    // ── 瞬态错误：可重试，不该降级（重试耗尽前）、不该影响能力卡 ──
    /// 429 限流 / 配额耗尽（窗口内）。重试或等窗口刷新即可恢复。
    ///
    /// 防误杀：绝不写能力卡。模型本身没问题，只是当前窗口请求太密。
    RateLimited,

    /// 余额不足 / 订阅到期（402 / 403 with payment message）。
    ///
    /// 防误杀：绝不写能力卡。对用户是"充值前一直不可用"，但模型能力本身没问题。
    /// 降级链应跳过此模型换下一个，但不记入能力卡。
    InsufficientBalance,

    /// 5xx 服务端错误（500/502/503/504）。服务方临时故障。
    ///
    /// 防误杀：绝不写能力卡。服务方故障不代表模型能力差。
    ServerError,

    /// 网络层错误（连接超时、DNS、TLS、连接重置）。
    ///
    /// 防误杀：绝不写能力卡。网络抖动非模型锅。
    Network,

    /// 请求超时（408 / 客户端 timeout）。
    ///
    /// 防误杀：绝不写能力卡。可能是网络慢，不代表模型不行。
    Timeout,

    /// 服务方过载（Anthropic `overloaded_error`）。
    ///
    /// 防误杀：绝不写能力卡。服务方容量问题，瞬时性。
    Overloaded,

    // ── 永久错误：重试无意义，但也不一定是模型能力问题 ──
    /// 401 未授权 / 403 禁止（key 错、权限不足）。配置问题，非能力问题。
    ///
    /// 防误杀：绝不写能力卡。这是用户的配置错误，不是模型的错。
    AuthFailed,

    /// 400 请求格式错。可能是客户端 bug，也可能是模型不支持某参数。
    ///
    /// 注意：400 的 body 可能暗含能力问题（如 "context too long"），
    /// 上层分类函数（`classify_http_error`）会把这类 400 细分到
    /// `ContextTooLong` / `ModalityNotSupported` 等能力变体，
    /// 只有无法细分的 400 才落回此处的 `BadRequest`。
    BadRequest,

    /// 模型不存在（404 model not found）。配置错了模型名。
    ///
    /// 防误杀：绝不写能力卡。用户配置错误，提示修正即可。
    ModelNotFound,

    // ── 能力错误：这才是该反馈到能力卡的 ──
    /// 内容超过模型上下文窗口。
    ///
    /// 写能力卡：把 `context_window` 调小到实际触发的值。
    ContextTooLong,

    /// 模型不支持图片/多模态输入（400 with image-related message）。
    ///
    /// 写能力卡：把 `hard.vision`（或对应模态）翻成 false。
    /// 这是用户"发图片但模型不支持"场景的对应分类。
    ModalityNotSupported,

    /// 模型不支持工具/function calling。
    ///
    /// 写能力卡：把 `hard.tool_use` 翻成 false。
    ToolUseNotSupported,

    /// 内容被安全策略拒绝（内容审核）。
    ///
    /// 写能力卡：谨慎记——可能是偶发（特定内容触发），连续多次才算。
    ContentFiltered,

    // ── 流式错误：拿到响应头后流中断 ──
    /// 流中途断开（服务器关闭连接、网络抖动）。
    ///
    /// 防误杀：通常瞬态，重试 1-2 次同模型；多次才考虑降级。不写能力卡。
    StreamInterrupted,

    /// 流结束但产出为空（模型没生成任何内容）。
    ///
    /// 边界情况：可能是模型 bug，也可能是网络截断。降 reliability 但谨慎翻转能力位。
    EmptyStream,

    // ── 兜底 ──
    /// 无法分类的错误。降级链对这类错误采用保守策略：降级但不写能力卡。
    #[default]
    Unknown,
}

impl ProviderErrorKind {
    /// 这个错误是否值得重试（同一模型）。
    ///
    /// 瞬态错误（限流/网络/5xx/过载/流中断/空流）返回 true。
    /// 能力错误和配置错误返回 false——重试也不会成功。
    #[must_use]
    pub fn is_retryable(self) -> bool {
        matches!(
            self,
            Self::RateLimited
                | Self::ServerError
                | Self::Network
                | Self::Timeout
                | Self::Overloaded
                | Self::StreamInterrupted
                | Self::EmptyStream
        )
    }

    /// 这个错误是否反映模型**能力**问题（该反馈到能力卡）。
    ///
    /// **防误杀核心**：`RateLimited` / `InsufficientBalance` / `Network` /
    /// `Timeout` / `ServerError` / `Overloaded` / `AuthFailed` /
    /// `ModelNotFound` / `StreamInterrupted` 全部返回 false。
    /// 只有 `ContextTooLong` / `ModalityNotSupported` / `ToolUseNotSupported` /
    /// `ContentFiltered` 返回 true——这些才是模型本身的能力缺陷。
    /// `EmptyStream` 返回 false（边界情况，由调用方按次数降 reliability）。
    #[must_use]
    pub fn is_capability_issue(self) -> bool {
        matches!(
            self,
            Self::ContextTooLong
                | Self::ModalityNotSupported
                | Self::ToolUseNotSupported
                | Self::ContentFiltered
        )
    }

    /// 这个错误是否应该触发降级（换模型）。
    ///
    /// 区别于 `is_retryable`：
    /// - `is_retryable` = "同模型再试"（瞬态错误，重试可能成功）
    /// - `should_failover` = "换模型"（这个模型干不了，或这个服务方挂了）
    ///
    /// 规则：
    /// - 能力问题 → 立即换模型（这个模型干不了这活）
    /// - 服务方持久故障（ServerError/Overloaded 重试耗尽后）→ 换模型
    /// - 配置错误（AuthFailed/ModelNotFound）→ 换模型（但提示用户修配置）
    /// - 瞬态错误（RateLimited/Network/Timeout）→ **不**直接 failover，
    ///   先重试，重试耗尽由降级链上层决定是否 failover
    /// - StreamInterrupted/EmptyStream → 不直接 failover，先重试
    #[must_use]
    pub fn should_failover(self) -> bool {
        match self {
            // 能力问题：立即换模型
            Self::ContextTooLong
            | Self::ModalityNotSupported
            | Self::ToolUseNotSupported
            | Self::ContentFiltered => true,
            // 服务方持久故障：换模型（重试已在 provider 内层做过）
            Self::ServerError | Self::Overloaded => true,
            // 配置错误：换模型（同时应告警让用户修配置）
            Self::AuthFailed | Self::ModelNotFound | Self::InsufficientBalance => true,
            // 瞬态错误：不直接 failover，由降级链按重试次数决定
            Self::RateLimited
            | Self::Network
            | Self::Timeout
            | Self::StreamInterrupted
            | Self::EmptyStream => false,
            // 未知/BadRequest：保守 failover（换模型试试），但不写能力卡
            Self::Unknown | Self::BadRequest => true,
        }
    }

    /// 该错误是否应该让用户立即知晓（而非静默降级）。
    ///
    /// 配置类错误（AuthFailed/ModelNotFound/InsufficientBalance）应该提示用户，
    /// 因为降级只是权宜之计，根因是配置问题。
    #[must_use]
    pub fn should_alert_user(self) -> bool {
        matches!(
            self,
            Self::AuthFailed | Self::ModelNotFound | Self::InsufficientBalance
        )
    }
}

impl std::fmt::Display for ProviderErrorKind {
    /// 蛇形小写名（与 serde `rename_all = "snake_case"` 一致），
    /// 让 `#[error("... ({kind}) ...")]` 能格式化，且日志/JSON 字段统一。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 用 serde 序列化拿到 snake_case 名，避免手写 match 漂移。
        // ProviderErrorKind 是 Copy + 小枚举，开销可忽略。
        match self {
            Self::RateLimited => f.write_str("rate_limited"),
            Self::InsufficientBalance => f.write_str("insufficient_balance"),
            Self::ServerError => f.write_str("server_error"),
            Self::Network => f.write_str("network"),
            Self::Timeout => f.write_str("timeout"),
            Self::Overloaded => f.write_str("overloaded"),
            Self::AuthFailed => f.write_str("auth_failed"),
            Self::BadRequest => f.write_str("bad_request"),
            Self::ModelNotFound => f.write_str("model_not_found"),
            Self::ContextTooLong => f.write_str("context_too_long"),
            Self::ModalityNotSupported => f.write_str("modality_not_supported"),
            Self::ToolUseNotSupported => f.write_str("tool_use_not_supported"),
            Self::ContentFiltered => f.write_str("content_filtered"),
            Self::StreamInterrupted => f.write_str("stream_interrupted"),
            Self::EmptyStream => f.write_str("empty_stream"),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_display_provider_not_found() {
        let e = CoreError::ProviderNotFound("openai".into());
        assert_eq!(e.to_string(), "provider not found: openai");
    }

    #[test]
    fn test_error_display_tool_not_found() {
        let e = CoreError::ToolNotFound("bash".into());
        assert_eq!(e.to_string(), "tool not found: bash");
    }

    #[test]
    fn test_error_display_max_steps() {
        let e = CoreError::MaxStepsExceeded;
        assert_eq!(e.to_string(), "max steps exceeded");
    }

    #[test]
    fn test_error_display_cancelled() {
        let e = CoreError::Cancelled;
        assert_eq!(e.to_string(), "cancelled");
    }

    #[test]
    fn test_error_debug() {
        let e = CoreError::ToolError("oops".into());
        let debug = format!("{e:?}");
        assert!(debug.contains("ToolError"));
        assert!(debug.contains("oops"));
    }

    // ── ProviderErrorKind 分类测试 ──

    #[test]
    fn rate_limited_is_retryable_but_not_capability_nor_failover() {
        let k = ProviderErrorKind::RateLimited;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue()); // 防误杀核心
        assert!(!k.should_failover()); // 先重试，不直接换模型
    }

    #[test]
    fn insufficient_balance_never_pollutes_capability_card() {
        let k = ProviderErrorKind::InsufficientBalance;
        assert!(!k.is_retryable());
        assert!(!k.is_capability_issue()); // 防误杀核心：余额≠能力
        assert!(k.should_failover()); // 换有余额的模型
        assert!(k.should_alert_user()); // 提示用户充值
    }

    #[test]
    fn network_transient_not_capability() {
        let k = ProviderErrorKind::Network;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue()); // 防误杀核心：网络≠能力
        assert!(!k.should_failover());
    }

    #[test]
    fn timeout_transient_not_capability() {
        let k = ProviderErrorKind::Timeout;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue());
        assert!(!k.should_failover());
    }

    #[test]
    fn server_error_retryable_then_failover() {
        let k = ProviderErrorKind::ServerError;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue()); // 服务方故障≠模型能力
        assert!(k.should_failover()); // 重试耗尽后换模型
    }

    #[test]
    fn overloaded_retryable_then_failover() {
        let k = ProviderErrorKind::Overloaded;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue());
        assert!(k.should_failover());
    }

    #[test]
    fn context_too_long_is_capability_issue() {
        let k = ProviderErrorKind::ContextTooLong;
        assert!(!k.is_retryable());
        assert!(k.is_capability_issue()); // 真能力问题
        assert!(k.should_failover());
    }

    #[test]
    fn modality_not_supported_is_capability_issue() {
        let k = ProviderErrorKind::ModalityNotSupported;
        assert!(!k.is_retryable());
        assert!(k.is_capability_issue()); // 真能力问题
        assert!(k.should_failover());
    }

    #[test]
    fn tool_use_not_supported_is_capability_issue() {
        let k = ProviderErrorKind::ToolUseNotSupported;
        assert!(!k.is_retryable());
        assert!(k.is_capability_issue());
        assert!(k.should_failover());
    }

    #[test]
    fn content_filtered_is_capability_issue() {
        let k = ProviderErrorKind::ContentFiltered;
        assert!(!k.is_retryable());
        assert!(k.is_capability_issue());
        assert!(k.should_failover());
    }

    #[test]
    fn auth_failed_not_capability_but_failover() {
        let k = ProviderErrorKind::AuthFailed;
        assert!(!k.is_retryable());
        assert!(!k.is_capability_issue()); // 配置问题，非能力问题
        assert!(k.should_failover());
        assert!(k.should_alert_user());
    }

    #[test]
    fn model_not_found_not_capability_but_failover() {
        let k = ProviderErrorKind::ModelNotFound;
        assert!(!k.is_retryable());
        assert!(!k.is_capability_issue());
        assert!(k.should_failover());
        assert!(k.should_alert_user());
    }

    #[test]
    fn stream_interrupted_retryable_not_capability() {
        let k = ProviderErrorKind::StreamInterrupted;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue());
        assert!(!k.should_failover());
    }

    #[test]
    fn empty_stream_retryable_not_capability() {
        let k = ProviderErrorKind::EmptyStream;
        assert!(k.is_retryable());
        assert!(!k.is_capability_issue());
        assert!(!k.should_failover());
    }

    #[test]
    fn unknown_failover_but_not_capability() {
        let k = ProviderErrorKind::Unknown;
        assert!(!k.is_retryable());
        assert!(!k.is_capability_issue()); // 未知≠能力问题，保守不记
        assert!(k.should_failover()); // 保守换模型
    }

    #[test]
    fn bad_request_failover_but_not_capability() {
        let k = ProviderErrorKind::BadRequest;
        assert!(!k.is_retryable());
        assert!(!k.is_capability_issue()); // 模糊 400 不记能力卡
        assert!(k.should_failover());
    }

    // ── CoreError 便捷方法测试 ──

    #[test]
    fn provider_kind_from_typed() {
        let e = CoreError::ProviderErrorTyped {
            kind: ProviderErrorKind::RateLimited,
            status: Some(429),
            message: "rate limited".into(),
            provider: "deepseek".into(),
            retry_after_secs: None,
        };
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::RateLimited));
        assert!(e.is_retryable_provider_error());
        assert!(!e.is_capability_issue());
        assert_eq!(e.provider_message(), Some("rate limited"));
    }

    #[test]
    fn provider_kind_from_legacy_is_unknown() {
        let e = CoreError::ProviderError("some old error".into());
        assert_eq!(e.provider_kind(), Some(ProviderErrorKind::Unknown));
        assert!(!e.is_retryable_provider_error()); // Unknown not retryable
        assert!(!e.is_capability_issue());
        assert!(e.should_failover()); // Unknown → 保守降级
    }

    #[test]
    fn provider_kind_from_non_provider_error_is_none() {
        let e = CoreError::Cancelled;
        assert_eq!(e.provider_kind(), None);
        assert!(!e.is_retryable_provider_error());
        assert!(!e.is_capability_issue());
    }

    #[test]
    fn typed_error_display_includes_kind_and_message() {
        let e = CoreError::ProviderErrorTyped {
            kind: ProviderErrorKind::ModalityNotSupported,
            status: Some(400),
            message: "image not supported".into(),
            provider: "deepseek-chat".into(),
            retry_after_secs: None,
        };
        let s = e.to_string();
        assert!(s.contains("modality_not_supported"));
        assert!(s.contains("image not supported"));
        assert!(s.contains("deepseek-chat"));
    }

    #[test]
    fn typed_error_serde_roundtrip() {
        let k = ProviderErrorKind::InsufficientBalance;
        let json = serde_json::to_string(&k).unwrap();
        assert_eq!(json, "\"insufficient_balance\"");
        let back: ProviderErrorKind = serde_json::from_str(&json).unwrap();
        assert_eq!(back, k);
    }
}
