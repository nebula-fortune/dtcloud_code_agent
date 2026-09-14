import type { IconName } from "@dtcloud/shared-ui/components/Icons";
import { formatShortcut, type ShortcutDefinition } from "@dtcloud/shared-ui/shell/shortcuts";

// formatShortcut 直接复用 shared 实现（"mod+b"→"Ctrl+B"，escape→"Esc"）；
// desktop 快捷键表无 escape 项，语义完全一致。
export { formatShortcut };

/**
 * 全局快捷键的唯一数据源：App 的键盘监听（useKeyboardShortcuts）、
 * 命令面板命令列表、快捷键说明对话框都从这里派生，新增快捷键只需改这一处。
 */
export const APP_SHORTCUTS: readonly ShortcutDefinition[] = [
  { id: "quickOpenFile", keys: "mod+p", labelKey: "commandPalette.jumpToFile" },
  { id: "openCommandPalette", keys: "mod+shift+p", labelKey: "commandPalette.commandPalette" },
  { id: "toggleSidebar", keys: "mod+b", labelKey: "shortcuts.toggleSidebar" },
  { id: "toggleTerminal", keys: "mod+j", labelKey: "shortcuts.toggleBottomPanel" },
  { id: "closeTab", keys: "mod+w", labelKey: "shortcuts.closeTab" },
  // 旧实现用 e.key.toLowerCase() === "w" 匹配，Ctrl+Shift+W 同样关闭 tab；保留该行为。
  // 不进说明对话框（对话框按 labelKey 去重）。
  { id: "closeTabShift", keys: "mod+shift+w", labelKey: "shortcuts.closeTab" },
];

export type AppCommand = "save" | "search" | "terminal" | "git" | "shortcuts";

export interface PaletteCommand {
  id: AppCommand;
  labelKey: string;
  icon: IconName;
  /** 展示用快捷键文案；无全局快捷键的命令为空串。 */
  shortcut: string;
}

function shortcutHint(defId: string): string {
  const def = APP_SHORTCUTS.find((d) => d.id === defId);
  return def ? formatShortcut(def.keys) : "";
}

// 命令面板命令列表。save 的 Ctrl+S 由 CodeEditor 内 Monaco 绑定处理（全局监听不拦），
// 这里仅作展示；terminal 的 Ctrl+J 与 APP_SHORTCUTS 同源。
export const PALETTE_COMMANDS: readonly PaletteCommand[] = [
  { id: "save", labelKey: "commandPalette.save", icon: "save", shortcut: formatShortcut("mod+s") },
  { id: "search", labelKey: "commandPalette.globalSearch", icon: "search", shortcut: "" },
  { id: "terminal", labelKey: "commandPalette.openTerminal", icon: "terminal", shortcut: shortcutHint("toggleTerminal") },
  { id: "git", labelKey: "commandPalette.gitPanel", icon: "git", shortcut: "" },
  { id: "shortcuts", labelKey: "commandPalette.keyboardShortcuts", icon: "helpCircle", shortcut: "" },
];

export interface ShortcutDialogRow {
  labelKey: string;
  keys: string;
}

/**
 * 快捷键说明对话框行：APP_SHORTCUTS 按 labelKey 去重 + 组件内部快捷键
 * （save 在 CodeEditor、gitCommit 在 GitPanel，均无全局监听，仅展示）。
 */
export const SHORTCUT_DIALOG_ROWS: readonly ShortcutDialogRow[] = [
  ...APP_SHORTCUTS.filter(
    (def, index) => APP_SHORTCUTS.findIndex((d) => d.labelKey === def.labelKey) === index,
  ).map((def) => ({ labelKey: def.labelKey, keys: formatShortcut(def.keys) })),
  { labelKey: "commandPalette.save", keys: "Ctrl+S" },
  { labelKey: "shortcuts.gitCommit", keys: "Ctrl+Enter" },
];
