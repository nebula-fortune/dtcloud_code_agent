import { useTranslation } from "react-i18next";
import { ShortcutsDialogShell } from "@dtcloud/shared-ui/components/ShortcutsDialogShell";

interface Props {
  onClose: () => void;
}

/** 与 App.tsx 全局快捷键监听保持一致；新增快捷键时同步这里的行。 */
const ROWS: ReadonlyArray<{ labelKey: string; keys: string }> = [
  { labelKey: "commands.newSession", keys: "Ctrl+N" },
  { labelKey: "commands.toggleSidebar", keys: "Ctrl+B" },
  { labelKey: "commands.title", keys: "Ctrl+P / Ctrl+K" },
  { labelKey: "commands.toggleTheme", keys: "Ctrl+T" },
  { labelKey: "shortcuts.closeOrCollapse", keys: "Esc" },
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
