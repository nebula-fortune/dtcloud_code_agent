import { useTranslation } from "react-i18next";
import { SettingsLayout, type SettingsSection } from "@dtcloud/shared-ui/components/settings/SettingsLayout";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";
import { changeLanguage, type AppLanguage } from "../../i18n";
import { httpGatewayTransport } from "../../lib/panelApi";
import { PerformanceDiagnostics } from "./PerformanceDiagnostics";

function LanguageSection() {
  const { t, i18n } = useTranslation();
  const language: AppLanguage = i18n.language === "en-US" ? "en-US" : "zh-CN";

  return (
    <section>
      <div className="text-sm font-medium text-content-2">{t("settings.language")}</div>
      <p className="mt-0.5 text-xs text-content-4">{t("settings.languageHint")}</p>
      <div className="mt-2 grid grid-cols-2 gap-1 rounded border border-border-1 bg-base p-1" role="group" aria-label={t("settings.language")}>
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
        <span className="text-right text-xs text-content-4">{t("settings.routingCommand")}</span>
      </div>
      <p className="mt-2 text-xs text-content-4">{t("settings.routingHint")}</p>
    </section>
  );
}

const SECTIONS: readonly SettingsSection[] = [
  { id: "language", labelKey: "settings.language", render: () => <LanguageSection /> },
  { id: "routing", labelKey: "settings.routing", render: () => <RoutingSection /> },
  { id: "performance", labelKey: "settings.performance", render: () => <PerformanceDiagnostics /> },
  { id: "officialAccount", labelKey: "officialAccount.title", render: () => <OfficialAccountSection transport={httpGatewayTransport} /> },
];

export function SettingsPanel() {
  return <SettingsLayout sections={SECTIONS} mode="flat" titleKey="settings.title" />;
}
