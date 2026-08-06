import { useState, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import i18n, { changeLanguage } from "../../i18n";
import { Icon } from "../common/Icons";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel, checkForUpdate, downloadAndInstallUpdate } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useConfirm } from "../common/useConfirm";
import { ConfirmDialog } from "../common/ConfirmDialog";
import type { ProviderConfig, ModelConfig } from "../../types";

interface Settings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  language: string;
}

type SettingsTab = "appearance" | "model" | "about";

const DEFAULT_SETTINGS: Settings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

const PROVIDER_PRESETS: Record<string, { kind: string; baseUrl: string; models: string[]; apiKeyEnv: string; contextWindow: number }> = {
  deepseek: { kind: "openai", baseUrl: "https://api.deepseek.com", models: ["deepseek-chat", "deepseek-coder", "deepseek-reasoner"], apiKeyEnv: "DEEPSEEK_API_KEY", contextWindow: 65536 },
  openai: { kind: "openai", baseUrl: "https://api.openai.com/v1", models: ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "o3"], apiKeyEnv: "OPENAI_API_KEY", contextWindow: 128000 },
  claude: { kind: "claude", baseUrl: "https://api.anthropic.com/v1", models: ["claude-sonnet-4-20250514", "claude-3-5-sonnet-20241022"], apiKeyEnv: "ANTHROPIC_API_KEY", contextWindow: 200000 },
  glm: { kind: "openai", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: ["glm-4-plus", "glm-4-flash", "glm-4v-plus"], apiKeyEnv: "GLM_API_KEY", contextWindow: 128000 },
  qwen: { kind: "openai", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: ["qwen-max", "qwen-plus", "qwen-turbo"], apiKeyEnv: "DASHSCOPE_API_KEY", contextWindow: 32768 },
  kimi: { kind: "openai", baseUrl: "https://api.moonshot.cn/v1", models: ["moonshot-v1-8k", "moonshot-v1-32k", "moonshot-v1-128k", "kimi-k2"], apiKeyEnv: "MOONSHOT_API_KEY", contextWindow: 131072 },
};

/** 上下文窗口预设档位（token 数）。UI 下拉用，存配置时写实际数值。 */
const CONTEXT_WINDOW_OPTIONS: Array<{ value: number; labelKey: string }> = [
  { value: 0, labelKey: "settings.contextWindowUnknown" },
  { value: 8192, labelKey: "settings.contextWindow8K" },
  { value: 32768, labelKey: "settings.contextWindow32K" },
  { value: 131072, labelKey: "settings.contextWindow128K" },
  { value: 262144, labelKey: "settings.contextWindow256K" },
  { value: 1048576, labelKey: "settings.contextWindow1M" },
  { value: 2097152, labelKey: "settings.contextWindow2M" },
];

/** 思考程度档位。值传给后端，由核心层 ReasoningEffort::parse 解析。 */
const THINKING_OPTIONS: Array<{ value: string; labelKey: string }> = [
  { value: "", labelKey: "settings.thinkingDefault" },
  { value: "low", labelKey: "settings.thinkingLow" },
  { value: "high", labelKey: "settings.thinkingHigh" },
  { value: "max", labelKey: "settings.thinkingMax" },
];

export function SettingsPanel() {
  const { t } = useTranslation();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const [settings, setSettings] = useState<Settings>({ ...DEFAULT_SETTINGS, language: i18n.language });
  const [modelConfig, setModelConfig] = useState<ModelConfig>({ defaultModel: "", activeModel: "", providers: [] });
  // 加载完成后的原始配置快照，用于检测 dirty
  const loadedRef = useRef<string>("");
  const [selectedProviderIdx, setSelectedProviderIdx] = useState(0);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState("");
  const [testStatus, setTestStatus] = useState<"success" | "error">("success");
  const [saving, setSaving] = useState(false);
  const [customModel, setCustomModel] = useState("");

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try { setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) }); } catch { /* 隐私模式忽略 */ }
    }
    loadModelConfig();
  }, []);

  const loadModelConfig = async () => {
    try {
      const config = await tauriGetModelConfig();
      setModelConfig(config);
      loadedRef.current = JSON.stringify(config);
      if (config.providers.length > 0) {
        const idx = config.providers.findIndex((p) => p.name === config.defaultModel);
        setSelectedProviderIdx(idx >= 0 ? idx : 0);
      }
    } catch (e) {
      console.warn("[SettingsPanel] load config failed", e);
    }
  };

  // dirty 检测：当前 config 与加载时的快照不同
  const isDirty = useMemo(() => {
    if (!loadedRef.current) return false;
    return JSON.stringify(modelConfig) !== loadedRef.current;
  }, [modelConfig]);

  const updateSettings = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    try { localStorage.setItem("dtcloud-settings", JSON.stringify(next)); } catch { /* 隐私模式忽略 */ }
  };

  const currentProvider = modelConfig.providers[selectedProviderIdx];

  const handleAddProvider = (presetName?: string) => {
    const preset = presetName ? PROVIDER_PRESETS[presetName] : null;
    // 去重：同名 provider 已存在则不重复添加，直接选中它
    if (presetName) {
      const existingIdx = modelConfig.providers.findIndex((p) => p.name === presetName);
      if (existingIdx >= 0) {
        setSelectedProviderIdx(existingIdx);
        return;
      }
    }
    const newProvider: ProviderConfig = {
      name: presetName || `provider-${Date.now()}`,
      kind: preset?.kind || "openai",
      baseUrl: preset?.baseUrl || "",
      apiKey: "",
      apiKeyEnv: preset?.apiKeyEnv || "",
      model: preset?.models[0] || "",
      models: preset?.models || [],
      contextWindow: preset?.contextWindow ?? 0,
      thinking: "",
    };
    const next = {
      ...modelConfig,
      providers: [...modelConfig.providers, newProvider],
    };
    setModelConfig(next);
    setSelectedProviderIdx(next.providers.length - 1);
  };

  const pendingDeleteRef = useRef<number | null>(null);
  const handleDeleteProvider = async (idx: number) => {
    const provider = modelConfig.providers[idx];
    if (!provider) return;
    pendingDeleteRef.current = idx;
    const ok = await confirm({
      message: t("settings.deleteProvider", { name: provider.name }),
      danger: true,
    });
    if (!ok || pendingDeleteRef.current === null) {
      pendingDeleteRef.current = null;
      return;
    }
    const deleteIdx = pendingDeleteRef.current;
    pendingDeleteRef.current = null;
    const deleted = modelConfig.providers[deleteIdx];
    const next = {
      ...modelConfig,
      providers: modelConfig.providers.filter((_, i) => i !== deleteIdx),
    };
    if (deleted && modelConfig.defaultModel === deleted.name) {
      next.defaultModel = next.providers[0]?.name || "";
    }
    setModelConfig(next);
    setSelectedProviderIdx(Math.min(selectedProviderIdx, Math.max(0, next.providers.length - 1)));
  };

  // name 重复校验
  const nameExists = useMemo(() => {
    const names = modelConfig.providers.map((p) => p.name);
    return names.some((n, i) => names.indexOf(n) !== i);
  }, [modelConfig.providers]);

  const handleProviderChange = (field: keyof ProviderConfig, value: string | string[] | number) => {
    if (!currentProvider) return;
    const updated = { ...currentProvider, [field]: value };
    const providers = [...modelConfig.providers];
    providers[selectedProviderIdx] = updated;
    setModelConfig({ ...modelConfig, providers });
  };

  const handleModelSelect = (modelName: string) => {
    handleProviderChange("model", modelName);
  };

  const handleAddCustomModel = (modelName: string) => {
    if (!currentProvider || !modelName.trim()) return;
    if (currentProvider.models.includes(modelName.trim())) return;
    handleProviderChange("models", [...currentProvider.models, modelName.trim()]);
  };

  const saveConfig = async () => {
    if (nameExists) return; // 名称重复时不允许保存
    setSaving(true);
    setTestResult("");
    setTestStatus("success");
    try {
      const MASKED = "****";
      const providers = modelConfig.providers.map((p) => ({
        ...p,
        apiKey: p.apiKey === MASKED ? "" : p.apiKey,
      }));
      await tauriSetModelConfig({
        defaultModel: modelConfig.defaultModel || (providers[0]?.name ?? ""),
        activeModel: currentProvider ? `${currentProvider.name}/${currentProvider.model}` : "",
        providers,
      });
      setTestResult(t("settings.configSaved"));
      setTestStatus("success");
      // 保存后刷新快照（清 dirty）
      loadedRef.current = JSON.stringify(modelConfig);
    } catch (e) {
      setTestResult(t("settings.saveFailed", { error: formatError(e) }));
      setTestStatus("error");
    } finally {
      setSaving(false);
    }
  };

  const handleSwitchModel = async () => {
    if (!currentProvider) return;
    setTesting(true);
    setTestResult("");
    setTestStatus("success");
    try {
      const result = await tauriSwitchModel(`${currentProvider.name}/${currentProvider.model}`);
      setTestResult(t("settings.switched", { result }));
      setTestStatus("success");
    } catch (e) {
      setTestResult(t("settings.switchFailed", { error: formatError(e) }));
      setTestStatus("error");
    } finally {
      setTesting(false);
    }
  };

  const handleSetDefault = () => {
    if (!currentProvider) return;
    setModelConfig({ ...modelConfig, defaultModel: currentProvider.name });
  };

  const tabs: Array<{ id: SettingsTab; labelKey: string; icon: Parameters<typeof Icon>[0]["name"] }> = [
    { id: "appearance", labelKey: "settings.tabs.appearance", icon: "sun" },
    { id: "model", labelKey: "settings.tabs.model", icon: "agent" },
    { id: "about", labelKey: "settings.tabs.about", icon: "dtcloud" },
  ];

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.title")}</span>
        {isDirty && (
          <span className="ml-auto text-xs px-2 py-0.5 rounded-full" style={{ background: "var(--color-warning-light, rgba(245,158,11,0.15))", color: "var(--color-warning)" }}>
            {t("settings.unsavedChanges")}
          </span>
        )}
      </div>

      {/* Tab 栏 */}
      <div className="flex border-b border-border shrink-0 bg-surface-2">
        {tabs.map((tab) => {
          const isActive = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              onClick={() => setActiveTab(tab.id)}
              aria-pressed={isActive}
              className={`flex-1 flex items-center justify-center gap-1.5 px-2 py-2 text-xs transition-colors relative ${
                isActive ? "text-primary" : "text-muted hover:text-content"
              }`}
            >
              <Icon name={tab.icon} size={13} />
              <span>{t(tab.labelKey)}</span>
              {isActive && (
                <span
                  className="absolute left-2 right-2 bottom-0 h-0.5 rounded-full"
                  style={{ background: "var(--color-primary)" }}
                />
              )}
            </button>
          );
        })}
      </div>

      <div className="flex-1 overflow-y-auto p-4">
        {/* ── 外观 Tab ── */}
        {activeTab === "appearance" && (
          <div className="space-y-6">
            <section>
              <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{t("settings.editor")}</h3>
              <div className="space-y-2">
                <label className="flex items-center gap-3 text-sm">
                  <span className="w-24 text-content-2">{t("settings.fontSize")}</span>
                  <input type="number" value={settings.fontSize}
                    onChange={(e) => updateSettings("fontSize", parseInt(e.target.value) || 14)}
                    className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm focus:border-primary outline-none" />
                </label>
                <label className="flex items-center gap-3 text-sm">
                  <span className="w-24 text-content-2">{t("settings.tabSize")}</span>
                  <input type="number" value={settings.tabSize}
                    onChange={(e) => updateSettings("tabSize", parseInt(e.target.value) || 4)}
                    className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm focus:border-primary outline-none" />
                </label>
                <label className="flex items-center gap-3 text-sm">
                  <span className="w-24 text-content-2">{t("settings.wordWrap")}</span>
                  <input type="checkbox" checked={settings.wordWrap}
                    onChange={(e) => updateSettings("wordWrap", e.target.checked)} />
                </label>
                <label className="flex items-center gap-3 text-sm">
                  <span className="w-24 text-content-2">{t("settings.minimap")}</span>
                  <input type="checkbox" checked={settings.minimap}
                    onChange={(e) => updateSettings("minimap", e.target.checked)} />
                </label>
              </div>
            </section>

            <section>
              <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{t("settings.interface")}</h3>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-24 text-content-2">{t("settings.language")}</span>
                <select value={settings.language} onChange={(e) => {
                    const lang = e.target.value as "zh-CN" | "en-US";
                    updateSettings("language", lang);
                    void changeLanguage(lang);
                  }}
                  className="px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary">
                  <option value="zh-CN">{t("settings.langZhCN")}</option>
                  <option value="en-US">{t("settings.langEnUS")}</option>
                </select>
              </label>
            </section>
          </div>
        )}

        {/* ── 模型 Tab ── */}
        {activeTab === "model" && (
          <div className="space-y-5">
            {/* ── 段 1：添加 Provider（预设按钮，每行排开）── */}
            <section>
              <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-1">{t("settings.aiModel")}</h3>
              <p className="text-xs text-muted/70 mb-2.5">{t("settings.addProviderHint")}</p>
              <div className="flex flex-wrap gap-1.5">
                {Object.keys(PROVIDER_PRESETS).map((name) => (
                  <button key={name} onClick={() => handleAddProvider(name)}
                    className="px-2.5 py-1 text-xs rounded border border-border text-content-2 hover:text-primary hover:border-primary transition-colors bg-surface-2"
                    title={t("settings.addProvider", { name })}>
                    + {name}
                  </button>
                ))}
                <button onClick={() => handleAddProvider()}
                  className="px-2.5 py-1 text-xs rounded border border-dashed border-border text-muted hover:text-content hover:border-primary transition-colors">
                  {t("settings.addCustom")}
                </button>
              </div>
            </section>

            {/* ── 段 2：已配置列表（垂直列表项，每项一行）── */}
            {modelConfig.providers.length > 0 && (
              <section>
                <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-2">
                  {t("settings.configuredProviders", { count: modelConfig.providers.length })}
                </h3>
                <div className="space-y-1">
                  {modelConfig.providers.map((p, idx) => {
                    const isActive = idx === selectedProviderIdx;
                    const isDefault = modelConfig.defaultModel === p.name;
                    return (
                      <div
                        key={`${p.name}-${idx}`}
                        role="button"
                        tabIndex={0}
                        onClick={() => setSelectedProviderIdx(idx)}
                        onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelectedProviderIdx(idx); } }}
                        className={`flex items-center gap-2 px-2.5 py-2 rounded border transition-colors cursor-pointer ${
                          isActive
                            ? "border-primary bg-primary/10"
                            : "border-border bg-surface-2 hover:border-primary/50"
                        }`}
                        style={isActive ? { borderLeft: "3px solid var(--color-primary)" } : { borderLeft: "3px solid transparent" }}
                      >
                        <div className="flex-1 min-w-0">
                          <div className={`text-sm truncate ${isActive ? "text-primary font-medium" : "text-content"}`}>{p.name}</div>
                          <div className="text-[11px] text-muted truncate">{p.model || "—"}</div>
                        </div>
                        {isDefault && (
                          <span className="text-[10px] px-1.5 py-0.5 rounded shrink-0"
                            style={{ background: "var(--color-primary)", color: "#fff", opacity: 0.85 }}>
                            ★
                          </span>
                        )}
                        <button
                          type="button"
                          onClick={(e) => { e.stopPropagation(); handleDeleteProvider(idx); }}
                          onKeyDown={(e) => e.stopPropagation()}
                          className="p-1 text-muted hover:text-danger shrink-0"
                          aria-label={t("settings.deleteProvider", { name: p.name })}
                          title={t("settings.deleteProvider", { name: p.name })}>
                          <Icon name="close" size={12} />
                        </button>
                      </div>
                    );
                  })}
                </div>
              </section>
            )}

            {/* ── 段 3：选中 Provider 详情（分组卡片）── */}
            {currentProvider && (
              <section className="space-y-3">
                {/* 组 A：基本信息 */}
                <div>
                  <h4 className="text-[11px] font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupBasic")}</h4>
                  <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.name")}</span>
                      <input value={currentProvider.name} onChange={(e) => handleProviderChange("name", e.target.value)}
                        className={`flex-1 px-2 py-1 bg-base border rounded text-content text-sm outline-none focus:border-primary ${nameExists ? "border-danger" : "border-border"}`} />
                    </label>
                    {nameExists && (
                      <div className="text-xs" style={{ color: "var(--color-danger)", paddingLeft: "0.25rem" }}>
                        ⚠ {t("settings.nameExists")}
                      </div>
                    )}
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.kind")}</span>
                      <select value={currentProvider.kind} onChange={(e) => handleProviderChange("kind", e.target.value)}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary">
                        <option value="openai">{t("settings.kindOpenai")}</option>
                        <option value="claude">{t("settings.kindClaude")}</option>
                      </select>
                    </label>
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.baseUrl")}</span>
                      <input value={currentProvider.baseUrl} onChange={(e) => handleProviderChange("baseUrl", e.target.value)}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary font-mono text-xs" />
                    </label>
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0" title={t("settings.contextWindowHint")}>{t("settings.contextWindow")}</span>
                      <select
                        value={currentProvider.contextWindow ?? 0}
                        onChange={(e) => handleProviderChange("contextWindow", parseInt(e.target.value))}
                        title={t("settings.contextWindowHint")}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary">
                        {CONTEXT_WINDOW_OPTIONS.map((opt) => (
                          <option key={opt.value} value={opt.value}>{t(opt.labelKey)}</option>
                        ))}
                      </select>
                    </label>
                  </div>
                </div>

                {/* 组 B：鉴权 */}
                <div>
                  <h4 className="text-[11px] font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupAuth")}</h4>
                  <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.apiKey")}</span>
                      <input type="password" value={currentProvider.apiKey}
                        onChange={(e) => handleProviderChange("apiKey", e.target.value)}
                        placeholder="sk-..."
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary font-mono text-xs" />
                    </label>
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.apiKeyEnvLabel")}</span>
                      <input value={currentProvider.apiKeyEnv || ""}
                        onChange={(e) => handleProviderChange("apiKeyEnv", e.target.value)}
                        placeholder={t("settings.apiKeyEnvPlaceholder")}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary font-mono text-xs" />
                    </label>
                    {/* 环境变量识别提示：用 flex 对齐 label 宽度，不硬编码 padding */}
                    {currentProvider.apiKeyEnv && (
                      <div className="flex items-start gap-3">
                        <span className="w-20 shrink-0" />
                        <div className="flex items-center gap-1.5 text-xs"
                          style={{ color: currentProvider.apiKeyResolved ? "var(--color-success)" : "var(--color-warning)" }}>
                          <span>{currentProvider.apiKeyResolved ? "✓" : "⚠"}</span>
                          <span>
                            {currentProvider.apiKeyResolved
                              ? t("settings.apiKeyEnvResolved", { var: currentProvider.apiKeyEnv })
                              : t("settings.apiKeyEnvMissing", { var: currentProvider.apiKeyEnv })}
                          </span>
                        </div>
                      </div>
                    )}
                  </div>
                </div>

                {/* 组 C：模型选择 */}
                <div>
                  <h4 className="text-[11px] font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupModels")}</h4>
                  <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0" title={t("settings.thinkingHint")}>{t("settings.thinking")}</span>
                      <select
                        value={currentProvider.thinking ?? ""}
                        onChange={(e) => handleProviderChange("thinking", e.target.value)}
                        title={t("settings.thinkingHint")}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary">
                        {THINKING_OPTIONS.map((opt) => (
                          <option key={opt.value} value={opt.value}>{t(opt.labelKey)}</option>
                        ))}
                      </select>
                    </label>
                    {currentProvider.models.length > 0 && (
                      <div className="flex flex-wrap gap-1.5 pt-1">
                        {currentProvider.models.map((m) => (
                          <button key={m} onClick={() => handleModelSelect(m)}
                            className={`px-2 py-1 text-xs rounded border transition-colors ${
                              currentProvider.model === m
                                ? "border-primary text-primary bg-primary/10"
                                : "border-border text-muted hover:text-content hover:border-primary"
                            }`}>
                            {m}
                          </button>
                        ))}
                      </div>
                    )}
                    <div className="flex gap-2">
                      <input
                        value={customModel}
                        onChange={(e) => setCustomModel(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter" && customModel.trim() && !e.nativeEvent.isComposing) {
                            handleAddCustomModel(customModel);
                            setCustomModel("");
                          }
                        }}
                        placeholder={t("settings.customModelPlaceholder")}
                        className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm outline-none focus:border-primary" />
                      <button onClick={() => {
                        if (customModel.trim()) { handleAddCustomModel(customModel); setCustomModel(""); }
                      }}
                        className="px-3 py-1 text-xs rounded border border-border text-muted hover:text-content">
                        {t("common.add")}
                      </button>
                    </div>
                  </div>
                </div>

                {/* 操作区：独立成段，不裹在卡片里 */}
                <div className="flex flex-wrap items-center gap-2 pt-1">
                  <button onClick={handleSetDefault}
                    className={`px-3 py-1.5 rounded text-xs border transition-colors ${
                      modelConfig.defaultModel === currentProvider.name
                        ? "border-primary text-primary bg-primary/10 cursor-default"
                        : "border-border text-muted hover:text-content"
                    }`}>
                    {modelConfig.defaultModel === currentProvider.name ? t("settings.currentDefault") : t("settings.setCurrent")}
                  </button>
                  <button onClick={saveConfig} disabled={saving || nameExists}
                    title={t("settings.saveHint")}
                    className="px-4 py-1.5 text-white rounded text-xs font-medium disabled:opacity-50 disabled:cursor-not-allowed"
                    style={{ background: "var(--color-primary)" }}>
                    {saving ? t("settings.saving") : t("settings.saveConfig")}
                  </button>
                  <button onClick={handleSwitchModel} disabled={testing}
                    title={t("settings.switchHint")}
                    className="px-3 py-1.5 rounded text-xs border border-border text-content-2 hover:text-content hover:border-primary transition-colors disabled:opacity-50">
                    {testing ? t("settings.switching") : t("settings.switchModel")}
                  </button>
                </div>
                {/* 结果反馈独立一行 */}
                {testResult && (
                  <div className="text-xs" style={{ color: testStatus === "success" ? "var(--color-success)" : "var(--color-danger)" }}>
                    {testResult}
                  </div>
                )}
              </section>
            )}
          </div>
        )}

        {/* ── 关于 Tab ── */}
        {activeTab === "about" && <AboutSection />}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}

/** 关于面板：版本号 + 检查更新。复用 tauri.ts 的 checkForUpdate / downloadAndInstallUpdate。 */
function AboutSection() {
  const { t } = useTranslation();
  const [version, setVersion] = useState<string>("");
  const [checking, setChecking] = useState(false);
  const [updating, setUpdating] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<{ available: boolean; version: string; body: string } | null>(null);
  const [msg, setMsg] = useState("");
  const [msgStatus, setMsgStatus] = useState<"success" | "error" | "info">("info");

  useEffect(() => {
    // 动态取版本号：Tauri 环境用 @tauri-apps/api/app.getVersion，web 降级显示 package.json 版本
    (async () => {
      try {
        const { getVersion } = await import("@tauri-apps/api/app");
        const v = await getVersion();
        setVersion(v);
      } catch {
        setVersion("");
      }
    })();
  }, []);

  const handleCheck = async () => {
    setChecking(true);
    setMsg("");
    try {
      const info = await checkForUpdate();
      if (info === null) {
        setUpdateInfo(null);
        setMsgStatus("info");
        setMsg(t("settings.about.notSupported"));
      } else if (info.available) {
        setUpdateInfo({ available: true, version: info.version, body: info.body });
        setMsgStatus("info");
        setMsg(t("settings.about.updateAvailable", { version: info.version }));
      } else {
        setUpdateInfo({ available: false, version: "", body: "" });
        setMsgStatus("success");
        setMsg(t("settings.about.upToDate"));
      }
    } catch (e) {
      setMsgStatus("error");
      setMsg(formatError(e));
    } finally {
      setChecking(false);
    }
  };

  const handleInstall = async () => {
    setUpdating(true);
    setMsg("");
    try {
      await downloadAndInstallUpdate();
      setMsgStatus("success");
      setMsg(t("settings.about.installed"));
    } catch (e) {
      setMsgStatus("error");
      setMsg(formatError(e));
    } finally {
      setUpdating(false);
    }
  };

  return (
    <section>
      <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">{t("settings.about.title")}</h3>
      <div className="space-y-3">
        <div className="flex items-center gap-3 text-sm">
          <span className="w-24 text-content-2">{t("settings.about.version")}</span>
          <span className="font-mono text-content">{version || "—"}</span>
        </div>
        <button onClick={handleCheck} disabled={checking}
          className="px-3 py-1.5 rounded text-xs border border-border text-content-2 hover:text-content hover:border-primary transition-colors disabled:opacity-50">
          {checking ? t("settings.about.checking") : t("settings.about.checkUpdate")}
        </button>
        {updateInfo?.available && (
          <button onClick={handleInstall} disabled={updating}
            className="ml-2 px-3 py-1.5 text-white rounded text-xs disabled:opacity-50"
            style={{ background: "var(--color-primary)" }}>
            {updating ? t("settings.about.installing") : t("settings.about.install", { version: updateInfo.version })}
          </button>
        )}
        {msg && (
          <p className="text-xs" style={{ color: msgStatus === "success" ? "var(--color-success)" : msgStatus === "error" ? "var(--color-danger)" : "var(--color-info, var(--color-primary))" }}>
            {msg}
          </p>
        )}
        {updateInfo?.available && updateInfo.body && (
          <pre className="mt-2 p-2 bg-base rounded text-xs text-content-2 font-mono whitespace-pre-wrap max-h-40 overflow-y-auto">{updateInfo.body}</pre>
        )}
      </div>
    </section>
  );
}
