import { createNavRegistry, type NavItem } from "@dtcloud/shared-ui/shell/navRegistry";
import type { SidebarPanel } from "../types";

/** ActivityBar 的视觉分组（组间分隔线），对齐 VSCode 的职责划分。 */
export type NavGroupId = "browse" | "ai" | "extensions" | "system";

export interface DesktopNavItem extends NavItem {
  id: SidebarPanel;
  group: NavGroupId;
}

// 顺序即渲染顺序（registry 缺省按注册顺序排）。桌面端无移动端底部栏，
// mobilePrimary 一律缺省；底部面板 tab（terminal/diff/...）不属于 ActivityBar
// 导航，仍由 BottomPanelBar 自己的 TABS 声明管理。
export const SIDEBAR_NAV_ITEMS: DesktopNavItem[] = [
  { id: "explorer", icon: "files", labelKey: "sidebar.explorer", placement: "primary", group: "browse" },
  { id: "search", icon: "search", labelKey: "sidebar.search", placement: "primary", group: "browse" },
  { id: "git", icon: "git", labelKey: "sidebar.git", placement: "primary", group: "browse" },
  { id: "skills", icon: "skills", labelKey: "sidebar.skills", placement: "primary", group: "ai" },
  { id: "rules", icon: "rules", labelKey: "sidebar.rules", placement: "primary", group: "ai" },
  { id: "memories", icon: "memories", labelKey: "sidebar.memories", placement: "primary", group: "ai" },
  { id: "dtcloud", icon: "dtcloud", labelKey: "sidebar.dtcloud", placement: "primary", group: "ai" },
  { id: "dtframe", icon: "tools", labelKey: "sidebar.dtframe", placement: "primary", group: "ai" },
  { id: "mcp", icon: "mcp", labelKey: "sidebar.mcp", placement: "primary", group: "extensions" },
  { id: "spec", icon: "fileCode", labelKey: "sidebar.spec", placement: "primary", group: "extensions" },
  { id: "remote", icon: "terminal", labelKey: "sidebar.remote", placement: "primary", group: "extensions" },
  { id: "resources", icon: "activity", labelKey: "sidebar.resources", placement: "primary", group: "system" },
  { id: "settings", icon: "settings", labelKey: "sidebar.settings", placement: "primary", group: "system" },
];

export const NAV_GROUP_ORDER: readonly NavGroupId[] = ["browse", "ai", "extensions", "system"];

export const navRegistry = createNavRegistry(SIDEBAR_NAV_ITEMS);

export interface NavGroup {
  id: NavGroupId;
  items: DesktopNavItem[];
}

/** ActivityBar 渲染用：按 NAV_GROUP_ORDER 分组后的主列导航项。 */
export function navGroups(): NavGroup[] {
  const primary = navRegistry.desktopPrimary() as DesktopNavItem[];
  return NAV_GROUP_ORDER.map((id) => ({
    id,
    items: primary.filter((item) => item.group === id),
  })).filter((group) => group.items.length > 0);
}
