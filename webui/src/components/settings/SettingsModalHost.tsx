import { useTranslation } from "react-i18next";
import { SettingsModal } from "@dtcloud/shared-ui/components/settings/SettingsModal";
import type { SettingsSection } from "@dtcloud/shared-ui/components/settings/SettingsLayout";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import { SettingsModelSection } from "@dtcloud/shared-ui/components/settings/SettingsModelSection";
import { ensureModelSectionI18n } from "@dtcloud/shared-ui/components/settings/registerModelSectionI18n";

// settings.model 键随本懒 chunk 注册（labelKey 在 SECTIONS 中先于组件被 t()）。
ensureModelSectionI18n();
import { changeLanguage, type AppLanguage } from "../../i18n";
import { httpGatewayTransport, httpModelTransport } from "../../lib/panelApi";
import { PerformanceDiagnostics } from "../panels/PerformanceDiagnostics";

function LanguageSection() {
  const { t, i18n } = useTranslation();
  const language: AppLanguage = i18n.language === "en-US" ? "en-US" : "zh-CN";

  return (
    <section>
      <div className="text-sm font-medium text-content-2">{t("settings.language")}</div>
      <p className="mt-0.5 text-xs text-content-2">{t("settings.languageHint")}</p>
      <div className="mt-3 grid max-w-sm grid-cols-2 gap-1 rounded-md border border-border-1 bg-base p-1" role="group" aria-label={t("settings.language")}>
        {(["zh-CN", "en-US"] as const).map((option) => (
          <button
            key={option}
            type="button"
            aria-pressed={language === option}
            onClick={() => void changeLanguage(option)}
            className={`rounded px-2 py-1.5 text-xs font-medium transition-colors ${
              language === option
                ? "bg-surface-3 text-content-1"
                : "text-content-3 hover:text-content-1"
            }`}
          >
            {t(option === "zh-CN" ? "settings.zhCN" : "settings.enUS")}
          </button>
        ))}
      </div>
    </section>
  );
}

function RoutingSection() {
  const { t } = useTranslation();
  return (
    <section className="border-t border-border-1 pt-4">
      <div className="flex items-center justify-between gap-2">
        <span className="text-sm text-content-2">{t("settings.routing")}</span>
        <span className="text-right text-xs text-content-2">{t("settings.routingCommand")}</span>
      </div>
      <p className="mt-2 text-xs text-content-2">{t("settings.routingHint")}</p>
    </section>
  );
}

const SECTIONS: readonly SettingsSection[] = [
  { id: "language", labelKey: "settings.language", icon: "dtcloud", render: () => <LanguageSection /> },
  { id: "model", labelKey: "settings.tabs.model", icon: "agent", descriptionKey: "settings.descModel", render: () => <SettingsModelSection transport={httpModelTransport} /> },
  { id: "routing", labelKey: "settings.routing", icon: "tools", render: () => <RoutingSection /> },
  { id: "performance", labelKey: "settings.performance", icon: "clock", render: () => <PerformanceDiagnostics /> },
  { id: "officialAccount", labelKey: "officialAccount.title", icon: "dtcloud", render: () => <OfficialAccountSection transport={httpGatewayTransport} /> },
];

export interface SettingsModalHostProps {
  open: boolean;
  onClose: () => void;
}

/** WebUI 设置中心：居中模态大窗（与桌面端同一交互），替代原侧栏窄面板。 */
export function SettingsModalHost({ open, onClose }: SettingsModalHostProps) {
  return <SettingsModal open={open} onClose={onClose} sections={SECTIONS} />;
}
