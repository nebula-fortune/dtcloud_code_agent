import { useState, useEffect } from "react";
import { useTranslation } from "react-i18next";
import i18n from "../../i18n";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { SettingsLayout, type SettingsSection } from "@dtcloud/shared-ui/components/settings/SettingsLayout";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import { tauriGatewayTransport } from "../../lib/gatewayTransport";
import { SettingsAboutSection } from "../settings/SettingsAboutSection";
import { SettingsAppearanceSection, type EditorSettings } from "../settings/SettingsAppearanceSection";
import { SettingsModelSection } from "../settings/SettingsModelSection";
import { SettingsPerformanceSection } from "../settings/SettingsPerformanceSection";

const DEFAULT_SETTINGS: EditorSettings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

export function SettingsPanel() {
  const { t } = useTranslation();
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

  // sections 模式：左侧导航 + 单 section 内容区，与原顶部 tab 的"一次一节"交互一致
  const sections: SettingsSection[] = [
    {
      id: "appearance",
      labelKey: "settings.tabs.appearance",
      icon: "sun",
      render: () => <SettingsAppearanceSection settings={settings} onChange={updateSettings} />,
    },
    {
      id: "model",
      labelKey: "settings.tabs.model",
      icon: "agent",
      render: () => (
        <>
          <SettingsModelSection />
          <OfficialAccountSection transport={tauriGatewayTransport} />
        </>
      ),
    },
    {
      id: "performance",
      labelKey: "settings.tabs.performance",
      icon: "clock",
      render: () => <SettingsPerformanceSection />,
    },
    {
      id: "about",
      labelKey: "settings.tabs.about",
      icon: "dtcloud",
      render: () => <SettingsAboutSection />,
    },
  ];

  return (
    <div className="flex flex-col h-full">
      <div className="flex items-center px-3 h-9 bg-surface-2 border-b border-border shrink-0">
        <Icon name="settings" size={16} className="text-primary" />
        <span className="ml-2 text-xs font-semibold uppercase tracking-wide text-muted">{t("settings.title")}</span>
      </div>
      <div className="flex-1 min-h-0">
        <SettingsLayout sections={sections} mode="sections" titleKey="settings.title" />
      </div>
    </div>
  );
}
