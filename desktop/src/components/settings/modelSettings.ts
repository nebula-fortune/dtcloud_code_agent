import type { ModelConfig, ProviderConfig } from "../../types";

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
