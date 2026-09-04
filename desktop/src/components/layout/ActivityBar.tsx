import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Icon, type IconName } from "@dtcloud/shared-ui/components/Icons";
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
      { id: "spec", icon: "fileCode", labelKey: "sidebar.spec" },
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
    <nav
      className="flex w-[72px] shrink-0 select-none flex-col items-center overflow-x-hidden overflow-y-auto border-r border-border bg-base py-2"
      aria-label={t("app.primaryNavigation")}
    >
      {groups.map((group, gi) => (
        <div key={gi} className="flex w-full flex-col items-center gap-1">
          {gi > 0 && <div className="my-1.5 h-px w-6 bg-border" />}
          {group.items.map((panel) => {
            const isActive = activePanel === panel.id;
            return (
              <button
                key={panel.id}
                onClick={() => onPanelClick(panel.id)}
                // Ctrl+B 全局切换侧边栏（收起后再开会回到 explorer），标注在 explorer 入口上
                title={panel.id === "explorer" ? `${panel.label} (Ctrl+B)` : panel.label}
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
            );
          })}
        </div>
      ))}
    </nav>
  );
}
