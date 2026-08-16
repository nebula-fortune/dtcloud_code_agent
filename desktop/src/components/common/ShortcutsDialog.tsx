import { useTranslation } from "react-i18next";
import { ShortcutsDialogShell } from "@dtcloud/shared-ui/components/ShortcutsDialogShell";

interface Props {
  onClose: () => void;
}

/** 与 App.tsx 全局快捷键监听及 CodeEditor/GitPanel 内快捷键保持一致；新增时同步这里的行。 */
const ROWS: ReadonlyArray<{ labelKey: string; keys: string }> = [
  { labelKey: "commandPalette.jumpToFile", keys: "Ctrl+P" },
  { labelKey: "commandPalette.commandPalette", keys: "Ctrl+Shift+P" },
  { labelKey: "shortcuts.toggleSidebar", keys: "Ctrl+B" },
  { labelKey: "shortcuts.toggleBottomPanel", keys: "Ctrl+J" },
  { labelKey: "shortcuts.closeTab", keys: "Ctrl+W" },
  { labelKey: "commandPalette.save", keys: "Ctrl+S" },
  { labelKey: "shortcuts.gitCommit", keys: "Ctrl+Enter" },
];

/** 键盘快捷键说明对话框：外壳（遮罩/焦点陷阱/标题栏）在 shared-ui 的
 *  ShortcutsDialogShell，这里只保留本端快捷键数据与翻译。 */
export function ShortcutsDialog({ onClose }: Props) {
  const { t } = useTranslation();

  return (
    <ShortcutsDialogShell
      onClose={onClose}
      title={t("shortcuts.title")}
      closeLabel={t("common.close")}
      rows={ROWS.map((row) => ({ id: row.labelKey, label: t(row.labelKey), keys: row.keys }))}
    />
  );
}
