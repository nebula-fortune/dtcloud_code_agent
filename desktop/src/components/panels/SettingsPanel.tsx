import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import { tauriGatewayTransport } from "../../lib/gatewayTransport";
import { SettingsAboutSection } from "../settings/SettingsAboutSection";
import { SettingsAppearanceSection, type EditorSettings } from "../settings/SettingsAppearanceSection";
import { SettingsModelSection } from "../settings/SettingsModelSection";
import { SettingsPerformanceSection } from "../settings/SettingsPerformanceSection";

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
  const [activeTab, setActiveTab] = useState<SettingsTab>("appearance");
  const [settings, setSettings] = useState<EditorSettings>({ ...DEFAULT_SETTINGS, language: i18n.language });

  useEffect(() => {
    const saved = localStorage.getItem("dtcloud-settings");
    if (saved) {
      try { setSettings({ ...DEFAULT_SETTINGS, ...JSON.parse(saved) }); } catch { /* 隐私模式忽略 */ }
    }
  }, []);

  const updateSettings = (key: keyof EditorSettings, value: unknown) => {
    const next = { ...settings, [key]: value };
    setSettings(next);
    try { localStorage.setItem("dtcloud-settings", JSON.stringify(next)); } catch { /* 隐私模式忽略 */ }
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
          <>
            <SettingsModelSection />
            <OfficialAccountSection transport={tauriGatewayTransport} />
          </>
        )}

        {activeTab === "performance" && <SettingsPerformanceSection />}

        {/* ── 关于 Tab ── */}
        {activeTab === "about" && <SettingsAboutSection />}
      </div>
    </div>
  );
}
