import { useState, useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import { useConfirm } from "../common/useConfirm";
import { ConfirmDialog } from "../common/ConfirmDialog";
import type { ProviderConfig, ModelConfig } from "../../types";
import { SettingsAboutSection } from "../settings/SettingsAboutSection";
import { SettingsAppearanceSection, type EditorSettings } from "../settings/SettingsAppearanceSection";
import { SettingsPerformanceSection } from "../settings/SettingsPerformanceSection";
import {
  CONTEXT_WINDOW_OPTIONS,
  PROVIDER_PRESETS,
  THINKING_OPTIONS,
  createProvider,
  diffModelConfig,
  hasDuplicateProviderNames,
  normalizeModelConfig,
  removeProvider,
  updateProvider,
} from "../settings/modelSettings";

type SettingsTab = "appearance" | "model" | "performance" | "about";

const DEFAULT_SETTINGS: EditorSettings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

export function SettingsPanel() {
  const { t } = useTranslation();
  const { confirm, state: confirmState, handleResult } = useConfirm();
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const [settings, setSettings] = useState<EditorSettings>({ ...DEFAULT_SETTINGS, language: i18n.language });
  const [modelConfig, setModelConfig] = useState<ModelConfig>({ defaultModel: "", activeModel: "", providers: [] });
  // 加载完成后的原始配置快照，用于检测 dirty
  const loadedRef = useRef<ModelConfig | null>(null);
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
      const config = normalizeModelConfig(await tauriGetModelConfig());
      setModelConfig(config);
      loadedRef.current = config;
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
    return JSON.stringify(modelConfig) !== JSON.stringify(loadedRef.current);
  }, [modelConfig]);

  // 未保存差异摘要，悬停“有未保存的更改”标签时可见
  const dirtyDetails = useMemo(() => {
    if (!loadedRef.current || !isDirty) return "";
    return diffModelConfig(loadedRef.current, modelConfig);
  }, [isDirty, modelConfig]);

  const updateSettings = (key: keyof EditorSettings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    try { localStorage.setItem("dtcloud-settings", JSON.stringify(next)); } catch { /* 隐私模式忽略 */ }
  };

  const currentProvider = modelConfig.providers[selectedProviderIdx];

  const handleAddProvider = (presetName?: string) => {
    // 去重：同名 provider 已存在则不重复添加，直接选中它
    if (presetName) {
      const existingIdx = modelConfig.providers.findIndex((p) => p.name === presetName);
      if (existingIdx >= 0) {
        setSelectedProviderIdx(existingIdx);
        return;
      }
    }
    const newProvider = createProvider(presetName);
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
    const next = removeProvider(modelConfig, deleteIdx);
    setModelConfig(next);
    setSelectedProviderIdx(Math.min(selectedProviderIdx, Math.max(0, next.providers.length - 1)));
  };

  // name 重复校验
  const nameExists = useMemo(() => {
    return hasDuplicateProviderNames(modelConfig.providers);
  }, [modelConfig.providers]);

  const handleProviderChange = (field: keyof ProviderConfig, value: string | string[] | number) => {
    if (!currentProvider) return;
    setModelConfig(updateProvider(modelConfig, selectedProviderIdx, field, value));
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
      // 保存后从后端重新加载，使内存状态与磁盘保持一致，避免往返字段差异导致 dirty。
      await loadModelConfig();
    } catch (e) {
      setTestResult(t("settings.saveFailed", { error: formatError(e, t("error.operationFailed")) }));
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
      setTestResult(t("settings.switchFailed", { error: formatError(e, t("error.operationFailed")) }));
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
    { id: "performance", labelKey: "settings.tabs.performance", icon: "clock" },
    { id: "about", labelKey: "settings.tabs.about", icon: "dtcloud" },
  ];

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.title")}</span>
        {isDirty && (
          <span
            className="ml-auto text-xs px-2 py-0.5 rounded-full cursor-help"
            title={dirtyDetails}
            style={{ background: "var(--color-warning-light, rgba(245,158,11,0.15))", color: "var(--color-warning)" }}
          >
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
          <SettingsAppearanceSection settings={settings} onChange={updateSettings} />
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
                          <div className="text-xs text-muted truncate">{p.model || "—"}</div>
                        </div>
                        {isDefault && (
                          <span className="text-xs px-1.5 py-0.5 rounded shrink-0"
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
                  <h4 className="text-xs font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupBasic")}</h4>
                  <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
                    <label className="flex items-center gap-3 text-sm">
                      <span className="w-20 text-content-2 shrink-0">{t("settings.name")}</span>
                      <input value={currentProvider.name} onChange={(e) => handleProviderChange("name", e.target.value)}
                        className={`flex-1 px-2 py-1 bg-base border rounded text-content text-sm outline-none focus:border-primary ${nameExists ? "border-danger" : "border-border"}`} />
                    </label>
                    {nameExists && (
                      <div className="flex items-center gap-1.5 text-xs" style={{ color: "var(--color-danger)", paddingLeft: "0.25rem" }}>
                        <span aria-hidden="true"><Icon name="alert" size={12} /></span>
                        {t("settings.nameExists")}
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
                  <h4 className="text-xs font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupAuth")}</h4>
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
                          <span aria-hidden="true">
                            <Icon name={currentProvider.apiKeyResolved ? "check" : "alert"} size={12} />
                          </span>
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
                  <h4 className="text-xs font-semibold uppercase tracking-wide text-muted/80 mb-2">{t("settings.groupModels")}</h4>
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

        {activeTab === "performance" && <SettingsPerformanceSection />}

        {/* ── 关于 Tab ── */}
        {activeTab === "about" && <SettingsAboutSection />}
      </div>
      <ConfirmDialog state={confirmState} onResult={handleResult} />
    </div>
  );
}
