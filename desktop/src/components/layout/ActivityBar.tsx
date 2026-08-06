import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "../common/Icons";
import type { SidebarPanel } from "../../types";

interface ActivityBarProps {
  activePanel: SidebarPanel | null;
  onPanelClick: (panel: SidebarPanel) => void;
}

// 模块级骨架：label/title 改用 i18n key，组件内用 t() 翻译
// group.label 仅作内部分组标识，不渲染给用户。
// 四组划分参考 VSCode：浏览（文件/搜索/Git）/ AI 能力（技能/规则/记忆/DTCloud）
// / 扩展工具（插件 MCP/规格/远程）/ 系统（设置）。组间用分隔线视觉区隔。
const PANEL_GROUPS: Array<{ label: string; items: Array<{ id: SidebarPanel; icon: IconName; labelKey: string }> }> = [
  {
    label: "browse",
    items: [
      { id: "explorer", icon: "files", labelKey: "sidebar.explorer" },
      { id: "search", icon: "search", labelKey: "sidebar.search" },
      { id: "git", icon: "git", labelKey: "sidebar.git" },
    ],
  },
  {
    label: "ai",
    items: [
      { id: "skills", icon: "skills", labelKey: "sidebar.skills" },
      { id: "rules", icon: "rules", labelKey: "sidebar.rules" },
      { id: "memories", icon: "memories", labelKey: "sidebar.memories" },
      { id: "dtcloud", icon: "dtcloud", labelKey: "sidebar.dtcloud" },
    ],
  },
  {
    label: "extensions",
    items: [
      { id: "mcp", icon: "mcp", labelKey: "sidebar.mcp" },
      { id: "spec", icon: "files", labelKey: "sidebar.spec" },
      { id: "remote", icon: "terminal", labelKey: "sidebar.remote" },
    ],
  },
  {
    label: "system",
    items: [
      { id: "settings", icon: "settings", labelKey: "sidebar.settings" },
    ],
  },
];

export function ActivityBar({ activePanel, onPanelClick }: ActivityBarProps) {
  const { t } = useTranslation();
  // 把每个 item 的 labelKey 翻译成最终 label
  const groups = useMemo(
    () => PANEL_GROUPS.map((g) => ({ ...g, items: g.items.map((it) => ({ ...it, label: t(it.labelKey) })) })),
    [t]
  );

  return (
    <nav className="w-11 bg-surface-2 border-r border-border flex flex-col items-center py-1 shrink-0 select-none">
      {groups.map((group, gi) => (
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
