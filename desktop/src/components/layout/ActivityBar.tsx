import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
}

const PANELS: Array<{ id: SidebarPanel; icon: IconName; label: string }> = [
  { id: "explorer", icon: "files", label: "文件" },
  { id: "search", icon: "search", label: "搜索" },
  { id: "git", icon: "git", label: "Git" },
  { id: "skills", icon: "skills", label: "技能" },
  { id: "rules", icon: "rules", label: "规则" },
  { id: "memories", icon: "memories", label: "记忆" },
  { id: "mcp", icon: "mcp", label: "插件" },
  { id: "tools", icon: "tools", label: "工具" },
  { id: "dtcloud", icon: "dtcloud", label: "DTCloud" },
  { id: "settings", icon: "settings", label: "设置" },
];

export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  return (
    <nav className="w-12 bg-surface-2 border-r border-border flex flex-col items-center py-2 gap-1 shrink-0">
      {PANELS.map((panel) => {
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
    </nav>
  );
}
