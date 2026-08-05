import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "../../lib/tauri";
import { formatError } from "../../lib/utils";
import type { ProviderConfig, ModelConfig } from "../../types";

interface Settings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  language: string;
}

const DEFAULT_SETTINGS: Settings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

const PROVIDER_PRESETS: Record<string, { kind: string; baseUrl: string; models: string[] }> = {
  deepseek: { kind: "openai", baseUrl: "https://api.deepseek.com", models: ["deepseek-chat", "deepseek-coder", "deepseek-reasoner"] },
  openai: { kind: "openai", baseUrl: "https://api.openai.com/v1", models: ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "o3"] },
  claude: { kind: "claude", baseUrl: "https://api.anthropic.com/v1", models: ["claude-sonnet-4-20250514", "claude-3-5-sonnet-20241022"] },
  qwen: { kind: "openai", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: ["qwen-max", "qwen-plus", "qwen-turbo"] },
  glm: { kind: "openai", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: ["glm-4-plus", "glm-4-flash", "glm-4v-plus"] },
  "sense-nova": { kind: "openai", baseUrl: "https://token.sensenova.cn/v1", models: ["sensenova-6.7-flash-lite"] },
};

export function SettingsPanel() {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [modelConfig, setModelConfig] = useState<ModelConfig>({ defaultModel: "", activeModel: "", providers: [] });
  const [selectedProviderIdx, setSelectedProviderIdx] = useState(0);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState("");
  const [saving, setSaving] = useState(false);
  const [customModel, setCustomModel] = useState("");

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try { setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) }); } catch {}
    }
    loadModelConfig();
  }, []);

  const loadModelConfig = async () => {
    try {
      const config = await tauriGetModelConfig();
      setModelConfig(config);
      if (config.providers.length > 0) {
        const idx = config.providers.findIndex((p) => p.name === config.defaultModel);
        setSelectedProviderIdx(idx >= 0 ? idx : 0);
      }
    } catch {}
  };

  const updateSettings = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    localStorage.setItem("dtcloud-settings", JSON.stringify(next));
  };

  const currentProvider = modelConfig.providers[selectedProviderIdx];

  const handleAddProvider = (presetName?: string) => {
    const preset = presetName ? PROVIDER_PRESETS[presetName] : null;
    const newProvider: ProviderConfig = {
      name: presetName || `provider-${Date.now()}`,
      kind: preset?.kind || "openai",
      baseUrl: preset?.baseUrl || "",
      apiKey: "",
      model: preset?.models[0] || "",
      models: preset?.models || [],
    };
    const next = {
      ...modelConfig,
      providers: [...modelConfig.providers, newProvider],
    };
    setModelConfig(next);
    setSelectedProviderIdx(next.providers.length - 1);
  };

  const handleDeleteProvider = (idx: number) => {
    const deleted = modelConfig.providers[idx];
    const next = {
      ...modelConfig,
      providers: modelConfig.providers.filter((_, i) => i !== idx),
    };
    // 如果删除的是当前默认 provider，重置为第一个剩余 provider
    if (deleted && modelConfig.defaultModel === deleted.name) {
      next.defaultModel = next.providers[0]?.name || "";
    }
    setModelConfig(next);
    setSelectedProviderIdx(Math.min(selectedProviderIdx, next.providers.length - 1));
  };

  const handleProviderChange = (field: keyof ProviderConfig, value: string | string[]) => {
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
    setSaving(true);
    setTestResult("");
    try {
      const providers = modelConfig.providers.map((p) => ({
        ...p,
        apiKey: p.apiKey === "****" ? "" : p.apiKey,
      }));
      await tauriSetModelConfig({
        defaultModel: modelConfig.defaultModel || (providers[0]?.name ?? ""),
        activeModel: currentProvider ? `${currentProvider.name}/${currentProvider.model}` : "",
        providers,
      });
      setTestResult("✓ 配置已保存");
    } catch (e) {
      setTestResult(`✗ 保存失败: ${formatError(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const handleSwitchModel = async () => {
    if (!currentProvider) return;
    setTesting(true);
    setTestResult("");
    try {
      const result = await tauriSwitchModel(`${currentProvider.name}/${currentProvider.model}`);
      setTestResult(`✓ ${result}`);
    } catch (e) {
      setTestResult(`✗ ${formatError(e)}`);
    } finally {
      setTesting(false);
    }
  };

  const handleSetDefault = () => {
    if (!currentProvider) return;
    setModelConfig({ ...modelConfig, defaultModel: currentProvider.name });
  };

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">设置</span>
      </div>

      <div className="flex-1 overflow-y-auto p-4 space-y-6">
        {/* Editor settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">编辑器</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">字体大小</span>
              <input type="number" value={settings.fontSize}
                onChange={(e) => updateSettings("fontSize", parseInt(e.target.value) || 14)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Tab 大小</span>
              <input type="number" value={settings.tabSize}
                onChange={(e) => updateSettings("tabSize", parseInt(e.target.value) || 4)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">自动换行</span>
              <input type="checkbox" checked={settings.wordWrap}
                onChange={(e) => updateSettings("wordWrap", e.target.checked)} />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">小地图</span>
              <input type="checkbox" checked={settings.minimap}
                onChange={(e) => updateSettings("minimap", e.target.checked)} />
            </label>
          </div>
        </section>

        {/* AI Provider/Model settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">AI 模型</h3>

          {/* Provider list */}
          <div className="mb-3">
            <div className="flex items-center justify-between mb-2">
              <span className="text-xs text-muted">Provider 列表</span>
              <div className="flex gap-1">
                {Object.keys(PROVIDER_PRESETS).map((name) => (
                  <button key={name} onClick={() => handleAddProvider(name)}
                    className="px-1.5 py-0.5 text-xs rounded border border-border text-muted hover:text-content hover:border-primary transition-colors"
                    title={`添加 ${name}`}>
                    +{name}
                  </button>
                ))}
                <button onClick={() => handleAddProvider()}
                  className="px-1.5 py-0.5 text-xs rounded border border-border text-muted hover:text-content hover:border-primary transition-colors">
                  +自定义
                </button>
              </div>
            </div>
            <div className="flex flex-wrap gap-1.5">
              {modelConfig.providers.map((p, idx) => (
                <div
                  key={p.name}
                  role="button"
                  tabIndex={0}
                  onClick={() => setSelectedProviderIdx(idx)}
                  onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setSelectedProviderIdx(idx); } }}
                  className={`px-2 py-1 text-xs rounded border transition-colors flex items-center gap-1.5 cursor-pointer ${
                    idx === selectedProviderIdx
                      ? "border-primary text-white"
                      : "border-border text-muted hover:text-content hover:border-primary"
                  }`}
                  style={idx === selectedProviderIdx ? { background: "var(--color-primary)" } : undefined}>
                  {p.name}
                  {modelConfig.defaultModel === p.name && (
                    <span className="text-[10px] opacity-70">(默认)</span>
                  )}
                  <button
                    type="button"
                    onClick={(e) => { e.stopPropagation(); handleDeleteProvider(idx); }}
                    onKeyDown={(e) => e.stopPropagation()}
                    className="ml-1 opacity-50 hover:opacity-100"
                    aria-label={`删除 ${p.name}`}
                    title={`删除 ${p.name}`}>
                    <Icon name="close" size={10} />
                  </button>
                </div>
              ))}
              {modelConfig.providers.length === 0 && (
                <span className="text-xs text-muted">点击上方按钮添加 Provider</span>
              )}
            </div>
          </div>

          {/* Selected provider details */}
          {currentProvider && (
            <div className="space-y-2 p-3 rounded border border-border bg-surface-2">
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">名称</span>
                <input value={currentProvider.name} onChange={(e) => handleProviderChange("name", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">类型</span>
                <select value={currentProvider.kind} onChange={(e) => handleProviderChange("kind", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm">
                  <option value="openai">OpenAI Compatible</option>
                  <option value="claude">Claude (Anthropic)</option>
                </select>
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">Base URL</span>
                <input value={currentProvider.baseUrl} onChange={(e) => handleProviderChange("baseUrl", e.target.value)}
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>
              <label className="flex items-center gap-3 text-sm">
                <span className="w-20 text-content-2">API Key</span>
                <input type="password" value={currentProvider.apiKey}
                  onChange={(e) => handleProviderChange("apiKey", e.target.value)}
                  placeholder="sk-..."
                  className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
              </label>

              {/* Model selection */}
              <div className="mt-3">
                <span className="text-xs text-muted mb-2 block">选择模型：</span>
                <div className="flex flex-wrap gap-1.5 mb-2">
                  {currentProvider.models.map((m) => (
                    <button key={m} onClick={() => handleModelSelect(m)}
                      className={`px-2 py-1 text-xs rounded border transition-colors ${
                        currentProvider.model === m
                          ? "border-primary text-white"
                          : "border-border text-muted hover:text-content hover:border-primary"
                      }`}
                      style={currentProvider.model === m ? { background: "var(--color-primary)" } : undefined}>
                      {m}
                    </button>
                  ))}
                </div>
                <div className="flex gap-2">
                  <input
                    value={customModel}
                    onChange={(e) => setCustomModel(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && customModel.trim()) {
                        handleAddCustomModel(customModel);
                        setCustomModel("");
                      }
                    }}
                    placeholder="添加自定义模型..."
                    className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
                  <button onClick={() => {
                    if (customModel.trim()) { handleAddCustomModel(customModel); setCustomModel(""); }
                  }}
                    className="px-2 py-1 text-xs rounded border border-border text-muted hover:text-content">
                    添加
                  </button>
                </div>
              </div>

              {/* Actions */}
              <div className="flex items-center gap-2 mt-3 pt-3 border-t border-border">
                <button onClick={handleSetDefault}
                  className={`px-3 py-1 rounded text-xs border transition-colors ${
                    modelConfig.defaultModel === currentProvider.name
                      ? "border-primary text-primary bg-primary/10"
                      : "border-border text-muted hover:text-content"
                  }`}>
                  {modelConfig.defaultModel === currentProvider.name ? "✓ 当前默认" : "设为默认"}
                </button>
                <button onClick={saveConfig} disabled={saving}
                  className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                  style={{ background: "var(--color-primary)" }}>
                  {saving ? "保存中..." : "保存配置"}
                </button>
                <button onClick={handleSwitchModel} disabled={testing}
                  className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                  style={{ background: "var(--color-success, #10b981)" }}>
                  {testing ? "切换中..." : "切换到此模型"}
                </button>
                {testResult && (
                  <span className={`text-xs ${testResult.startsWith("✓") ? "text-success" : ""}`}
                    style={!testResult.startsWith("✓") ? { color: "var(--color-danger)" } : undefined}>
                    {testResult}
                  </span>
                )}
              </div>
            </div>
          )}
        </section>

        {/* Interface */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">界面</h3>
          <label className="flex items-center gap-3 text-sm">
            <span className="w-24 text-content-2">语言</span>
            <select value={settings.language} onChange={(e) => updateSettings("language", e.target.value)}
              className="px-2 py-1 bg-base border border-border rounded text-content text-sm">
              <option value="zh-CN">简体中文</option>
              <option value="en-US">English</option>
            </select>
          </label>
        </section>
      </div>
    </div>
  );
}
