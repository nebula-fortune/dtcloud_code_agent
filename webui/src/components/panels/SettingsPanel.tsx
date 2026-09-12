import { useTranslation } from "react-i18next";
import { changeLanguage, type AppLanguage } from "../../i18n";
import { httpGatewayTransport } from "../../lib/panelApi";
import { PerformanceDiagnostics } from "./PerformanceDiagnostics";
import { OfficialAccountSection } from "@dtcloud/shared-ui/components/settings/OfficialAccountSection";

export function SettingsPanel() {
  const { t, i18n } = useTranslation();
  const language: AppLanguage = i18n.language === "en-US" ? "en-US" : "zh-CN";

  return (
    <div className="p-3">
      <h3 className="mb-3 text-xs font-semibold uppercase tracking-wide text-content-3">{t("settings.title")}</h3>
      <div className="space-y-5">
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
        <section className="border-t border-border-1 pt-4">
          <div className="flex items-center justify-between gap-2">
            <span className="text-sm text-content-2">{t("settings.routing")}</span>
            <span className="text-right text-xs text-content-4">{t("settings.routingCommand")}</span>
          </div>
          <p className="mt-2 text-xs text-content-4">{t("settings.routingHint")}</p>
        </section>
        <PerformanceDiagnostics />
        <OfficialAccountSection transport={httpGatewayTransport} />
      </div>
    </div>
  );
}
