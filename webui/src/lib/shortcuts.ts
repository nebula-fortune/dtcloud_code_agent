import { formatShortcut, type ShortcutDefinition } from "@dtcloud/shared-ui/shell/shortcuts";

export type AppShortcutId =
  | "toggleSidebar"
  | "newSession"
  | "togglePalette"
  | "openPalette"
  | "toggleTheme"
  | "escape";

/**
 * App 全局快捷键与命令面板共用同一数据源；新增快捷键在这里登记，
 * useKeyboardShortcuts 监听与 CommandPalette 展示的 kbd 都从本表派生。
 */
export const APP_SHORTCUTS: ReadonlyArray<ShortcutDefinition & { id: AppShortcutId }> = [
  { id: "toggleSidebar", keys: "mod+b", labelKey: "commands.toggleSidebar" },
  // Ctrl+N / Ctrl+T 是浏览器保留键（新窗口/新标签页），页面 keydown 收不到
  // 事件——必须加 Alt 才真正可拦截（desktop 是 Tauri webview，无此限制）。
  { id: "newSession", keys: "mod+alt+n", labelKey: "commands.newSession" },
  { id: "togglePalette", keys: "mod+p", labelKey: "commands.title" },
  { id: "openPalette", keys: "mod+k", labelKey: "commands.title" },
  { id: "toggleTheme", keys: "mod+alt+t", labelKey: "commands.toggleTheme" },
  { id: "escape", keys: "escape", labelKey: "shortcuts.closeOrCollapse" },
];

/** "mod+b" → "Ctrl+B"；格式化实现已上收 shared-ui formatShortcut（含 Esc/Shift/Alt 口径）。 */
export function displayShortcut(id: AppShortcutId): string {
  const def = APP_SHORTCUTS.find((d) => d.id === id);
  return def ? formatShortcut(def.keys) : "";
}
