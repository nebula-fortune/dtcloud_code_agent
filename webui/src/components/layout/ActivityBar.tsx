import { useEffect, useState } from "react";
import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
  onChatClick: () => void;
}

const PANEL_GROUPS: Array<Array<{ id: SidebarPanel; icon: IconName; label: string }>> = [
  [
    { id: "explorer", icon: "files", label: "文件" },
    { id: "search", icon: "search", label: "搜索" },
  ],
  [
    { id: "sessions", icon: "chat", label: "会话" },
    { id: "skills", icon: "skills", label: "技能" },
    { id: "tools", icon: "tools", label: "工具" },
  ],
  [
    { id: "mcp", icon: "mcp", label: "插件" },
  ],
  [
    { id: "git", icon: "git", label: "源代码管理" },
    { id: "rules", icon: "rules", label: "规则" },
    { id: "memories", icon: "memories", label: "记忆" },
    { id: "settings", icon: "settings", label: "设置" },
  ],
];

const MOBILE_ITEMS: Array<{ id: SidebarPanel | "chat" | "more"; icon: IconName; label: string }> = [
  { id: "chat", icon: "chat", label: "对话" },
  { id: "explorer", icon: "files", label: "文件" },
  { id: "sessions", icon: "chat", label: "会话" },
  { id: "more", icon: "tools", label: "更多" },
];

const MOBILE_MORE_ITEMS: Array<{ id: SidebarPanel; icon: IconName; label: string }> = [
  { id: "search", icon: "search", label: "搜索" },
  { id: "git", icon: "git", label: "源代码管理" },
  { id: "skills", icon: "skills", label: "技能" },
  { id: "rules", icon: "rules", label: "规则" },
  { id: "memories", icon: "memories", label: "记忆" },
  { id: "mcp", icon: "mcp", label: "插件" },
  { id: "settings", icon: "settings", label: "设置" },
  { id: "tools", icon: "tools", label: "工具" },
];

const MOBILE_PRIMARY_PANELS = new Set<SidebarPanel>(["explorer", "sessions"]);

export function ActivityBar({ activePanel, onPanelClick, onChatClick }: ActivityBarProps) {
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
    <nav className="desktop-activity-bar w-12 bg-surface-2 border-r border-border flex flex-col items-center py-2 gap-1 shrink-0" aria-label="功能导航">
      {PANEL_GROUPS.map((group, groupIndex) => (
        <div key={groupIndex} className="flex w-full flex-col items-center gap-1">
          {groupIndex > 0 && <div className="my-1 h-px w-5 bg-border-1" />}
          {group.map((panel) => {
        const isActive = activePanel === panel.id;
        return (
          <button
            key={panel.id}
            onClick={() => onPanelClick(panel.id)}
            title={panel.label}
            aria-label={panel.label}
            aria-pressed={isActive}
            className={`relative w-12 h-12 flex items-center justify-center rounded transition-colors ${
              isActive
                ? "text-content bg-surface-3"
                : "text-muted hover:text-content hover:bg-surface-3"
            }`}
          >
            {isActive && (
              <span
                className="absolute left-0 top-1.5 bottom-1.5 w-0.5 rounded-r"
                style={{ background: "var(--color-primary)" }}
              />
            )}
            <Icon name={panel.icon} size={24} />
          </button>
        );
          })}
        </div>
      ))}
    </nav>
    <nav className="mobile-activity-bar" aria-label="主要导航">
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
            <span>{item.label}</span>
          </button>
        );
      })}
    </nav>
    {moreOpen && (
      <>
        <button
          type="button"
          className="mobile-more-backdrop"
          aria-label="关闭更多功能"
          onClick={() => setMoreOpen(false)}
        />
        <section className="mobile-more-sheet" role="dialog" aria-modal="true" aria-labelledby="mobile-more-title">
          <div className="mobile-more-header">
            <h2 id="mobile-more-title">更多功能</h2>
            <button type="button" onClick={() => setMoreOpen(false)} aria-label="关闭更多功能">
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
                <span>{item.label}</span>
              </button>
            ))}
          </div>
        </section>
      </>
    )}
    </>
  );
}
