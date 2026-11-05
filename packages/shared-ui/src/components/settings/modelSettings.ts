/**
 * 模型设置分区的纯数据层：预设、字段选项与不可变更新/对比工具。
 * 从 desktop/src/components/settings/modelSettings.ts 下沉（desktop/webui 共用），
 * 类型 `ProviderConfig` / `ModelConfig` 的唯一权威定义也在此（两端 re-export）。
 */

export interface ProviderConfig {
  name: string;
  kind: string;
  baseUrl: string;
  apiKey: string;
  /** 环境变量名（如 DEEPSEEK_API_KEY），由后端返回，用于 UI 提示"已从环境变量识别" */
  apiKeyEnv?: string;
  /** 后端实际能否解析到 key（明文 or 环境变量非空），让前端区分"未配置/已就绪" */
  apiKeyResolved?: boolean;
  model: string;
  models: string[];
  /** 上下文窗口大小（token 数），0/undefined = 未知。影响自动压缩历史阈值 */
  contextWindow?: number;
  /** 思考程度："" / "low" / "high" / "max"，仅对推理模型生效 */
  thinking?: string;
}

export interface ModelConfig {
  defaultModel: string;
  activeModel: string;
  providers: ProviderConfig[];
}

export const PROVIDER_PRESETS: Record<string, { kind: string; baseUrl: string; models: string[]; apiKeyEnv: string; contextWindow: number }> = {
  deepseek: { kind: "openai", baseUrl: "https://api.deepseek.com", models: ["deepseek-chat", "deepseek-coder", "deepseek-reasoner"], apiKeyEnv: "DEEPSEEK_API_KEY", contextWindow: 65536 },
  openai: { kind: "openai", baseUrl: "https://api.openai.com/v1", models: ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "o3"], apiKeyEnv: "OPENAI_API_KEY", contextWindow: 128000 },
  claude: { kind: "claude", baseUrl: "https://api.anthropic.com/v1", models: ["claude-sonnet-4-20250514", "claude-3-5-sonnet-20241022"], apiKeyEnv: "ANTHROPIC_API_KEY", contextWindow: 200000 },
  glm: { kind: "openai", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: ["glm-4-plus", "glm-4-flash", "glm-4v-plus"], apiKeyEnv: "GLM_API_KEY", contextWindow: 128000 },
  qwen: { kind: "openai", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: ["qwen-max", "qwen-plus", "qwen-turbo"], apiKeyEnv: "DASHSCOPE_API_KEY", contextWindow: 32768 },
  kimi: { kind: "openai", baseUrl: "https://api.moonshot.cn/v1", models: ["moonshot-v1-8k", "moonshot-v1-32k", "moonshot-v1-128k", "kimi-k2"], apiKeyEnv: "MOONSHOT_API_KEY", contextWindow: 131072 },
};

export const CONTEXT_WINDOW_OPTIONS = [0, 8192, 32768, 131072, 262144, 1048576, 2097152].map((value) => ({
  value,
  labelKey: value === 0 ? "settings.contextWindowUnknown" : `settings.contextWindow${value >= 1048576 ? `${value / 1048576}M` : `${value / 1024}K`}`,
}));

export const THINKING_OPTIONS = ["", "low", "high", "max"].map((value) => ({
  value,
  labelKey: `settings.thinking${value ? `${value[0]?.toUpperCase()}${value.slice(1)}` : "Default"}`,
}));

export function createProvider(presetName?: string, now = Date.now()): ProviderConfig {
  const preset = presetName ? PROVIDER_PRESETS[presetName] : undefined;
  return {
    name: presetName || `provider-${now}`,
    kind: preset?.kind || "openai",
    baseUrl: preset?.baseUrl || "",
    apiKey: "",
    apiKeyEnv: preset?.apiKeyEnv || "",
    model: preset?.models[0] || "",
    models: preset?.models || [],
    contextWindow: preset?.contextWindow ?? 0,
    thinking: "",
  };
}

export function hasDuplicateProviderNames(providers: readonly ProviderConfig[]): boolean {
  return new Set(providers.map((provider) => provider.name)).size !== providers.length;
}

export function updateProvider(config: ModelConfig, index: number, field: keyof ProviderConfig, value: string | string[] | number): ModelConfig {
  const current = config.providers[index];
  if (!current) return config;
  const providers = [...config.providers];
  providers[index] = { ...current, [field]: value };
  return { ...config, providers };
}

export function removeProvider(config: ModelConfig, index: number): ModelConfig {
  const deleted = config.providers[index];
  if (!deleted) return config;
  const providers = config.providers.filter((_, providerIndex) => providerIndex !== index);
  return {
    ...config,
    providers,
    defaultModel: config.defaultModel === deleted.name ? providers[0]?.name || "" : config.defaultModel,
  };
}

/**
 * 规范化后端返回的模型配置，补全前端需要的默认值。
 *
 * 后端写入 TOML 时会跳过空字段，重新加载后某些字段可能缺失；
 * 前端在创建/更新 provider 时这些字段都有确定值（如 "" / 0）。直接用 JSON 对比
 * 会产生 false positive 的 dirty 状态。规范化后前后结构保持一致。
 */
export function normalizeProviderConfig(provider: ProviderConfig): ProviderConfig {
  return {
    name: provider.name ?? "",
    kind: provider.kind ?? "openai",
    baseUrl: provider.baseUrl ?? "",
    apiKey: provider.apiKey ?? "",
    apiKeyEnv: provider.apiKeyEnv ?? "",
    apiKeyResolved: provider.apiKeyResolved ?? false,
    model: provider.model ?? "",
    models: provider.models ?? [],
    contextWindow: provider.contextWindow ?? 0,
    thinking: provider.thinking ?? "",
  };
}

export function normalizeModelConfig(config: ModelConfig): ModelConfig {
  return {
    defaultModel: config.defaultModel ?? "",
    activeModel: config.activeModel ?? config.defaultModel ?? "",
    providers: config.providers.map(normalizeProviderConfig),
  };
}

function formatDiffValue(value: unknown): string {
  if (value === undefined) return "undefined";
  if (value === null) return "null";
  if (typeof value === "string") return value ? `'${value}'` : "(empty)";
  if (Array.isArray(value)) return `[${value.length}]`;
  return String(value);
}

/**
 * 生成模型配置的文本差异摘要，用于提示用户“到底什么还没保存”。
 */
export function diffModelConfig(loaded: ModelConfig, current: ModelConfig): string {
  const changes: string[] = [];
  if (loaded.defaultModel !== current.defaultModel) {
    changes.push(`defaultModel: ${formatDiffValue(loaded.defaultModel)} → ${formatDiffValue(current.defaultModel)}`);
  }
  if (loaded.activeModel !== current.activeModel) {
    changes.push(`activeModel: ${formatDiffValue(loaded.activeModel)} → ${formatDiffValue(current.activeModel)}`);
  }
  const maxProviders = Math.max(loaded.providers.length, current.providers.length);
  for (let index = 0; index < maxProviders; index++) {
    const loadedProvider = loaded.providers[index];
    const currentProvider = current.providers[index];
    if (!loadedProvider || !currentProvider) {
      changes.push(`providers[${index}]: ${loadedProvider ? "removed" : "added"}`);
      continue;
    }
    const providerChanges: string[] = [];
    const keys = new Set([...Object.keys(loadedProvider), ...Object.keys(currentProvider)] as Array<keyof ProviderConfig>);
    for (const key of keys) {
      if (loadedProvider[key] !== currentProvider[key]) {
        providerChanges.push(`${String(key)}: ${formatDiffValue(loadedProvider[key])} → ${formatDiffValue(currentProvider[key])}`);
      }
    }
    if (providerChanges.length > 0) {
      changes.push(`providers[${index}]: ${providerChanges.join("; ")}`);
    }
  }
  return changes.join(" | ") || "configuration changed";
}
