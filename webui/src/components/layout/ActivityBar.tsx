import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Sheet } from "@dtcloud/shared-ui/components/overlay/Sheet";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { navRegistry } from "../../lib/navItems";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
  onChatClick: () => void;
}

// 导航项全部来自共享注册表（lib/navItems.ts）：桌面主列 / 移动底栏 / 更多抽屉同源。
const DESKTOP_PRIMARY_ITEMS = navRegistry.desktopPrimary();
const MOBILE_PRIMARY_ITEMS = navRegistry.mobilePrimary();
const MORE_SHEET_ITEMS = navRegistry.mobileOverflow();
const MOBILE_PRIMARY_PANELS = new Set(MOBILE_PRIMARY_ITEMS.map((item) => item.id));

export function ActivityBar({ activePanel, onPanelClick, onChatClick }: ActivityBarProps) {
  const { t } = useTranslation();
  const [moreOpen, setMoreOpen] = useState(false);
  // 更多抽屉两种形态：移动端走 shared Sheet（滑入/下滑关闭/焦点陷阱），
  // 桌面保持原有浮层（定位在 ActivityBar 旁，CSS .more-sheet）。
  const isMobile = useMediaQuery("(max-width: 768px)");

  useEffect(() => {
    if (!moreOpen || isMobile) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMoreOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [moreOpen, isMobile]);

  const closeMore = () => setMoreOpen(false);

  const selectMobileItem = (id: SidebarPanel | "chat" | "more") => {
    if (id === "chat") {
      closeMore();
      onChatClick();
    } else if (id === "more") {
      setMoreOpen((open) => !open);
    } else {
      closeMore();
      onPanelClick(id);
    }
  };

  // 两种形态共用的抽屉内容（header + grid 样式由 styles.css 的两套媒体查询提供）。
  const moreSheetContent = (
    <>
      <div className="mobile-more-header">
        <h2 id="mobile-more-title">{t("navigation.moreFeatures")}</h2>
        <button type="button" onClick={closeMore} aria-label={t("navigation.closeMore")}>
          <Icon name="close" size={18} />
        </button>
      </div>
      <div className="mobile-more-grid">
        {MORE_SHEET_ITEMS.map((item) => (
          <button
            key={item.id}
            type="button"
            className={activePanel === item.id ? "active" : ""}
            onClick={() => selectMobileItem(item.id as SidebarPanel)}
          >
            <Icon name={item.icon} size={21} />
            <span>{t(item.labelKey)}</span>
          </button>
        ))}
      </div>
    </>
  );

  return (
    <>
    <nav className="desktop-activity-bar relative flex w-[72px] shrink-0 flex-col items-center gap-1 overflow-y-auto border-r border-border-1 bg-base py-2" aria-label={t("navigation.features")}>
      {[{ id: "chat" as const, icon: "chat" as const, labelKey: "panel.chat" }, ...DESKTOP_PRIMARY_ITEMS].map((panel) => {
        const isActive = panel.id === "chat" ? activePanel === null : activePanel === panel.id;
        return (
          <Tooltip key={panel.id} content={t(panel.labelKey)} side="right">
            <button
              onClick={() => panel.id === "chat" ? onChatClick() : onPanelClick(panel.id as SidebarPanel)}
              aria-label={t(panel.labelKey)}
              aria-pressed={isActive}
              className={`relative flex h-12 w-16 flex-col items-center justify-center gap-0.5 rounded-md text-xs transition-colors ${
                isActive
                  ? "bg-brand-subtle text-content-1"
                  : "text-content-3 hover:bg-surface-2 hover:text-content-1"
              }`}
            >
              {isActive && (
                <span
                  className="absolute bottom-2 left-0 top-2 w-0.5 rounded-r bg-brand"
                />
              )}
              <Icon name={panel.icon} size={18} />
              <div className="max-w-full truncate px-1">{t(panel.labelKey)}</div>
            </button>
          </Tooltip>
        );
      })}
      <Tooltip content={t("navigation.moreFeatures")} side="right">
        <button
          type="button"
          onClick={() => setMoreOpen((open) => !open)}
          aria-label={t("navigation.moreFeatures")}
          aria-expanded={moreOpen}
          className={`relative flex h-12 w-16 flex-col items-center justify-center gap-0.5 rounded-md text-xs transition-colors ${moreOpen ? "bg-brand-subtle text-content-1" : "text-content-3 hover:bg-surface-2 hover:text-content-1"}`}
        >
          <Icon name="tools" size={18} />
          <div>{t("panel.more")}</div>
        </button>
      </Tooltip>
    </nav>
    <nav className="mobile-activity-bar" aria-label={t("navigation.primary")}>
      {[
        { id: "chat" as const, icon: "chat" as const, labelKey: "panel.chat" },
        ...MOBILE_PRIMARY_ITEMS,
        { id: "more" as const, icon: "tools" as const, labelKey: "panel.more" },
      ].map((item) => {
        const active = item.id === "chat"
          ? activePanel === null
          : item.id === "more"
            ? moreOpen || (activePanel !== null && !MOBILE_PRIMARY_PANELS.has(activePanel))
            : activePanel === item.id;
        return (
          <button
            key={item.id}
            type="button"
            className={active ? "active" : ""}
            aria-current={active ? "page" : undefined}
            aria-expanded={item.id === "more" ? moreOpen : undefined}
            onClick={() => selectMobileItem(item.id as SidebarPanel | "chat" | "more")}
          >
            <Icon name={item.icon} size={20} />
            <span>{t(item.labelKey)}</span>
          </button>
        );
      })}
    </nav>
    {moreOpen && (isMobile ? (
      // 移动端：Sheet 提供遮罩/滑入/下滑 >80px 关闭/焦点陷阱；mb-14 让抽屉停在
      // 底部导航栏（56px）上方，保持原浮层相对底栏的位置关系。
      <Sheet open onClose={closeMore} labelledBy="mobile-more-title" className="mb-14 p-3">
        {moreSheetContent}
      </Sheet>
    ) : (
      // 桌面：原有浮层形态不变（.more-backdrop/.more-sheet 媒体查询规则）。
      <>
        <button
          type="button"
          className="more-backdrop"
          aria-label={t("navigation.closeMore")}
          onClick={closeMore}
        />
        <section className="more-sheet" role="dialog" aria-modal="true" aria-labelledby="mobile-more-title">
          {moreSheetContent}
        </section>
      </>
    ))}
    </>
  );
}
