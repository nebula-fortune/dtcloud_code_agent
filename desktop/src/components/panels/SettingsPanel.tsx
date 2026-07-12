import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";
import { tauriGetModelConfig, tauriSetModelConfig, tauriSwitchModel } from "../../lib/tauri";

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

const PRESET_MODELS = [
  { provider: "deepseek", model: "deepseek-coder", name: "DeepSeek Coder", baseUrl: "https://api.deepseek.com/v1" },
  { provider: "deepseek", model: "deepseek-chat", name: "DeepSeek Chat", baseUrl: "https://api.deepseek.com/v1" },
  { provider: "openai", model: "gpt-4o", name: "GPT-4o", baseUrl: "https://api.openai.com/v1" },
  { provider: "openai", model: "gpt-4o-mini", name: "GPT-4o Mini", baseUrl: "https://api.openai.com/v1" },
  { provider: "claude", model: "claude-sonnet-4-20250514", name: "Claude Sonnet 4", baseUrl: "https://api.anthropic.com/v1" },
  { provider: "claude", model: "claude-3-5-sonnet-20241022", name: "Claude 3.5 Sonnet", baseUrl: "https://api.anthropic.com/v1" },
];

export function SettingsPanel() {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [selectedProvider, setSelectedProvider] = useState("");
  const [selectedModel, setSelectedModel] = useState("");
  const [apiKey, setApiKey] = useState("");
  const [baseUrl, setBaseUrl] = useState("");
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string>("");
  const [saving, setSaving] = useState(false);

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
      if (config.providers.length > 0) {
        const first = config.providers[0];
        setSelectedProvider(first.name);
        setSelectedModel(config.defaultModel || first.name);
        setApiKey(first.apiKey);
        setBaseUrl(first.baseUrl);
      }
    } catch {}
  };

  const updateSettings = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    localStorage.setItem("dtcloud-settings", JSON.stringify(next));
  };

  const handlePresetSelect = (preset: typeof PRESET_MODELS[0]) => {
    setSelectedProvider(preset.provider);
    setSelectedModel(preset.model);
    setBaseUrl(preset.baseUrl);
  };

  const saveModelConfig = async () => {
    setSaving(true);
    try {
      await tauriSetModelConfig({
        defaultModel: selectedModel,
        activeModel: selectedModel,
        providers: [{
          name: selectedProvider,
          kind: selectedProvider,
          apiKey,
          baseUrl,
          model: selectedModel,
          models: [selectedModel],
        }],
      });
      setTestResult("✓ 配置已保存");
    } catch (e) {
      setTestResult(`✗ 保存失败: ${e}`);
    } finally {
      setSaving(false);
    }
  };

  const testApi = async () => {
    setTesting(true);
    setTestResult("");
    try {
      const result = await tauriSwitchModel(selectedModel);
      setTestResult(`✓ ${result}`);
    } catch (e) {
      setTestResult(`✗ ${e}`);
    } finally {
      setTesting(false);
    }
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

        {/* AI Model settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">AI 模型</h3>

          {/* 预设模型快速选择 */}
          <div className="mb-3">
            <span className="text-xs text-muted mb-2 block">快速选择：</span>
            <div className="flex flex-wrap gap-1.5">
              {PRESET_MODELS.map((preset) => (
                <button key={preset.model} onClick={() => handlePresetSelect(preset)}
                  className={`px-2 py-1 text-xs rounded border transition-colors ${
                    selectedModel === preset.model
                      ? "border-primary text-white"
                      : "border-border text-muted hover:text-content hover:border-primary"
                  }`}
                  style={selectedModel === preset.model ? { background: "var(--color-primary)" } : undefined}>
                  {preset.name}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Provider</span>
              <input value={selectedProvider} onChange={(e) => setSelectedProvider(e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">模型</span>
              <input value={selectedModel} onChange={(e) => setSelectedModel(e.target.value)}
                placeholder="如 deepseek-coder"
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Base URL</span>
              <input value={baseUrl} onChange={(e) => setBaseUrl(e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">API Key</span>
              <input type="password" value={apiKey} onChange={(e) => setApiKey(e.target.value)}
                placeholder="sk-..."
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm" />
            </label>
            <div className="flex items-center gap-3">
              <span className="w-24" />
              <button onClick={saveModelConfig} disabled={saving}
                className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}>
                {saving ? "保存中..." : "保存配置"}
              </button>
              <button onClick={testApi} disabled={testing}
                className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-success, #10b981)" }}>
                {testing ? "测试中..." : "测试连接"}
              </button>
              {testResult && (
                <span className={`text-xs ${testResult.startsWith("✓") ? "text-success" : ""}`}
                  style={!testResult.startsWith("✓") ? { color: "var(--color-danger)" } : undefined}>
                  {testResult}
                </span>
              )}
            </div>
          </div>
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
