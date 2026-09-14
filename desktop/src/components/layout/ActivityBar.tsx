import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Icon } from "@dtcloud/shared-ui/components/Icons";
import { Tooltip } from "@dtcloud/shared-ui/components/overlay/Tooltip";
import { formatShortcut } from "@dtcloud/shared-ui/shell/shortcuts";
import type { SidebarPanel } from "../../types";
import { navGroups } from "../../lib/navItems";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
}

// 导航项声明在 lib/navItems.ts（createNavRegistry）；这里只做翻译与渲染。
// group.id 仅作内部分组标识，不渲染给用户；组间用分隔线视觉区隔。
export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  const { t } = useTranslation();
  const groups = useMemo(
    () => navGroups().map((g) => ({ ...g, items: g.items.map((it) => ({ ...it, label: t(it.labelKey) })) })),
    [t]
  );

  return (
    <nav
      className="flex w-[72px] shrink-0 select-none flex-col items-center overflow-x-hidden overflow-y-auto border-r border-border bg-base py-2"
      aria-label={t("app.primaryNavigation")}
    >
      {groups.map((group, gi) => (
        <div key={group.id} className="flex w-full flex-col items-center gap-1">
          {gi > 0 && <div className="my-1.5 h-px w-6 bg-border" />}
          {group.items.map((panel) => {
            const isActive = activePanel === panel.id;
            return (
              // Ctrl+B 全局切换侧边栏（收起后再开会回到 explorer），标注在 explorer 入口上
              <Tooltip
                key={panel.id}
                content={panel.id === "explorer" ? `${panel.label} (${formatShortcut("mod+b")})` : panel.label}
                side="right"
              >
                <button
                  onClick={() => onPanelClick(panel.id)}
                  aria-label={panel.label}
                  aria-pressed={isActive}
                  className={`relative flex h-12 w-16 flex-col items-center justify-center gap-0.5 rounded-md text-[9px] transition-colors ${
                    isActive
                      ? "bg-primary-light text-primary"
                      : "text-muted hover:bg-surface-2 hover:text-content"
                  }`}
                >
                  {isActive && (
                    <span
                      className="absolute bottom-2 left-0 top-2 w-0.5 rounded-r-full"
                      style={{ background: "var(--color-primary)" }}
                    />
                  )}
                  <Icon name={panel.icon} size={19} />
                  <span className="w-full truncate px-1 text-center">{panel.label}</span>
                </button>
              </Tooltip>
            );
          })}
        </div>
      ))}
    </nav>
  );
}
