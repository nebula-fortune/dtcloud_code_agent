import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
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
];

export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  return (
    <nav className="w-12 bg-surface-2 border-r border-border flex flex-col items-center py-2 gap-1 shrink-0">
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
  );
}
