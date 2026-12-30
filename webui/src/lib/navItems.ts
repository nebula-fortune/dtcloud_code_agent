import { createNavRegistry } from "@dtcloud/shared-ui/shell/navRegistry";

/**
 * webui 导航注册表：ActivityBar 桌面主列/移动底部栏/更多抽屉共用同一数据源。
 * 注册顺序即派生顺序（order 缺省按注册索引）：
 * - desktopPrimary：explorer → search → sessions → git → settings
 * - mobilePrimary：explorer、sessions（其余进更多抽屉）
 * - mobileOverflow：search → git → skills → rules → memories → mcp → settings → tools
 */
export const navRegistry = createNavRegistry([
  { id: "explorer", icon: "files", labelKey: "panel.explorer", placement: "primary", mobilePrimary: true },
  { id: "search", icon: "search", labelKey: "panel.search", placement: "primary" },
  { id: "sessions", icon: "history", labelKey: "panel.sessions", placement: "primary", mobilePrimary: true },
  { id: "git", icon: "git", labelKey: "panel.git", placement: "primary" },
  { id: "skills", icon: "skills", labelKey: "panel.skills", placement: "overflow" },
  { id: "rules", icon: "rules", labelKey: "panel.rules", placement: "overflow" },
  { id: "memories", icon: "memories", labelKey: "panel.memories", placement: "overflow" },
  { id: "automations", icon: "clock", labelKey: "panel.automations", placement: "overflow" },
  { id: "subagents", icon: "tasks", labelKey: "panel.subagents", placement: "overflow" },
  { id: "mcp", icon: "mcp", labelKey: "panel.mcp", placement: "overflow" },
  { id: "settings", icon: "settings", labelKey: "panel.settings", placement: "primary" },
  { id: "tools", icon: "tools", labelKey: "panel.tools", placement: "overflow" },
]);
