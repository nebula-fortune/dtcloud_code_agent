import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
}

const PANEL_GROUPS: Array<{ label: string; items: Array<{ id: SidebarPanel; icon: IconName; label: string }> }> = [
  {
    label: "浏览",
    items: [
      { id: "explorer", icon: "files", label: "资源管理器" },
      { id: "search", icon: "search", label: "搜索" },
      { id: "git", icon: "git", label: "源代码管理" },
    ],
  },
  {
    label: "AI",
    items: [
      { id: "skills", icon: "skills", label: "技能" },
      { id: "rules", icon: "rules", label: "规则" },
      { id: "memories", icon: "memories", label: "记忆" },
      { id: "dtcloud", icon: "dtcloud", label: "DTCloud" },
    ],
  },
  {
    label: "工具",
    items: [
      { id: "mcp", icon: "mcp", label: "插件" },
      { id: "tools", icon: "tools", label: "工具" },
      { id: "settings", icon: "settings", label: "设置" },
    ],
  },
];

export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  return (
    <nav className="w-11 bg-surface-2 border-r border-border flex flex-col items-center py-1 shrink-0 select-none">
      {PANEL_GROUPS.map((group, gi) => (
        <div key={gi} className="flex flex-col items-center w-full gap-0.5">
          {gi > 0 && <div className="w-5 h-px bg-border my-1" />}
          {group.items.map((panel) => {
            const isActive = activePanel === panel.id;
            return (
              <button
                key={panel.id}
                onClick={() => onPanelClick(panel.id)}
                title={panel.label}
                aria-label={panel.label}
                aria-pressed={isActive}
                className={`relative w-11 h-11 flex items-center justify-center rounded-lg transition-all duration-150 ${
                  isActive
                    ? "text-content bg-surface-3"
                    : "text-muted hover:text-content hover:bg-surface-3"
                }`}
              >
                {isActive && (
                  <span
                    className="absolute left-0.5 top-1.5 bottom-1.5 w-0.5 rounded-full"
                    style={{ background: "var(--color-primary)" }}
                  />
                )}
                <Icon name={panel.icon} size={22} />
              </button>
            );
          })}
        </div>
      ))}
    </nav>
  );
}
