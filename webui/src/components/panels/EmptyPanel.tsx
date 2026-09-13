import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";

/** 占位面板统一空态：图标 + 一句话说明 + 「即将推出」。 */
export function EmptyPanel({ icon, title, description }: { icon: IconName; title: string; description: string }) {
  const { t } = useTranslation();
  return (
    <div className="p-3">
      <h3 className="text-xs font-semibold uppercase tracking-wide text-content-3 mb-3">{title}</h3>
      <div className="flex flex-col items-center gap-2 py-8 text-center">
        <Icon name={icon} size={24} className="text-content-4" />
        <p className="text-xs text-content-3">{description}</p>
        <span className="rounded border border-border-1 px-1.5 py-0.5 text-xs text-content-4">{t("sidebarPanel.comingSoon")}</span>
      </div>
    </div>
  );
}
