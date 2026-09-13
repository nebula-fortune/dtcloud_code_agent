import { lazy, Suspense, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Sheet } from "@dtcloud/shared-ui/components/overlay/Sheet";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { navRegistry } from "../../lib/navItems";
import type { SidebarPanel } from "../../types";

// 桌面"更多"浮层走 shared Popover，懒加载以免 Popover/anchoredOverlay 进入 entry chunk
const DesktopMoreSheet = lazy(() => import("./DesktopMoreSheet").then((module) => ({ default: module.DesktopMoreSheet })));

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
  onChatClick: () => void;
  /** 窄屏隐藏标题栏命令入口且 Ctrl+K/P 在触屏不可用，"更多"抽屉提供命令面板入口 */
  onOpenCommandPalette: () => void;
}

// 导航项全部来自共享注册表（lib/navItems.ts）：桌面主列 / 移动底栏 / 更多抽屉同源。
const DESKTOP_PRIMARY_ITEMS = navRegistry.desktopPrimary();
const MOBILE_PRIMARY_ITEMS = navRegistry.mobilePrimary();
const MORE_SHEET_ITEMS = navRegistry.mobileOverflow();
const MOBILE_PRIMARY_PANELS = new Set(MOBILE_PRIMARY_ITEMS.map((item) => item.id));

export function ActivityBar({ activePanel, onPanelClick, onChatClick, onOpenCommandPalette }: ActivityBarProps) {
  const { t } = useTranslation();
  const [moreOpen, setMoreOpen] = useState(false);
  // 更多抽屉两种形态：移动端走 shared Sheet（滑入/下滑关闭/焦点陷阱），
  // 桌面走 shared Popover（锚定"更多"按钮，Esc/外点/滚动关闭并还原焦点）。
  const isMobile = useMediaQuery("(max-width: 768px)");
  const moreButtonRef = useRef<HTMLButtonElement>(null);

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
        {isMobile && (
          <button
            type="button"
            onClick={() => {
              closeMore();
              onOpenCommandPalette();
            }}
          >
            <Icon name="search" size={21} />
            <span>{t("commands.title")}</span>
          </button>
        )}
      </div>
    </>
  );

  return (
    <>
    <nav className="desktop-activity-bar relative flex w-[72px] shrink-0 flex-col items-center border-r border-border-1 bg-base py-2" aria-label={t("navigation.features")}>
      {/* 主列 items 在独立滚动区；矮窗口（如 844×390 landscape）下由它溢出滚动，
          "更多"按钮 shrink-0 钉在 rail 底部，始终在视口内可点。 */}
      <div className="desktop-activity-scroll flex min-h-0 w-full flex-1 flex-col items-center gap-1 overflow-y-auto">
      {[{ id: "chat" as const, icon: "chat" as const, labelKey: "panel.chat" }, ...DESKTOP_PRIMARY_ITEMS].map((panel) => {
        const isActive = panel.id === "chat" ? activePanel === null : activePanel === panel.id;
        return (
          <Tooltip key={panel.id} content={t(panel.labelKey)} side="right">
            <button
              onClick={() => panel.id === "chat" ? onChatClick() : onPanelClick(panel.id as SidebarPanel)}
              aria-label={t(panel.labelKey)}
              aria-pressed={isActive}
              className={`relative flex h-12 w-16 shrink-0 flex-col items-center justify-center gap-0.5 rounded-md text-xs transition-colors ${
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
      </div>
      <Tooltip content={t("navigation.moreFeatures")} side="right" wrapperClassName="mt-1 shrink-0">
        <button
          ref={moreButtonRef}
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
      // 桌面：Popover 锚定"更多"按钮（懒加载；Esc 关闭后焦点还原到按钮）。
      <Suspense fallback={null}>
        <DesktopMoreSheet onClose={closeMore} anchorRef={moreButtonRef}>
          {moreSheetContent}
        </DesktopMoreSheet>
      </Suspense>
    ))}
    </>
  );
}
