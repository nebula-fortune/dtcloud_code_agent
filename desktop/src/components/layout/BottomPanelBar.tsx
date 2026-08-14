import { useTranslation } from "react-i18next";
import type { BottomPanelTab } from "../../types";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";

const TABS: ReadonlyArray<{ id: BottomPanelTab; labelKey: string; icon: IconName }> = [
  { id: "terminal", labelKey: "panel.bottom.terminal", icon: "terminal" },
  { id: "diff", labelKey: "panel.bottom.diff", icon: "diff" },
  { id: "review", labelKey: "panel.bottom.review", icon: "review" },
  { id: "solo", labelKey: "panel.bottom.solo", icon: "solo" },
  { id: "tasks", labelKey: "panel.bottom.tasks", icon: "tasks" },
  { id: "agent", labelKey: "panel.bottom.agent", icon: "agent" },
  { id: "browser", labelKey: "panel.bottom.browser", icon: "browser" },
  { id: "figma", labelKey: "panel.bottom.figma", icon: "figma" },
];

interface BottomPanelBarProps {
  activeTab: BottomPanelTab;
  onSelect: (tab: BottomPanelTab) => void;
  onClose: () => void;
}

export function BottomPanelBar({ activeTab, onSelect, onClose }: BottomPanelBarProps) {
  const { t } = useTranslation();

  return (
    <div className="flex h-9 shrink-0 items-center border-b border-border bg-surface-2">
      <div
        role="tablist"
        aria-label={t("panel.bottom.tools")}
        className="flex min-w-0 flex-1 items-center self-stretch overflow-x-auto px-1"
      >
        {TABS.map((tab) => {
          const active = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              aria-selected={active}
              onClick={() => onSelect(tab.id)}
              title={tab.id === "terminal" ? `${t(tab.labelKey)} (Ctrl+J)` : t(tab.labelKey)}
              className={`relative flex h-full shrink-0 items-center gap-1.5 px-2.5 text-xs font-medium transition-colors ${
                active ? "text-content" : "text-muted hover:bg-surface-3 hover:text-content"
              }`}
            >
              <Icon name={tab.icon} size={13} className={active ? "text-primary" : ""} />
              <span>{t(tab.labelKey)}</span>
              {active && <span className="absolute inset-x-2 bottom-0 h-0.5 rounded-t bg-primary" />}
            </button>
          );
        })}
      </div>
      <button
        type="button"
        onClick={onClose}
        className="mx-1 grid h-7 w-7 shrink-0 place-items-center rounded text-muted hover:bg-surface-3 hover:text-content"
        aria-label={t("panel.bottom.close")}
        title={t("panel.bottom.close")}
      >
        <Icon name="close" size={14} />
      </button>
    </div>
  );
}
