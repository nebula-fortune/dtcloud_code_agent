import { useTranslation } from "react-i18next";
import type { BottomPanelTab } from "../../types";
import { PanelTabBar } from "@dtcloud/shared-ui/components/panels/PanelTabBar";
import type { IconName } from "@dtcloud/shared-ui/components/Icons";
import { formatShortcut } from "@dtcloud/shared-ui/shell/shortcuts";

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

/** 底部面板 tab 栏内容容器的 DOM id（PanelTabBar 的 aria-controls 指向它） */
export const BOTTOM_PANEL_CONTENT_ID = "bottom-panel-content";

interface BottomPanelBarProps {
  activeTab: BottomPanelTab;
  onSelect: (tab: BottomPanelTab) => void;
  onClose: () => void;
}

export function BottomPanelBar({ activeTab, onSelect, onClose }: BottomPanelBarProps) {
  const { t } = useTranslation();
  return (
    <PanelTabBar
      tabs={TABS.map(({ id, labelKey, icon }) => ({
        id,
        label: t(labelKey),
        icon,
        hint: id === "terminal" ? formatShortcut("mod+j") : undefined,
      }))}
      activeTab={activeTab}
      // VSCode 惯例：点击已激活的 tab 收起面板；键盘导航经过已激活 tab 不收起
      onTabClick={(tab) => (tab === activeTab ? onClose() : onSelect(tab))}
      onSelect={onSelect}
      onClose={onClose}
      ariaLabel={t("panel.bottom.tools")}
      panelId={BOTTOM_PANEL_CONTENT_ID}
      closeLabel={t("panel.bottom.close")}
    />
  );
}
