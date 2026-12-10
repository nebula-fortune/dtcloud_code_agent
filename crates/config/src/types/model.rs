use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Managed output configuration — 对标 OpenCode V2 output bounding.
/// When a tool result exceeds `retention_threshold_bytes`, it is written to
/// `~/.dtcloud-code/outputs/<session>/<call_id>.txt` and only a summary
/// (head + stats + file path) is sent to the LLM. The model can then use
/// `read_file` to retrieve the full output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputConfig {
    /// Threshold in bytes. When a tool's output exceeds this, the full content
    /// is saved to disk and only a summary is sent inline. 0 = disable (default).
    #[serde(default)]
    pub retention_threshold_bytes: usize,

    /// Directory under which managed output files are stored. Relative paths
    /// are resolved against `~/.dtcloud-code/`. Default = "outputs".
    #[serde(default = "default_output_dir")]
    pub output_dir: String,
}

fn default_output_dir() -> String {
    "outputs".to_string()
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            retention_threshold_bytes: 0,
            output_dir: default_output_dir(),
        }
    }
}

/// Model routing configuration. When enabled, automatically selects the
/// appropriate model based on task type detection from the user's prompt.
/// 对标 oh-my-openagent model routing.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RoutingConfig {
    /// Whether automatic model routing is enabled.
    #[serde(default)]
    pub enabled: bool,

    /// Per-task-type routing rules.
    #[serde(default)]
    pub rules: RoutingRules,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RoutingRules {
    /// Model for planning/architecture tasks (设计、架构、规划).
    #[serde(default)]
    pub plan: Option<String>,
    /// Model for coding tasks (编写、修改、重构代码).
    #[serde(default)]
    pub code: Option<String>,
    /// Model for review/audit tasks (审查、检查、安全审计).
    #[serde(default)]
    pub review: Option<String>,
    /// Model for explanation/analysis tasks (解释、分析、问答).
    #[serde(default)]
    pub explain: Option<String>,
    /// Default model when no rule matches.
    #[serde(default)]
    pub default: Option<String>,
}

/// 模型能力卡配置段 `[capabilities]`——控制能力漏斗路由的开关 + 运行时校准。
///
/// 这是阶段 4（能力漏斗路由）和阶段 8（运行时数据采集）的配置入口。
/// 默认全关闭，保持旧行为（单 provider + 旧 model_routing）。
///
/// ```toml
/// [capabilities]
/// # 启用能力漏斗路由（按 vision/tool_use/难度 联合选模型）
/// router_enabled = true
/// # 启用运行时能力卡校准（攒够样本后自动修正 reliability/能力位）
/// calibration_enabled = true
/// # 校准触发所需的最少样本数（冷启动保护，默认 20）
/// calibration_min_samples = 20
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapabilitiesConfig {
    /// 是否启用能力漏斗路由（vision/tool_use/long_context 硬门控 + 擅长打分 + 难度匹配）。
    /// 关闭时退回旧的 `model_routing`（按 plan/code/review/explain 关键词分类）。
    #[serde(default)]
    pub router_enabled: bool,
    /// 是否启用运行时能力卡校准。关闭时 capability_log 仍采集，但不自动应用 patches。
    #[serde(default)]
    pub calibration_enabled: bool,
    /// 校准触发的最少样本数（每个模型）。低于此值不校准（冷启动保护）。
    #[serde(default = "default_calibration_min_samples")]
    pub calibration_min_samples: usize,
}

impl Default for CapabilitiesConfig {
    fn default() -> Self {
        Self {
            router_enabled: false, // 默认关闭，保持旧行为
            calibration_enabled: false,
            calibration_min_samples: 20,
        }
    }
}

fn default_calibration_min_samples() -> usize {
    20
}

/// 失败降级链配置段 `[fallback]`——控制 `FallbackProvider` 的熔断行为。
///
/// ```toml
/// [fallback]
/// # 降级链是否启用（仅当配置了 ≥2 个 provider 时生效）
/// enabled = true
/// # 熔断阈值：连续失败 N 次后熔断该 provider
/// circuit_threshold = 3
/// # 熔断冷却时长（秒）
/// circuit_cooldown_secs = 60
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackConfig {
    /// 是否启用降级链。默认 true（只要有多 provider 就自动启用）。
    /// 设为 false 可强制禁用降级（即便配了多 provider 也只用首选）。
    #[serde(default = "default_fallback_enabled")]
    pub enabled: bool,
    /// 熔断阈值：连续失败 N 次后熔断该 provider（短期内跳过它）。
    #[serde(default = "default_circuit_threshold")]
    pub circuit_threshold: u32,
    /// 熔断冷却时长（秒）。冷却期内该 provider 被跳过（除链末尾兜底位）。
    #[serde(default = "default_circuit_cooldown_secs")]
    pub circuit_cooldown_secs: u64,
}

impl Default for FallbackConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            circuit_threshold: 3,
            circuit_cooldown_secs: 60,
        }
    }
}

fn default_fallback_enabled() -> bool {
    true
}
fn default_circuit_threshold() -> u32 {
    3
}
fn default_circuit_cooldown_secs() -> u64 {
    60
}

/// 飞书（Feishu/Lark）Bot 配置。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeishuConfig {
    /// 飞书应用 App ID（飞书开放平台管理后台获取）。
    #[serde(default)]
    pub app_id: String,
    /// 飞书应用 App Secret（飞书开放平台管理后台获取）。
    #[serde(default)]
    pub app_secret: String,
    /// 事件订阅的 Verification Token（飞书开放平台「事件订阅」页获取）。
    /// 配置后 webhook 会校验每个事件的 token，拒绝伪造请求；
    /// 留空则不做校验（启动时会打印警告）。
    #[serde(default)]
    pub verification_token: String,
}

/// A provider entry in config.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProviderEntry {
    pub name: String,
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub model: String,
    /// Direct API key (takes precedence over api_key_env).
    #[serde(default)]
    pub api_key: String,
    /// Environment variable name holding the API key.
    #[serde(default)]
    pub api_key_env: String,
    /// Additional models offered by the same endpoint.
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub extra: HashMap<String, serde_json::Value>,
    /// User-facing short alias for the model (e.g. `claude-3-5-sonnet`). When
    /// set, the provider exposes it via `Provider::short_alias()` and the
    /// `Chunk::Usage` handler writes it into `UsageEntry.model_alias`. The
    /// wire-level `model` is still used for the API call. Defaults to
    /// `model` when unset. Fixes the Bug C2 mismatch between
    /// `[quota.X]` short names and the full wire model id.
    #[serde(default)]
    pub model_alias: Option<String>,
    /// 模型上下文窗口大小（token 数），用于自动压缩历史。0 或 None 表示不限制/未知。
    /// 例：deepseek=65536, claude=200000, gpt-4o=128000。
    #[serde(default)]
    pub context_window: Option<u32>,
    /// 思考程度提示，运行时映射到核心层 ReasoningEffort。
    /// 值："low" / "high" / "max"（max 复用 high）；空或 None = 用 provider 默认。
    /// 仅对推理模型生效（DeepSeek-R1 / o-series / Claude thinking）。
    #[serde(default)]
    pub thinking: Option<String>,
    /// OpenAI 兼容端点 compat flag（数据化方言表），透传给 provider。
    /// 例：compat = { drop_reasoning_effort = true }
    #[serde(default)]
    pub compat: Option<ModelCompat>,
}

/// 解析激活 provider 的上下文窗口（token 数）。
///
/// 选取规则与 `provider_fallback::build_provider_with_fallback` 一致：
/// `default_model` 命中项，否则列表首个。返回 `None` 表示无 provider 或
/// 窗口未知——调用方应保持原有值（显式配置优先，未知不臆断）。
#[must_use]
pub fn resolve_active_context_window(config: &super::Config) -> Option<u32> {
    let entry = config
        .providers
        .iter()
        .find(|p| p.name == config.default_model)
        .or_else(|| config.providers.first())?;
    let window = entry.context_window?;
    // 0 语义是「不限/未知」（见 ProviderEntry.context_window 文档），
    // 回填 0 会让下游误判为显式关闭。
    (window > 0).then_some(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider(name: &str, window: Option<u32>) -> ProviderEntry {
        ProviderEntry {
            name: name.to_string(),
            context_window: window,
            ..Default::default()
        }
    }

    #[test]
    fn default_model_hit_wins_over_first() {
        let config = super::super::Config {
            default_model: "b".to_string(),
            providers: vec![provider("a", Some(1000)), provider("b", Some(2000))],
            ..Default::default()
        };
        assert_eq!(resolve_active_context_window(&config), Some(2000));
    }

    #[test]
    fn falls_back_to_first_provider() {
        let config = super::super::Config {
            default_model: "missing".to_string(),
            providers: vec![provider("a", Some(1000))],
            ..Default::default()
        };
        assert_eq!(resolve_active_context_window(&config), Some(1000));
    }

    #[test]
    fn no_providers_returns_none() {
        let config = super::super::Config::default();
        assert_eq!(resolve_active_context_window(&config), None);
    }

    #[test]
    fn zero_window_is_unknown_not_disabled() {
        let config = super::super::Config {
            default_model: String::new(),
            providers: vec![provider("a", Some(0))],
            ..Default::default()
        };
        assert_eq!(resolve_active_context_window(&config), None);
    }
}

/** compat flag 集（omp 风格数据化）：OpenAI 兼容端点的方言差异编码为
 * 数据而非代码分支。全部字段 default——未配置时是「标准 OpenAI」行为。
 * core 的 ProviderConfig 经 re-export 消费；provider-openai 请求期读取。
 */
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelCompat {
    /// 端点对 `reasoning_effort` 一律 4xx（Codex 系）：true 时请求体剥掉该字段。
    pub drop_reasoning_effort: bool,
    /// 工具调用 id 必须恰好 9 位字母数字（Mistral 系）：构造请求前补齐/截断。
    pub tool_call_id_pad9: bool,
    /// 流式整轮为空（finish=stop 且 0 内容）：consumer 重试一次。
    pub empty_completion_retry: bool,
    /// `delta.content` 混入 chat-template token（DeepSeek 泄漏）：流层剥离。
    pub strip_template_tokens: bool,
    /// 思考模型把 <think>…</think> 泄漏进正文通道（GLM/DeepSeek-R1/Qwen
    /// 常见）：流层扫描改道 ReasoningDelta，正文不再混推理文本。
    pub inband_thinking_heal: bool,
}

impl ModelCompat {
    /// 从 ProviderEntry.extra 的 `compat` 子对象解析（配置层入口）。
    #[must_use]
    pub fn from_extra(extra: &std::collections::HashMap<String, serde_json::Value>) -> Self {
        extra
            .get("compat")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod compat_tests {
    use super::*;

    #[test]
    fn compat_parses_from_toml_inline_table() {
        let entry: ProviderEntry = toml::from_str(
            r#"
            name = "x"
            kind = "openai"
            base_url = "https://api.test"
            compat = { drop_reasoning_effort = true }
        "#,
        )
        .unwrap();
        let c = entry.compat.unwrap();
        assert!(c.drop_reasoning_effort);
        assert!(!c.strip_template_tokens);
    }

    #[test]
    fn compat_unknown_field_rejected() {
        let r: std::result::Result<ProviderEntry, _> = toml::from_str(
            r#"
            name = "x"
            kind = "openai"
            base_url = "https://api.test"
            compat = { nonsense = true }
        "#,
        );
        assert!(r.is_err(), "未知 flag 必须报错而非静默忽略");
    }
}
