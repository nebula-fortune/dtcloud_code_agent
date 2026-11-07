import { useState, useEffect } from "react";
import { SettingsModal } from "@dtcloud/shared-ui/components/settings/SettingsModal";
import type { SettingsSection } from "@dtcloud/shared-ui/components/settings/SettingsLayout";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import { SettingsModelSection } from "@dtcloud/shared-ui/components/settings/SettingsModelSection";
import { ensureModelSectionI18n } from "@dtcloud/shared-ui/components/settings/registerModelSectionI18n";
import i18n from "../../i18n";

// settings.model 键注册（懒 JSON；幂等，initialized 前调用会延迟到初始化后）。
ensureModelSectionI18n();
import { tauriGatewayTransport } from "../../lib/gatewayTransport";
import { tauriModelTransport } from "../../lib/modelTransport";
import { SettingsAboutSection } from "../settings/SettingsAboutSection";
import { SettingsAppearanceSection, type EditorSettings } from "../settings/SettingsAppearanceSection";
import { SettingsConnectionSection } from "../settings/SettingsConnectionSection";
import { SettingsPerformanceSection } from "../settings/SettingsPerformanceSection";

const DEFAULT_SETTINGS: EditorSettings = {
  fontSize: 14,
  tabSize: 4,
  wordWrap: false,
  minimap: true,
  language: "zh-CN",
};

export interface DesktopSettingsModalProps {
  open: boolean;
  onClose: () => void;
}

/** 桌面端设置中心：居中模态大窗（VSCode 风格），替代原侧栏窄面板。 */
export function DesktopSettingsModal({ open, onClose }: DesktopSettingsModalProps) {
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
    try {
      localStorage.setItem("dtcloud-settings", JSON.stringify(next));
      // 同窗口写 localStorage 不触发 storage 事件，派发自定义事件同步打开中的编辑器
      window.dispatchEvent(new Event("dtcloud:settings"));
    } catch { /* 隐私模式忽略 */ }
  };

  const sections: SettingsSection[] = [
    {
      id: "appearance",
      labelKey: "settings.tabs.appearance",
      icon: "sun",
      descriptionKey: "settings.descAppearance",
      render: () => <SettingsAppearanceSection settings={settings} onChange={updateSettings} />,
    },
    {
      id: "model",
      labelKey: "settings.tabs.model",
      icon: "agent",
      descriptionKey: "settings.descModel",
      render: () => <SettingsModelSection transport={tauriModelTransport} />,
    },
    {
      id: "daemon",
      labelKey: "settings.tabs.daemon",
      icon: "history",
      descriptionKey: "settings.descDaemon",
      render: () => <SettingsConnectionSection />,
    },
    {
      id: "officialAccount",
      labelKey: "officialAccount.title",
      icon: "dtcode",
      render: () => <OfficialAccountSection transport={tauriGatewayTransport} />,
    },
    {
      id: "performance",
      labelKey: "settings.tabs.performance",
      icon: "clock",
      descriptionKey: "settings.descPerformance",
      render: () => <SettingsPerformanceSection />,
    },
    {
      id: "about",
      labelKey: "settings.tabs.about",
      icon: "dtcloud",
      render: () => <SettingsAboutSection />,
    },
  ];

  return <SettingsModal open={open} onClose={onClose} sections={sections} />;
}
