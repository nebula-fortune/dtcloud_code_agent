import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
  onChatClick: () => void;
}

const DESKTOP_PRIMARY_ITEMS: Array<{ id: SidebarPanel | "chat"; icon: IconName }> = [
  { id: "chat", icon: "chat" },
  { id: "explorer", icon: "files" },
  { id: "search", icon: "search" },
  { id: "sessions", icon: "chat" },
  { id: "git", icon: "git" },
  { id: "settings", icon: "settings" },
];

const MOBILE_ITEMS: Array<{ id: SidebarPanel | "chat" | "more"; icon: IconName }> = [
  { id: "chat", icon: "chat" },
  { id: "explorer", icon: "files" },
  { id: "sessions", icon: "chat" },
  { id: "more", icon: "tools" },
];

const MOBILE_MORE_ITEMS: Array<{ id: SidebarPanel; icon: IconName }> = [
  { id: "search", icon: "search" },
  { id: "git", icon: "git" },
  { id: "skills", icon: "skills" },
  { id: "rules", icon: "rules" },
  { id: "memories", icon: "memories" },
  { id: "mcp", icon: "mcp" },
  { id: "settings", icon: "settings" },
  { id: "tools", icon: "tools" },
];

const MOBILE_PRIMARY_PANELS = new Set<SidebarPanel>(["explorer", "sessions"]);

export function ActivityBar({ activePanel, onPanelClick, onChatClick }: ActivityBarProps) {
  const { t } = useTranslation();
  const [moreOpen, setMoreOpen] = useState(false);

  useEffect(() => {
    if (!moreOpen) return;
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMoreOpen(false);
    };
    window.addEventListener("keydown", closeOnEscape);
    return () => window.removeEventListener("keydown", closeOnEscape);
  }, [moreOpen]);

  const selectMobileItem = (id: SidebarPanel | "chat" | "more") => {
    if (id === "chat") {
      setMoreOpen(false);
      onChatClick();
    } else if (id === "more") {
      setMoreOpen((open) => !open);
    } else {
      setMoreOpen(false);
      onPanelClick(id);
    }
  };

  return (
    <>
    <nav className="desktop-activity-bar relative flex w-[72px] shrink-0 flex-col items-center gap-1 overflow-y-auto border-r border-border-1 bg-base py-2" aria-label={t("navigation.features")}>
      {DESKTOP_PRIMARY_ITEMS.map((panel) => {
        const isActive = panel.id === "chat" ? activePanel === null : activePanel === panel.id;
        return (
          <button
            key={panel.id}
            onClick={() => panel.id === "chat" ? onChatClick() : onPanelClick(panel.id)}
            title={t(`panel.${panel.id}`)}
            aria-label={t(`panel.${panel.id}`)}
            aria-pressed={isActive}
            className={`relative flex h-12 w-16 flex-col items-center justify-center gap-0.5 rounded-md text-[10px] transition-colors ${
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
            <div className="max-w-full truncate px-1">{t(`panel.${panel.id}`)}</div>
          </button>
        );
      })}
      <button
        type="button"
        onClick={() => setMoreOpen((open) => !open)}
        aria-label={t("navigation.moreFeatures")}
        aria-expanded={moreOpen}
        className={`relative flex h-12 w-16 flex-col items-center justify-center gap-0.5 rounded-md text-[10px] transition-colors ${moreOpen ? "bg-brand-subtle text-content-1" : "text-content-3 hover:bg-surface-2 hover:text-content-1"}`}
      >
        <Icon name="tools" size={18} />
        <div>{t("panel.more")}</div>
      </button>
    </nav>
    <nav className="mobile-activity-bar" aria-label={t("navigation.primary")}>
      {MOBILE_ITEMS.map((item) => {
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
            onClick={() => selectMobileItem(item.id)}
          >
            <Icon name={item.icon} size={20} />
            <span>{t(`panel.${item.id}`)}</span>
          </button>
        );
      })}
    </nav>
    {moreOpen && (
      <>
        <button
          type="button"
          className="mobile-more-backdrop more-backdrop"
          aria-label={t("navigation.closeMore")}
          onClick={() => setMoreOpen(false)}
        />
        <section className="mobile-more-sheet more-sheet" role="dialog" aria-modal="true" aria-labelledby="mobile-more-title">
          <div className="mobile-more-header">
            <h2 id="mobile-more-title">{t("navigation.moreFeatures")}</h2>
            <button type="button" onClick={() => setMoreOpen(false)} aria-label={t("navigation.closeMore")}>
              <Icon name="close" size={18} />
            </button>
          </div>
          <div className="mobile-more-grid">
            {MOBILE_MORE_ITEMS.map((item) => (
              <button
                key={item.id}
                type="button"
                className={activePanel === item.id ? "active" : ""}
                onClick={() => selectMobileItem(item.id)}
              >
                <Icon name={item.icon} size={21} />
                <span>{t(`panel.${item.id}`)}</span>
              </button>
            ))}
          </div>
        </section>
      </>
    )}
    </>
  );
}
