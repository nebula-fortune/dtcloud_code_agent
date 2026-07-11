import { useState, useEffect } from "react";
import { Icon } from "../common/Icons";

interface Settings {
  fontSize: number;
  tabSize: number;
  wordWrap: boolean;
  minimap: boolean;
  apiProvider: string;
  apiModel: string;
  apiBaseUrl: string;
  apiKey: string;
  language: string;
}

const DEFAULT_SETTINGS: Settings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  apiProvider: "deepseek",
  apiModel: "deepseek-coder",
  apiBaseUrl: "https://api.deepseek.com/v1",
  apiKey: "",
  language: "zh-CN",
};

export function SettingsPanel() {
  const [settings, setSettings] = useState<Settings>(DEFAULT_SETTINGS);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<string>("");

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try {
        setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) });
      } catch {}
    }
  }, []);

  const update = (key: keyof Settings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    localStorage.setItem("dtcloud-settings", JSON.stringify(next));
  };

  const testApi = async () => {
    setTesting(true);
    setTestResult("");
    try {
      const res = await fetch(`${settings.apiBaseUrl}/models`, {
        headers: { Authorization: `Bearer ${settings.apiKey}` },
      });
      if (res.ok) {
        setTestResult("✓ 连接成功");
      } else {
        setTestResult(`✗ HTTP ${res.status}`);
      }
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
              <input
                type="number"
                value={settings.fontSize}
                onChange={(e) => update("fontSize", parseInt(e.target.value) || 14)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Tab 大小</span>
              <input
                type="number"
                value={settings.tabSize}
                onChange={(e) => update("tabSize", parseInt(e.target.value) || 4)}
                className="w-20 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">自动换行</span>
              <input
                type="checkbox"
                checked={settings.wordWrap}
                onChange={(e) => update("wordWrap", e.target.checked)}
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">小地图</span>
              <input
                type="checkbox"
                checked={settings.minimap}
                onChange={(e) => update("minimap", e.target.checked)}
              />
            </label>
          </div>
        </section>

        {/* API settings */}
        <section>
          <h3 className="text-xs font-semibold uppercase tracking-wide text-muted mb-3">AI 模型</h3>
          <div className="space-y-2">
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Provider</span>
              <input
                value={settings.apiProvider}
                onChange={(e) => update("apiProvider", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">模型</span>
              <input
                value={settings.apiModel}
                onChange={(e) => update("apiModel", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">Base URL</span>
              <input
                value={settings.apiBaseUrl}
                onChange={(e) => update("apiBaseUrl", e.target.value)}
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <label className="flex items-center gap-3 text-sm">
              <span className="w-24 text-content-2">API Key</span>
              <input
                type="password"
                value={settings.apiKey}
                onChange={(e) => update("apiKey", e.target.value)}
                placeholder="sk-..."
                className="flex-1 px-2 py-1 bg-base border border-border rounded text-content text-sm"
              />
            </label>
            <div className="flex items-center gap-3">
              <span className="w-24" />
              <button
                onClick={testApi}
                disabled={testing}
                className="px-3 py-1 text-white rounded text-xs disabled:opacity-50"
                style={{ background: "var(--color-primary)" }}
              >
                {testing ? "测试中..." : "测试连接"}
              </button>
              {testResult && (
                <span className={`text-xs ${testResult.startsWith("✓") ? "text-success" : ""}`}
                  style={!testResult.startsWith("✓") ? { color: "var(--color-danger)" } : undefined}
                >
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
            <select
              value={settings.language}
              onChange={(e) => update("language", e.target.value)}
              className="px-2 py-1 bg-base border border-border rounded text-content text-sm"
            >
              <option value="zh-CN">简体中文</option>
              <option value="en-US">English</option>
            </select>
          </label>
        </section>
      </div>
    </div>
  );
}
